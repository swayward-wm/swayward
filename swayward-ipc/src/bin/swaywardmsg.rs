//! `swaywardmsg` — send a message to swayward over sway's IPC socket.
//!
//! A drop-in equivalent of `swaymsg` (`sway/swaymsg/main.c` at 1.12): the
//! same options, case-insensitive message types, the human summaries it
//! prints on a terminal or with `-p`, json-c's JSON layout otherwise, one
//! event after `-t subscribe` (all of them with `-m`), the three-second reply
//! timeout and the exit codes 0, 1 (no usable reply) and 2 (unsuccessful).
//! It also accepts `run_command` for `command`. It exists so that installing
//! swayward does not require installing sway, which would mean shipping a
//! second compositor to obtain one IPC client.

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use swayward_ipc::sway_socket::SwaySocket;
use swayward_ipc::MessageType;

#[path = "swaywardmsg/summary.rs"]
mod summary;

const REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

const USAGE: &str = "\
swaywardmsg — send a message to swayward over its sway-compatible IPC socket

USAGE:
    swaywardmsg [OPTIONS] [COMMAND]

OPTIONS:
    -t, --type <TYPE>   message type, any case (default: command)
    -s, --socket <PATH> socket path (default: $SWAYSOCK)
    -r, --raw           print JSON even on a terminal
    -p, --pretty        print swaymsg's summary even when piped
    -q, --quiet         suppress output
    -m, --monitor       with -t subscribe, print every event, not just one
    -h, --help          show this message
    -v, --version       show the version

TYPES:
    command              get_workspaces      get_outputs
    get_tree             get_marks           get_bar_config
    get_version          get_binding_modes   get_config
    send_tick            get_binding_state   get_inputs
    get_seats            subscribe

EXAMPLES:
    swaywardmsg -t get_tree
    swaywardmsg -t get_workspaces -p
    swaywardmsg 'workspace 3'
    swaywardmsg -t subscribe -m '[\"window\"]'
";

#[derive(Debug, PartialEq)]
struct Options {
    msg_type: MessageType,
    socket: Option<String>,
    raw: bool,
    pretty: bool,
    quiet: bool,
    monitor: bool,
    payload: String,
}

#[derive(Debug, PartialEq)]
enum Invocation {
    Help,
    Version,
    Execute(Options),
}

#[derive(Debug, PartialEq)]
struct ParseError {
    message: String,
    quiet: bool,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

#[cfg(test)]
impl PartialEq<&str> for ParseError {
    fn eq(&self, other: &&str) -> bool {
        self.message == *other
    }
}

const LONG_OPTIONS: &[(&str, &str, bool)] = &[
    ("type", "t", true),
    ("socket", "s", true),
    ("help", "h", false),
    ("version", "v", false),
    ("raw", "r", false),
    ("pretty", "p", false),
    ("quiet", "q", false),
    ("monitor", "m", false),
];

fn match_long_option(name: &str, has_value: bool) -> Option<&'static str> {
    if name.is_empty() {
        return None;
    }
    let mut matched = None;
    for &(long, flag, takes_value) in LONG_OPTIONS {
        if long == name {
            return (!has_value || takes_value).then_some(flag);
        }
        if long.starts_with(name) {
            if matched.is_some() {
                return None;
            }
            matched = Some((flag, takes_value));
        }
    }
    let (flag, takes_value) = matched?;
    (!has_value || takes_value).then_some(flag)
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Invocation, ParseError> {
    let mut kind = "run_command".to_owned();
    let mut socket = None;
    let mut raw = false;
    let mut pretty = false;
    let mut quiet = false;
    let mut monitor = false;
    let mut rest = Vec::new();

    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            rest.extend(args);
            break;
        }

        let err = |message: String, quiet: bool| ParseError { message, quiet };
        let (flags, value) = if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = long
                .split_once('=')
                .map_or((long, None), |(name, value)| (name, Some(value)));
            let Some(flag) = match_long_option(name, value.is_some()) else {
                return Err(err(format!("unknown option: {arg}"), quiet));
            };
            (flag, value)
        } else if let Some(short) = arg.strip_prefix('-').filter(|short| !short.is_empty()) {
            (short, None)
        } else {
            rest.push(arg);
            continue;
        };

        let mut flags = flags.chars();
        while let Some(flag) = flags.next() {
            match flag {
                'h' => return Ok(Invocation::Help),
                'v' => return Ok(Invocation::Version),
                // The later of -r and -p wins (`sway/swaymsg/main.c:484-492`).
                'r' => (raw, pretty) = (true, false),
                'p' => (raw, pretty) = (false, true),
                'q' => quiet = true,
                'm' => monitor = true,
                't' | 's' => {
                    // A required argument ends a cluster, consuming its suffix
                    // or the next argv entry even if it starts with a dash.
                    let suffix = flags.as_str();
                    let value = value
                        .or((!suffix.is_empty()).then_some(suffix))
                        .map(str::to_owned)
                        .or_else(|| args.next());
                    if flag == 't' {
                        kind = value.ok_or_else(|| err("--type needs a value".into(), quiet))?;
                    } else {
                        socket =
                            Some(value.ok_or_else(|| err("--socket needs a value".into(), quiet))?);
                    }
                    break;
                }
                _ => return Err(err(format!("unknown option: {arg}"), quiet)),
            }
        }
    }

    let msg_type = MessageType::from_name(&kind).ok_or_else(|| ParseError {
        message: format!("unknown message type: {kind}"),
        quiet,
    })?;
    if monitor && msg_type != MessageType::Subscribe {
        // `sway/swaymsg/main.c:566-571`.
        return Err(ParseError {
            message: "monitor can only be used with -t subscribe".into(),
            quiet,
        });
    }
    Ok(Invocation::Execute(Options {
        msg_type,
        socket,
        raw,
        pretty,
        quiet,
        monitor,
        payload: rest.join(" "),
    }))
}

/// The reader of stdout went away, as in `swaywardmsg -t get_tree | head -1`.
#[derive(Debug)]
struct StdoutClosed;

impl std::fmt::Display for StdoutClosed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stdout is closed")
    }
}

impl std::error::Error for StdoutClosed {}

/// Write and flush `text`. Rust ignores `SIGPIPE`, so `print!` panics once the
/// reader is gone; this returns [`StdoutClosed`], which `main` tells apart
/// from a broken IPC socket.
fn write_stdout(text: std::fmt::Arguments<'_>) -> Result<(), Box<dyn std::error::Error>> {
    let mut out = io::stdout().lock();
    match out.write_fmt(text).and_then(|()| out.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Err(StdoutClosed.into()),
        result => Ok(result?),
    }
}

fn execute_once(
    options: &Options,
) -> Result<(SwaySocket, ExitCode, bool), Box<dyn std::error::Error>> {
    let mut sock = match &options.socket {
        Some(path) => SwaySocket::connect_to(path)?,
        None => SwaySocket::connect()?,
    };
    // swaymsg gives up on a reply after three seconds
    // (`sway/swaymsg/main.c:582-583`), so a wedged compositor cannot hang a
    // script.
    sock.set_read_timeout(Some(REPLY_TIMEOUT))?;
    let reply = sock.send(options.msg_type, &options.payload)?;

    // swaymsg is raw when stdout is not a terminal, -r forces raw and -p
    // forces the human summary (`sway/swaymsg/main.c:470,485-492`).
    let raw = options.raw || (!options.pretty && !io::stdout().is_terminal());
    let (value, failed) = match serde_json::from_str::<serde_json::Value>(&reply) {
        Ok(value) => {
            let failed = !summary::success(&value, true);
            (value, failed)
        }
        Err(error) => {
            if !options.quiet {
                eprintln!("swaywardmsg: failed to parse payload as json: {error}");
            }
            return Ok((sock, ExitCode::FAILURE, raw));
        }
    };

    // A successful subscribe reply is not printed; the event is
    // (`sway/swaymsg/main.c:609`).
    if !options.quiet && (options.msg_type != MessageType::Subscribe || failed) {
        let summary = (!raw)
            .then(|| summary::summary(options.msg_type, &value))
            .flatten();
        let written = match summary {
            Some(summary) => write_stdout(format_args!("{summary}")),
            None => write_stdout(format_args!("{}\n", pretty_json(&reply))),
        };
        match written {
            // The reply still decides the exit status when nobody reads it.
            Err(error) if error.is::<StdoutClosed>() => (),
            result => result?,
        }
    }

    let code = if failed {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    };
    Ok((sock, code, raw))
}

/// The reply in json-c's pretty layout, keeping the compositor's key order.
fn pretty_json(reply: &str) -> String {
    summary::json(reply, summary::Layout::Pretty).unwrap_or_else(|| reply.to_owned())
}

/// Print subscription events: one, or with `-m` every event until the
/// connection ends (`sway/swaymsg/main.c:613-665`). The reply timeout no
/// longer applies once subscribed.
fn print_events(
    sock: &mut SwaySocket,
    quiet: bool,
    raw: bool,
    monitor: bool,
) -> Result<ExitCode, Box<dyn std::error::Error>> {
    sock.set_read_timeout(None)?;
    loop {
        let (_, event) = sock.read_event()?;
        let value = match serde_json::from_str::<serde_json::Value>(&event) {
            Ok(value) => value,
            Err(error) => {
                if !quiet {
                    eprintln!("swaywardmsg: failed to parse payload as json: {error}");
                }
                return Ok(ExitCode::FAILURE);
            }
        };
        if !quiet {
            // Raw events are compact, pretty ones indented
            // (`sway/swaymsg/main.c:650-656`).
            let layout = if raw {
                summary::Layout::Spaced
            } else {
                summary::Layout::Pretty
            };
            let text = summary::json(&event, layout).unwrap_or_else(|| value.to_string());
            write_stdout(format_args!("{text}\n"))?;
        }
        if !monitor {
            return Ok(ExitCode::SUCCESS);
        }
    }
}

fn run() -> Result<ExitCode, (Box<dyn std::error::Error>, bool)> {
    let invocation = parse_args(std::env::args().skip(1)).map_err(|err| {
        let quiet = err.quiet;
        (Box::new(err) as Box<dyn std::error::Error>, quiet)
    })?;
    let options = match invocation {
        Invocation::Help => {
            write_stdout(format_args!("{USAGE}")).map_err(|err| (err, false))?;
            return Ok(ExitCode::SUCCESS);
        }
        Invocation::Version => {
            let version = swayward_ipc::version::version();
            write_stdout(format_args!("swaywardmsg {version}\n")).map_err(|err| (err, false))?;
            return Ok(ExitCode::SUCCESS);
        }
        Invocation::Execute(options) => options,
    };

    let quiet = options.quiet;
    let (mut sock, code, raw) = execute_once(&options).map_err(|err| (err, quiet))?;
    if code != ExitCode::SUCCESS {
        return Ok(code);
    }
    if options.msg_type == MessageType::Subscribe {
        return print_events(&mut sock, quiet, raw, options.monitor).map_err(|err| (err, quiet));
    }
    Ok(code)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err((err, _)) if err.is::<StdoutClosed>() => ExitCode::SUCCESS,
        Err((err, quiet)) => {
            if !quiet {
                eprintln!("swaywardmsg: {err}");
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn options(args: &[&str]) -> Options {
        let Invocation::Execute(options) =
            parse_args(args.iter().copied().map(str::to_owned)).unwrap()
        else {
            panic!("expected executable options for {args:?}");
        };
        options
    }

    #[test]
    fn parse_args_preserves_command_joining_and_flags() {
        let parsed = parse_args(
            [
                "-t",
                "get_tree",
                "--socket",
                "/socket",
                "-p",
                "workspace",
                "3",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        let Invocation::Execute(options) = parsed else {
            panic!("expected executable options");
        };

        assert_eq!(options.msg_type, MessageType::GetTree);
        assert_eq!(options.socket.as_deref(), Some("/socket"));
        assert!(options.pretty);
        assert_eq!(options.payload, "workspace 3");
    }

    #[test]
    fn parse_args_stops_at_double_dash() {
        let options = options(&["-", "-r", "before", "--", "-p", "--help", "--", "-"]);

        assert!(options.raw && !options.pretty);
        assert_eq!(options.payload, "- before -p --help -- -");
    }

    #[test]
    fn parse_args_accepts_attached_option_values() {
        for args in [
            ["--type=get_tree", "--socket=/tmp/s"],
            ["-tget_tree", "-s/tmp/s"],
        ] {
            let options = options(&args);
            assert_eq!(options.msg_type, MessageType::GetTree, "{args:?}");
            assert_eq!(options.socket.as_deref(), Some("/tmp/s"), "{args:?}");
            assert!(options.payload.is_empty(), "{args:?}");
        }
    }

    #[test]
    fn parse_args_distinguishes_empty_long_values_from_missing_values() {
        let options = options(&["--socket=", "payload"]);
        assert_eq!(options.socket.as_deref(), Some(""));
        assert_eq!(options.payload, "payload");
        assert_eq!(
            parse_args(["--type="].map(str::to_owned)).unwrap_err(),
            "unknown message type: "
        );
        assert_eq!(
            parse_args(["--raw=yes"].map(str::to_owned)).unwrap_err(),
            "unknown option: --raw=yes"
        );
    }

    #[test]
    fn parse_args_scans_short_output_flags_in_order() {
        for (cluster, raw) in [
            ("-rq", true),
            ("-pq", false),
            ("-rpq", false),
            ("-prq", true),
        ] {
            let options = options(&[cluster]);
            assert!(options.quiet, "{cluster}");
            assert_eq!((options.raw, options.pretty), (raw, !raw), "{cluster}");
        }
    }

    #[test]
    fn parse_args_handles_message_types_in_short_clusters() {
        for args in [["-rm", "-tsubscribe"], ["-rmt", "subscribe"]] {
            let options = options(&args);
            assert!(options.raw && options.monitor, "{args:?}");
            assert_eq!(options.msg_type, MessageType::Subscribe, "{args:?}");
        }
        let options = options(&["-rqtget_tree"]);
        assert!(options.raw && options.quiet);
        assert_eq!(options.msg_type, MessageType::GetTree);
        assert_eq!(
            parse_args(["-rm"].map(str::to_owned)).unwrap_err(),
            "monitor can only be used with -t subscribe"
        );
    }

    #[test]
    fn parse_args_short_cluster_actions_take_effect_at_their_position() {
        assert_eq!(
            parse_args(["-rhz", "--unknown"].map(str::to_owned)).unwrap(),
            Invocation::Help
        );
        assert_eq!(
            parse_args(["-qvh"].map(str::to_owned)).unwrap(),
            Invocation::Version
        );
        assert_eq!(
            parse_args(["-rzv"].map(str::to_owned)).unwrap_err(),
            "unknown option: -rzv"
        );
    }

    #[test]
    fn parse_args_short_cluster_required_values_consume_the_next_argument() {
        let options = options(&["-qs", "--", "-r"]);
        assert_eq!(options.socket.as_deref(), Some("--"));
        assert!(options.quiet && options.raw);
        assert!(options.payload.is_empty());
        assert_eq!(
            parse_args(["-rmt"].map(str::to_owned)).unwrap_err(),
            "--type needs a value"
        );
        assert_eq!(
            parse_args(["-qtv"].map(str::to_owned)).unwrap_err(),
            "unknown message type: v"
        );
    }

    #[test]
    fn parse_args_tracks_quiet_across_clusters_and_double_dash() {
        let err = parse_args(["-qtv"].map(str::to_owned)).unwrap_err();
        assert_eq!(err, "unknown message type: v");
        assert!(err.quiet);

        let err = parse_args(["--unknown", "-q"].map(str::to_owned)).unwrap_err();
        assert!(!err.quiet);

        let opts = options(&["--", "-q"]);
        assert!(!opts.quiet);
        assert_eq!(opts.payload, "-q");
    }

    #[test]
    fn parse_args_accepts_unique_long_option_prefixes() {
        let opts = options(&["--ty=get_tree", "--so=/tmp/s", "--q"]);
        assert_eq!(opts.msg_type, MessageType::GetTree);
        assert_eq!(opts.socket.as_deref(), Some("/tmp/s"));
        assert!(opts.quiet);

        let opts = options(&["--mon", "--ty", "subscribe", "[\"window\"]"]);
        assert!(opts.monitor);
        assert_eq!(opts.msg_type, MessageType::Subscribe);
        assert_eq!(opts.payload, "[\"window\"]");
    }

    #[test]
    fn parse_args_handles_multibyte_utf8_in_short_clusters_without_panicking() {
        assert_eq!(
            parse_args(["-rä"].map(str::to_owned)).unwrap_err(),
            "unknown option: -rä"
        );
        assert_eq!(
            parse_args(["-täödel"].map(str::to_owned)).unwrap_err(),
            "unknown message type: äödel"
        );
    }

    #[test]
    fn parse_args_preserves_early_actions_and_errors() {
        assert!(matches!(
            parse_args(["--help"].map(str::to_owned)).unwrap(),
            Invocation::Help
        ));
        assert!(matches!(
            parse_args(["--version"].map(str::to_owned)).unwrap(),
            Invocation::Version
        ));
        assert_eq!(
            parse_args(["--type"].map(str::to_owned)).unwrap_err(),
            "--type needs a value"
        );
        assert_eq!(
            parse_args(["--unknown"].map(str::to_owned)).unwrap_err(),
            "unknown option: --unknown"
        );
    }

    #[test]
    fn every_advertised_type_parses() {
        // The usage text is the contract; a name listed there must resolve.
        let listed: Vec<&str> = USAGE
            .lines()
            .skip_while(|line| !line.starts_with("TYPES:"))
            .take_while(|line| !line.starts_with("EXAMPLES:"))
            .flat_map(str::split_whitespace)
            .filter(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
            .filter(|word| !word.is_empty())
            .collect();
        assert!(
            listed.len() >= 14,
            "expected the full type list, got {listed:?}"
        );
        for name in listed {
            assert!(
                MessageType::from_name(name).is_some(),
                "usage lists unknown type {name}"
            );
        }
    }

    #[test]
    fn message_types_match_swaymsg_case_insensitively() {
        assert_eq!(
            MessageType::from_name("GET_TREE"),
            Some(MessageType::GetTree)
        );
        assert_eq!(
            MessageType::from_name("Command"),
            Some(MessageType::RunCommand)
        );
        assert_eq!(
            MessageType::from_name("run_command"),
            Some(MessageType::RunCommand)
        );
        assert_eq!(MessageType::from_name("get_nothing"), None);
    }

    #[test]
    fn monitor_needs_subscribe_and_the_later_output_flag_wins() {
        assert_eq!(
            parse_args(["-m", "-t", "get_tree"].map(str::to_owned)).unwrap_err(),
            "monitor can only be used with -t subscribe"
        );
        let Invocation::Execute(options) = parse_args(["-r", "-p"].map(str::to_owned)).unwrap()
        else {
            panic!("expected executable options");
        };
        assert!(options.pretty && !options.raw);
    }
}
