//! The one table of commands swayward's parser serves.
//!
//! Sway keeps a command's name, its `checkarg` and its handler together in a
//! `struct cmd_handler` (`sway/sway/commands.c:43-173`). This table does the
//! same, so a command is described in one place instead of being spread over
//! a name list, an arity match and a dispatch match that can disagree.

use super::*;

/// One command line, as sway's dispatcher sees it.
pub(super) struct Args<'a> {
    /// argv[0] as typed. Sway never unquotes or lowercases it.
    pub name: &'a str,
    /// argv[0] lowercased, which is how sway's `find_handler` compares it.
    pub lower: &'a str,
    /// argv[1..].
    pub rest: &'a [&'a str],
    /// The raw command text, for handlers that read their tail verbatim.
    pub input: &'a str,
}

type Handler = fn(&Args<'_>) -> Result<Command, ParseError>;

pub(super) struct CommandSpec {
    name: &'static str,
    /// The `checkarg` sway's handler runs before it reads argv.
    arity: Option<Expected>,
    /// Whether sway's `mode_handlers` table has this command, which is the
    /// subset `mode <name> <subcommand>` dispatches through
    /// (`sway/sway/commands/mode.c:11-21,80-84`).
    mode: bool,
    /// The name `checkarg` reports, when sway's handler is registered under
    /// an older spelling than the one it reports.
    arity_name: Option<&'static str>,
    /// Count the arguments from the raw text rather than the lexed words.
    /// Sway's `split_args` keeps criteria and `""` as single tokens, which
    /// the handlers that consume their unsplit tail are checked against
    /// (`sway/common/stringop.c:92-142`).
    raw_argc: bool,
    parse: Handler,
}

impl CommandSpec {
    /// Sway's `checkarg`, run before the handler reads argv.
    fn check_arity(&self, args: &Args<'_>) -> Result<(), ParseError> {
        let Some(expected) = self.arity else {
            return Ok(());
        };
        let argc = if self.raw_argc {
            sway_argc(args.input).saturating_sub(1)
        } else {
            args.rest.len()
        };
        Ok(checkarg(
            argc,
            self.arity_name.unwrap_or(self.name),
            expected,
        )?)
    }

    pub(super) fn parse(&self, args: &Args<'_>) -> Result<Command, ParseError> {
        self.check_arity(args)?;
        (self.parse)(args)
    }
}

/// The handler `name` names, compared as sway's `find_handler` compares it.
/// `name` is already lowercase.
pub(super) fn lookup(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.name == name)
}

/// Parse the subcommand of a `mode` command.
///
/// Sway dispatches it through `mode_handlers`, the handlers that build a
/// binding or set a variable, with `config->current_mode` pointed at the mode
/// for the duration (`sway/sway/commands/mode.c:11-21,80-84`). It is the same
/// table entry as at the top level, `checkarg` included, so the name and the
/// argument counts are not repeated here. `config_subcommand` reports a name
/// the table lacks as CMD_INVALID rather than as an unknown command
/// (`sway/sway/commands.c:175-186`), so a variable may still stand where the
/// subcommand goes.
///
/// The handlers that read their raw tail are not among them, which
/// `mode_handlers_never_read_their_raw_tail` holds to, so there is no command
/// text to pass on.
pub(super) fn parse_mode_subcommand(name: &str, rest: &[&str]) -> Result<Command, ParseError> {
    let lower = name.to_ascii_lowercase();
    let Some(spec) = lookup(&lower).filter(|spec| spec.mode) else {
        return Err(ParseError::invalid(format!(
            "Unknown/invalid command '{name}'"
        )));
    };
    spec.parse(&Args {
        name,
        lower: &lower,
        rest,
        input: "",
    })
}

macro_rules! spec {
    ($name:literal, $parse:expr) => {
        CommandSpec {
            name: $name,
            arity: None,
            arity_name: None,
            mode: false,
            raw_argc: false,
            parse: $parse,
        }
    };
    (mode $name:literal, $parse:expr) => {
        CommandSpec {
            mode: true,
            ..spec!($name, $parse)
        }
    };
    (mode $name:literal, $expected:expr, $parse:expr) => {
        CommandSpec {
            mode: true,
            ..spec!($name, $expected, $parse)
        }
    };
    ($name:literal, $expected:expr, $parse:expr) => {
        CommandSpec {
            arity: Some($expected),
            ..spec!($name, $parse)
        }
    };
    ($name:literal as $reported:literal, $expected:expr, $parse:expr) => {
        CommandSpec {
            arity_name: Some($reported),
            ..spec!($name, $expected, $parse)
        }
    };
    (raw $name:literal, $expected:expr, $parse:expr) => {
        CommandSpec {
            raw_argc: true,
            ..spec!($name, $expected, $parse)
        }
    };
}

use Expected::{AtLeast, EqualTo};

/// Every command swayward's parser accepts, with the `checkarg` sway runs
/// before the handler and the handler itself.
static COMMANDS: &[CommandSpec] = &[
    // Focus, movement and layout.
    spec!("focus", |a| parse_focus(a.rest)),
    spec!("move", AtLeast(1), |a| parse_move(a.rest)),
    spec!("layout", |a| parse_layout(a.rest)),
    spec!("split", EqualTo(1), |a| parse_split(a.rest)),
    spec!("splith", EqualTo(0), |_| Ok(Command::Split(Some(
        Layout::SplitH
    )))),
    spec!("splitv", EqualTo(0), |_| Ok(Command::Split(Some(
        Layout::SplitV
    )))),
    spec!("splitt", EqualTo(0), |_| Ok(Command::Split(Some(
        Layout::ToggleSplit
    )))),
    spec!("fullscreen", |a| parse_fullscreen(a.rest)),
    spec!("floating", |a| parse_floating(a.rest)),
    spec!("resize", |a| parse_resize(a.rest).map_err(|error| error
        .unless_container(
            "Cannot resize nothing",
            ErrorKind::Invalid
        ))),
    spec!("swap", AtLeast(4), |a| parse_swap(a.rest)),
    spec!("scratchpad", EqualTo(1), |a| parse_scratchpad(a.rest)),
    // Per-view properties.
    spec!("border", |a| parse_border(a.rest).map(Command::Border)),
    spec!("title_format", AtLeast(1), |a| Ok(Command::TitleFormat(
        join_words(a.rest)
    ))),
    spec!("sticky", EqualTo(1), |a| one(
        a.rest,
        "sticky <enable|disable|toggle>"
    )
    .map(|value| Command::Sticky(value.to_owned()))),
    spec!("urgent", |a| parse_urgent(a.rest)),
    spec!("opacity", |a| parse_opacity(a.rest)),
    spec!("inhibit_idle", |a| parse_inhibit_idle(a.rest)),
    spec!("shortcuts_inhibitor", EqualTo(1), |a| {
        parse_shortcuts_inhibitor(a.rest)
    }),
    spec!("allow_tearing", AtLeast(1), |a| parse_allow_tearing(a.rest)),
    spec!("max_render_time", |a| parse_max_render_time(a.rest)),
    spec!("kill", |_| Ok(Command::Kill)),
    spec!("mark", |a| parse_mark(a.rest)),
    spec!("unmark", |a| Ok(Command::Unmark(
        (!a.rest.is_empty()).then(|| join_words(a.rest))
    ))),
    // Workspaces and outputs.
    spec!("workspace", |a| parse_workspace_command(a.rest)),
    spec!("rename", |a| parse_rename(a.rest)),
    spec!("gaps", |a| parse_gaps(a.rest)),
    spec!("output", |a| parse_output_command(a.rest)),
    spec!("create_output", |_| Ok(Command::CreateOutput)),
    spec!("input", AtLeast(2), |a| parse_input_command(a.rest)),
    // Session.
    spec!("reload", EqualTo(0), |_| Ok(Command::Reload)),
    spec!("exit", EqualTo(0), |_| Ok(Command::Exit)),
    spec!("nop", |_| Ok(Command::Nop)),
    spec!(raw "exec", AtLeast(1), |a| parse_exec(a.input, a.name)),
    spec!(raw "exec_always", AtLeast(1), |a| parse_exec(a.input, a.name)),
    // Bindings and modes. Every one of these but `mode` itself is also a
    // `mode` subcommand (`sway/sway/commands/mode.c:11-21`).
    spec!(mode "bindsym", |a| parse_bind_command(a.rest, false, false)),
    spec!(mode "unbindsym", |a| parse_bind_command(a.rest, false, true)),
    spec!(mode "bindcode", |a| parse_bind_command(a.rest, true, false)),
    spec!(mode "unbindcode", |a| parse_bind_command(a.rest, true, true)),
    spec!(mode "bindswitch", |a| parse_switch_bind_command(a.rest, false)),
    spec!(mode "unbindswitch", |a| parse_switch_bind_command(a.rest, true)),
    // swayward has no gesture command-binding table to insert into, so these
    // are refused once their arguments are the ones sway's handler takes
    // (`sway/sway/commands/gesture.c:99-109`).
    spec!(mode "bindgesture", AtLeast(2), |_| Err(
        ParseError::unimplemented(GESTURE_BINDINGS)
    )),
    spec!(mode "unbindgesture", AtLeast(1), |_| Err(
        ParseError::unimplemented(GESTURE_BINDINGS)
    )),
    spec!("mode", AtLeast(1), |a| parse_mode(a.rest)),
    spec!(mode "set", |a| parse_set(a.rest)),
    spec!("bar", |a| parse_bar(a.rest)),
    // Window rules.
    spec!(raw "for_window", AtLeast(2), |a| parse_for_window(a.input, a.name)),
    spec!(raw "assign", AtLeast(2), |a| parse_assign(a.input, a.name)),
    spec!(raw "no_focus", AtLeast(1), |a| parse_no_focus(a.input, a.name)),
    // Session-wide settings. These come from sway's shared `handlers` table,
    // which serves both the config file and IPC
    // (`sway/sway/commands.c:43-100,160-173`). swayward stores the same
    // settings in KDL and re-applies the config after changing one. The
    // config-only `config_handlers` (workspace_layout, default_orientation,
    // primary_selection, xwayland, ...) are not searched at run time
    // (commands.c:102-110,156-163), so they are not listed.
    spec!("client.focused", |a| parse_client_colors(a.lower, a.rest)),
    spec!("client.focused_inactive", |a| parse_client_colors(
        a.lower, a.rest
    )),
    spec!("client.focused_tab_title", |a| parse_client_colors(
        a.lower, a.rest
    )),
    spec!("client.unfocused", |a| parse_client_colors(a.lower, a.rest)),
    spec!("client.urgent", |a| parse_client_colors(a.lower, a.rest)),
    spec!("focus_wrapping", EqualTo(1), |a| focus_wrapping(a.rest)),
    spec!(
        "force_focus_wrapping",
        EqualTo(1),
        |a| force_focus_wrapping(a.rest)
    ),
    spec!("hide_edge_borders", AtLeast(1), |a| hide_edge_borders(
        a.rest
    )),
    spec!("smart_borders", EqualTo(1), |a| smart_borders(a.rest)),
    spec!("smart_gaps", AtLeast(1), |a| smart_gaps(a.rest)),
    spec!("show_marks", AtLeast(1), |a| show_marks(a.rest)),
    spec!("title_align", AtLeast(1), |a| title_align(a.rest)),
    spec!("tiling_drag", EqualTo(1), |a| tiling_drag(a.rest)),
    spec!("tiling_drag_threshold", EqualTo(1), |a| {
        tiling_drag_threshold(a.rest)
    }),
    spec!("force_display_urgency_hint", AtLeast(1), |a| {
        force_display_urgency_hint(a.rest)
    }),
    spec!("focus_on_window_activation", EqualTo(1), |a| {
        focus_on_window_activation(a.rest)
    }),
    spec!("focus_follows_mouse", EqualTo(1), |a| focus_follows_mouse(
        a.rest
    )),
    spec!("workspace_auto_back_and_forth", EqualTo(1), |a| {
        workspace_auto_back_and_forth(a.rest)
    }),
    spec!("default_border", AtLeast(1), |a| default_border(
        a.lower, a.rest
    )),
    spec!("default_floating_border", AtLeast(1), |a| default_border(
        a.lower, a.rest
    )),
    spec!("new_window" as "default_border", AtLeast(1), |a| {
        default_border(a.lower, a.rest)
    }),
    spec!("new_float" as "default_floating_border", AtLeast(1), |a| {
        default_border(a.lower, a.rest)
    }),
    spec!("popup_during_fullscreen", EqualTo(1), |a| {
        popup_during_fullscreen(a.rest)
    }),
    spec!("floating_modifier", |a| floating_modifier(a.rest)),
    spec!("mouse_warping", EqualTo(1), |a| mouse_warping(a.rest)),
    spec!("font", AtLeast(1), |a| titlebar_font(a.rest)),
    spec!("titlebar_border_thickness", |a| {
        titlebar_border_thickness(a.rest)
    }),
    spec!("titlebar_padding", AtLeast(1), |a| titlebar_padding(a.rest)),
    spec!("floating_minimum_size", EqualTo(3), |a| floating_size(
        a.lower, a.rest
    )),
    spec!("floating_maximum_size", EqualTo(3), |a| floating_size(
        a.lower, a.rest
    )),
];

/// Every command name in the table, for tests that sweep all of them.
#[cfg(test)]
pub(super) fn names() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|spec| spec.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_listed_once_and_in_lowercase() {
        for spec in COMMANDS {
            assert_eq!(spec.name, spec.name.to_ascii_lowercase(), "{}", spec.name);
            assert_eq!(
                COMMANDS
                    .iter()
                    .filter(|other| other.name == spec.name)
                    .count(),
                1,
                "{}",
                spec.name
            );
        }
    }

    /// Sway's `mode_handlers` (`sway/sway/commands/mode.c:11-21`), which is
    /// the one place these names are listed.
    #[test]
    fn mode_subcommands_are_sways_mode_handlers() {
        let mut names = COMMANDS
            .iter()
            .filter(|spec| spec.mode)
            .map(|spec| spec.name)
            .collect::<Vec<_>>();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "bindcode",
                "bindgesture",
                "bindswitch",
                "bindsym",
                "set",
                "unbindcode",
                "unbindgesture",
                "unbindswitch",
                "unbindsym",
            ]
        );
    }

    /// [`parse_mode_subcommand`] has no command text to give a handler that
    /// counts its arguments from one, so none of them may be a subcommand.
    #[test]
    fn mode_handlers_never_read_their_raw_tail() {
        assert!(COMMANDS.iter().all(|spec| !(spec.mode && spec.raw_argc)));
    }

    /// Only the handlers that read their raw tail count arguments from it.
    #[test]
    fn raw_argument_counting_is_limited_to_tail_handlers() {
        let raw = COMMANDS
            .iter()
            .filter(|spec| spec.raw_argc)
            .map(|spec| spec.name)
            .collect::<Vec<_>>();
        assert_eq!(
            raw,
            ["exec", "exec_always", "for_window", "assign", "no_focus"]
        );
    }
}
