//! Runs the built swaywardmsg against a one-connection fake sway IPC server.
//!
//! Each expected output was captured from pinned swaymsg
//! (sway 1.12-88869399, `sway/swaymsg/main.c`) against the same replies.

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// A private socket path, never `$SWAYSOCK`. Like the compositor's test
/// sockets it lives in /var/tmp, on disk and short enough for `sun_path`.
fn socket_path() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    std::env::var_os("SWAYWARD_TEST_TMPDIR")
        .map_or_else(|| PathBuf::from("/var/tmp"), PathBuf::from)
        .join(format!(
            "swaywardmsg-test-{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
}

fn frame(msg_type: u32, payload: &str) -> Vec<u8> {
    let mut frame = b"i3-ipc".to_vec();
    frame.extend(u32::try_from(payload.len()).unwrap().to_ne_bytes());
    frame.extend(msg_type.to_ne_bytes());
    frame.extend(payload.as_bytes());
    frame
}

/// How long the fake server waits for the client, and the client may run.
/// A client that never connects or never exits fails the test instead of
/// hanging it.
const DEADLINE: Duration = Duration::from_secs(10);

/// Answer one request with `reply` (or never, if `None`), then send
/// `events`, then close.
fn run(args: &[&str], reply: Option<&str>, events: &[(u32, &str)]) -> (Output, Duration) {
    run_with_stdout(args, reply, events, Stdio::piped())
}

fn run_with_stdout(
    args: &[&str],
    reply: Option<&str>,
    events: &[(u32, &str)],
    stdout: Stdio,
) -> (Output, Duration) {
    let path = socket_path();
    let listener = UnixListener::bind(&path).unwrap();
    let reply = reply.map(str::to_owned);
    let events = events
        .iter()
        .map(|(kind, payload)| frame(*kind, payload))
        .collect::<Vec<_>>();
    listener.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        let started = Instant::now();
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if started.elapsed() > DEADLINE {
                        return;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("accept: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        let mut header = [0u8; 14];
        stream.read_exact(&mut header).unwrap();
        let len = u32::from_ne_bytes(header[6..10].try_into().unwrap());
        let msg_type = u32::from_ne_bytes(header[10..14].try_into().unwrap());
        let mut body = vec![0u8; len as usize];
        stream.read_exact(&mut body).unwrap();
        let Some(reply) = reply else {
            thread::sleep(Duration::from_secs(5));
            return;
        };
        stream.write_all(&frame(msg_type, &reply)).unwrap();
        for event in events {
            thread::sleep(Duration::from_millis(20));
            let _ = stream.write_all(&event);
        }
        thread::sleep(Duration::from_millis(100));
    });
    let started = Instant::now();
    let child = Command::new(env!("CARGO_BIN_EXE_swaywardmsg"))
        .arg("-s")
        .arg(&path)
        .args(args)
        .env_remove("SWAYSOCK")
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = wait_for_client(child, started);
    let elapsed = started.elapsed();
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
    (output, elapsed)
}

fn wait_for_client(mut child: Child, started: Instant) -> Output {
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() >= DEADLINE {
            let _ = child.kill();
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> &str {
    std::str::from_utf8(&output.stdout).unwrap()
}

const VERSION: &str =
    r#"{"human_readable": "1.12-oracle", "major": 1, "loaded_config_file_name": "/c"}"#;

#[test]
fn message_types_are_case_insensitive() {
    let (output, received) = run_capture(&["-r", "-t", "GET_VERSION"], true, true);
    assert_eq!(received, Some((7, String::new())));
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout(&output),
        "{\n  \"human_readable\": \"1.12-oracle\",\n  \"major\": 1,\n  \
         \"loaded_config_file_name\": \"\\/c\"\n}\n"
    );
}

#[test]
fn subscribe_prints_one_event_and_not_the_reply() {
    let events = [
        (0x8000_0007, r#"{"first": true, "payload": ""}"#),
        (0x8000_0007, r#"{"first": false, "payload": "two"}"#),
    ];
    let (output, _) = run(
        &["-r", "-t", "subscribe", r#"["tick"]"#],
        Some(r#"{"success": true}"#),
        &events,
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), "{ \"first\": true, \"payload\": \"\" }\n");

    let (output, _) = run(
        &["-r", "-m", "-t", "subscribe", r#"["tick"]"#],
        Some(r#"{"success": true}"#),
        &events,
    );
    // swaymsg -m exits 1 when the compositor closes the connection.
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stdout(&output),
        "{ \"first\": true, \"payload\": \"\" }\n{ \"first\": false, \"payload\": \"two\" }\n"
    );
}

/// The write end of a pipe nobody reads, as `swaywardmsg ... | head -c0`
/// leaves it.
fn closed_stdout() -> Stdio {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    writer.into()
}

#[test]
fn a_closed_stdout_exits_quietly_with_the_reply_status() {
    let event = (0x8000_0007, r#"{"first": true, "payload": ""}"#);
    let cases: &[(&[&str], &str, i32)] = &[
        (&["-r", "-t", "get_version"], VERSION, 0),
        (&["-p", "-t", "get_version"], VERSION, 0),
        // A summary without a trailing newline, which a line-buffered stdout
        // would hold back.
        (&["-p", "nop"], r#"[{"success": false}]"#, 2),
        (&["-r", "nop"], r#"[{"success": false}]"#, 2),
        (&["-r", "nop"], r#"[{"success": true}]"#, 0),
        (
            &["-r", "-t", "subscribe", r#"["tick"]"#],
            r#"{"success": true}"#,
            0,
        ),
        (
            &["-r", "-m", "-t", "subscribe", r#"["tick"]"#],
            r#"{"success": true}"#,
            0,
        ),
        (
            &["-r", "-t", "subscribe", r#"["nope"]"#],
            r#"{"success": false}"#,
            2,
        ),
    ];
    for (args, reply, status) in cases {
        let (output, _) = run_with_stdout(args, Some(reply), &[event, event], closed_stdout());
        assert_eq!(output.status.code(), Some(*status), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
    }

    for flag in ["--help", "--version"] {
        let output = Command::new(env!("CARGO_BIN_EXE_swaywardmsg"))
            .arg(flag)
            .stdout(closed_stdout())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{flag}: {output:?}");
        assert!(output.stderr.is_empty(), "{flag}: {output:?}");
    }
}

#[test]
fn a_silent_compositor_times_out_after_three_seconds() {
    let (output, elapsed) = run(&["-t", "get_version"], None, &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        (Duration::from_millis(2500)..Duration::from_millis(4500)).contains(&elapsed),
        "{elapsed:?}"
    );
}

#[test]
fn pretty_output_is_swaymsgs_summary() {
    let reply =
        r#"[{"success": true}, {"success": false, "error": "bad / thing"}, {"success": false}]"#;
    let (output, _) = run(&["-p", "nop"], Some(reply), &[]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stdout(&output),
        "Error: bad / thing\nAn unknown error occurred"
    );

    let workspaces = r#"[{"name": "1", "focused": true, "visible": true, "urgent": false, "output": "HEADLESS-1", "layout": "splith", "representation": "H[foot]"}, {"name": "2", "focused": false, "visible": false, "urgent": true, "output": "HEADLESS-1", "layout": "tabbed", "representation": null}]"#;
    let (output, _) = run(&["-p", "-t", "get_workspaces"], Some(workspaces), &[]);
    assert_eq!(
        stdout(&output),
        "Workspace 1 (focused)\n  Output: HEADLESS-1\n  Layout: splith\n  Representation: H[foot]\n\n\
         Workspace 2 (off-screen) (urgent)\n  Output: HEADLESS-1\n  Layout: tabbed\n  Representation: (null)\n\n"
    );

    let tree = r#"{"id": 1, "name": "root", "type": "root", "nodes": [{"id": 4, "name": "t", "type": "con", "shell": "xdg_shell", "pid": 42, "app_id": "foot", "nodes": []}], "floating_nodes": [{"id": 6, "name": "f", "type": "floating_con", "shell": "xdg_shell", "pid": 7, "app_id": null, "window_properties": {"class": "C", "instance": "I"}, "window": 4660, "nodes": []}]}"#;
    let (output, _) = run(&["-p", "-t", "get_tree"], Some(tree), &[]);
    assert_eq!(
        stdout(&output),
        "#1: root \"root\"\n  #4: con \"t\" (xdg_shell, pid: 42, app_id: \"foot\")\n  \
         #6: floating_con \"f\" (xdg_shell, pid: 7, instance: \"I\", class: \"C\", X11 window: 0x1234)\n"
    );

    let (output, _) = run(&["-p", "-t", "get_version"], Some(VERSION), &[]);
    assert_eq!(stdout(&output), "sway version 1.12-oracle\n");
}

#[test]
fn version_prints_the_swayward_version_without_connecting() {
    for flag in ["--version", "-v"] {
        let output = Command::new(env!("CARGO_BIN_EXE_swaywardmsg"))
            .arg(flag)
            .env("SWAYSOCK", "/nonexistent/swaywardmsg-version-test.sock")
            .output()
            .unwrap();
        assert!(output.status.success(), "{flag}: {output:?}");
        assert_eq!(
            stdout(&output),
            format!("swaywardmsg {}\n", swayward_ipc::version::version())
        );
        assert!(stdout(&output).starts_with(&format!(
            "swaywardmsg {} (",
            swayward_ipc::version::SWAYWARD_VERSION
        )));
    }
}

/// Run `swaywardmsg` against a one-connection fake IPC server that records the
/// received `(msg_type, payload)` frame. Any `"{SOCK}"` entry in `args` is
/// replaced with the temp socket path; if `pass_socket_flag` is true, `-s <path>`
/// is prepended automatically.
fn run_capture(
    args: &[&str],
    pass_socket_flag: bool,
    with_server: bool,
) -> (Output, Option<(u32, String)>) {
    let path = socket_path();
    let path_str = path.to_str().unwrap().to_owned();
    let (server, stop) = if with_server {
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || {
            let started = Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if stop_flag.load(Ordering::Relaxed) || started.elapsed() > DEADLINE {
                            return None;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("accept: {error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(DEADLINE)).unwrap();
            stream.set_write_timeout(Some(DEADLINE)).unwrap();
            let mut header = [0u8; 14];
            stream.read_exact(&mut header).unwrap();
            let len = u32::from_ne_bytes(header[6..10].try_into().unwrap());
            let msg_type = u32::from_ne_bytes(header[10..14].try_into().unwrap());
            let mut body = vec![0u8; len as usize];
            stream.read_exact(&mut body).unwrap();
            let payload = String::from_utf8(body).unwrap();
            let reply = if msg_type == 7 {
                VERSION
            } else {
                r#"[{"success": true}]"#
            };
            stream.write_all(&frame(msg_type, reply)).unwrap();
            Some((msg_type, payload))
        });
        (Some(handle), Some(stop))
    } else {
        (None, None)
    };

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_swaywardmsg"));
    if pass_socket_flag {
        cmd.arg("-s").arg(&path);
    }
    for arg in args {
        cmd.arg(arg.replace("{SOCK}", &path_str));
    }
    let started = Instant::now();
    let child = cmd
        .env_remove("SWAYSOCK")
        .env_remove("I3SOCK")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = wait_for_client(child, started);

    if let Some(stop) = stop {
        stop.store(true, Ordering::Relaxed);
    }
    let _ = std::fs::remove_file(&path);
    let received = server.and_then(|server| {
        let deadline = Instant::now() + DEADLINE;
        while !server.is_finished() {
            assert!(Instant::now() < deadline, "fake IPC server timed out");
            thread::sleep(Duration::from_millis(5));
        }
        server.join().unwrap()
    });
    (output, received)
}

const VERSION_JSON: &str = "{\n  \"human_readable\": \"1.12-oracle\",\n  \"major\": 1,\n  \
                            \"loaded_config_file_name\": \"\\/c\"\n}\n";
const VERSION_PRETTY: &str = "sway version 1.12-oracle\n";
const CMD_JSON: &str = "[\n  {\n    \"success\": true\n  }\n]\n";

#[test]
fn cli_option_forms_match_swaymsg_1_12_goldens() {
    // Each row was captured directly from `swaymsg version 1.12` against the
    // same fake IPC server (exit code, received frame, stdout, stderr emptiness).
    struct Golden {
        name: &'static str,
        args: &'static [&'static str],
        pass_socket_flag: bool,
        with_server: bool,
        code: i32,
        received: Option<(u32, &'static str)>,
        stdout: &'static str,
        stderr_empty: bool,
    }

    const GOLDENS: &[Golden] = &[
        Golden {
            name: "double_dash_payload",
            args: &["-", "-r", "before", "--", "-p", "--help", "--", "-"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((0, "- before -p --help -- -")),
            stdout: CMD_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "double_dash_twice",
            args: &["a", "--", "b", "--", "c"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((0, "a b -- c")),
            stdout: CMD_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "double_dash_dash_q_payload",
            args: &["--", "-q"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((0, "-q")),
            stdout: CMD_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "long_equals_type",
            args: &["-r", "--type=get_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "long_equals_socket",
            args: &["-r", "--socket={SOCK}", "--type=get_version"],
            pass_socket_flag: false,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "long_prefix_type_eq",
            args: &["-r", "--ty=get_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "long_prefix_type_sep",
            args: &["-r", "--ty", "get_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "long_prefix_socket_eq",
            args: &["-r", "--so={SOCK}", "-t", "get_version"],
            pass_socket_flag: false,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "long_prefix_quiet",
            args: &["--q", "-t", "get_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: "",
            stderr_empty: true,
        },
        Golden {
            name: "short_attached_type",
            args: &["-r", "-tget_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "short_attached_socket",
            args: &["-r", "-s{SOCK}", "-tget_version"],
            pass_socket_flag: false,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "cluster_rq",
            args: &["-rq", "-tget_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: "",
            stderr_empty: true,
        },
        Golden {
            name: "cluster_rp_pretty_wins",
            args: &["-rp", "-tget_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_PRETTY,
            stderr_empty: true,
        },
        Golden {
            name: "cluster_pr_raw_wins",
            args: &["-pr", "-tget_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: VERSION_JSON,
            stderr_empty: true,
        },
        Golden {
            name: "cluster_rqt_attached",
            args: &["-rqtget_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: "",
            stderr_empty: true,
        },
        Golden {
            name: "cluster_qs_consumes_socket_next",
            args: &["-qs", "{SOCK}", "-t", "get_version"],
            pass_socket_flag: false,
            with_server: true,
            code: 0,
            received: Some((7, "")),
            stdout: "",
            stderr_empty: true,
        },
        Golden {
            name: "err_quiet_cluster_silent",
            args: &["-qtv"],
            pass_socket_flag: true,
            with_server: true,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: true,
        },
        Golden {
            name: "err_nonquiet_cluster_prints",
            args: &["-tv"],
            pass_socket_flag: true,
            with_server: true,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: false,
        },
        Golden {
            name: "err_double_dash_q_prints_when_no_socket",
            args: &["--", "-q"],
            pass_socket_flag: false,
            with_server: false,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: false,
        },
        Golden {
            name: "err_long_bool_with_value",
            args: &["--raw=yes"],
            pass_socket_flag: true,
            with_server: true,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: false,
        },
        Golden {
            name: "err_unknown_long",
            args: &["--unknown"],
            pass_socket_flag: true,
            with_server: true,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: false,
        },
        Golden {
            name: "err_utf8_cluster_flag",
            args: &["-rä"],
            pass_socket_flag: true,
            with_server: true,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: false,
        },
        Golden {
            name: "err_utf8_attached_type",
            args: &["-täödel"],
            pass_socket_flag: true,
            with_server: true,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: false,
        },
        Golden {
            name: "err_monitor_without_subscribe",
            args: &["-rm", "-tget_version"],
            pass_socket_flag: true,
            with_server: true,
            code: 1,
            received: None,
            stdout: "",
            stderr_empty: false,
        },
    ];

    for g in GOLDENS {
        let (output, received) = run_capture(g.args, g.pass_socket_flag, g.with_server);
        assert_eq!(output.status.code(), Some(g.code), "{}: {output:?}", g.name);
        assert_eq!(
            received.as_ref().map(|(t, p)| (*t, p.as_str())),
            g.received,
            "{}",
            g.name
        );
        assert_eq!(stdout(&output), g.stdout, "{}", g.name);
        assert_eq!(
            output.stderr.is_empty(),
            g.stderr_empty,
            "{}: stderr={:?}",
            g.name,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
