//! Which parser rejections refuse a command that sway accepts.
//!
//! Every rule here names what sway accepts, so a misspelt command is never
//! reported as merely unimplemented. The rejections are built here, from the
//! arguments, rather than classified afterwards from their text.

use std::ops::RangeInclusive;

use super::ParseError;

pub(super) const URGENT_POLICY: &str =
    "urgent allow|deny requires client urgency-request policy support";
pub(super) const GESTURE_BINDINGS: &str = "gesture events have no sway command-binding model";
pub(super) const BAR_CONFIGURATION: &str =
    "bar configuration is unsupported because swayward does not manage bars";
pub(super) const BINDSWITCH_RELOAD: &str =
    "bindswitch --reload requires tracked per-device switch state during reload";
pub(super) const INPUT_SUBCOMMAND: &str =
    "only input <identifier> xkb_switch_layout <next|prev|index> is supported";
pub(super) const ADAPTIVE_SYNC_TOGGLE: &str = "adaptive_sync toggle is not implemented";
pub(super) const CLIENT_COLOURS: &str =
    "client colour commands are unsupported because sway window-border colours are not fully rendered";
pub(super) const HIDE_EDGE_BORDERS_I3: &str =
    "hide_edge_borders --i3 is unsupported because swayward cannot hide a lone tab's title bar";
pub(super) const SWAP_ID: &str =
    "swap container with id is unsupported because X11 window IDs are unavailable";

/// Sway commands swayward has no handler for at all, with the fewest
/// arguments sway's own handler accepts. Both of these take any arguments and
/// do nothing (`sway/sway/commands/client.c:79-82`). The gesture commands are
/// in [`super::spec`] instead, because swayward's parser does reach them.
const COMMANDS: &[(&str, usize)] = &[("client.background", 0), ("client.placeholder", 0)];

const ONE: RangeInclusive<usize> = 1..=1;
const AT_LEAST_ONE: RangeInclusive<usize> = 1..=usize::MAX;

/// The `seat` subcommands (`sway/sway/commands/seat.c:11-27`), with the
/// argument counts each handler's `checkarg` accepts
/// (`sway/sway/commands/seat/*.c`).
const SEAT_SUBCOMMANDS: &[(&str, RangeInclusive<usize>)] = &[
    ("attach", AT_LEAST_ONE),
    ("cursor", 2..=usize::MAX),
    ("fallback", ONE),
    ("hide_cursor", 1..=2),
    ("idle_inhibit", AT_LEAST_ONE),
    ("idle_wake", AT_LEAST_ONE),
    ("keyboard_grouping", ONE),
    ("pointer_constraint", ONE),
    ("shortcuts_inhibitor", ONE),
    ("xcursor_theme", 1..=2),
];

/// The other `input` subcommands sway runs outside its config file
/// (`sway/sway/commands/input.c:10-44`), with the argument counts each
/// handler's `checkarg` accepts (`sway/sway/commands/input/*.c`).
const INPUT_SUBCOMMANDS: &[(&str, RangeInclusive<usize>)] = &[
    ("accel_profile", AT_LEAST_ONE),
    ("calibration_matrix", 6..=6),
    ("click_method", AT_LEAST_ONE),
    ("clickfinger_button_map", AT_LEAST_ONE),
    ("drag", AT_LEAST_ONE),
    ("drag_lock", AT_LEAST_ONE),
    ("dwt", AT_LEAST_ONE),
    ("dwtp", AT_LEAST_ONE),
    ("events", AT_LEAST_ONE),
    ("left_handed", AT_LEAST_ONE),
    ("map_from_region", 2..=2),
    ("map_to_output", ONE),
    ("map_to_region", 4..=4),
    ("middle_emulation", AT_LEAST_ONE),
    ("natural_scroll", AT_LEAST_ONE),
    ("pointer_accel", AT_LEAST_ONE),
    ("repeat_delay", ONE),
    ("repeat_rate", ONE),
    ("rotation_angle", AT_LEAST_ONE),
    ("scroll_button", AT_LEAST_ONE),
    ("scroll_button_lock", AT_LEAST_ONE),
    ("scroll_factor", AT_LEAST_ONE),
    ("scroll_method", AT_LEAST_ONE),
    ("tap", AT_LEAST_ONE),
    ("tap_button_map", AT_LEAST_ONE),
    ("tool_mode", 2..=usize::MAX),
    ("xkb_file", ONE),
    ("xkb_layout", ONE),
    ("xkb_model", ONE),
    ("xkb_options", ONE),
    ("xkb_rules", ONE),
    ("xkb_variant", ONE),
];

/// Whether `args`, a subcommand and its arguments, names an entry of
/// `table`, matched case-insensitively as sway's `find_handler` does
/// (`sway/sway/commands.c:145-160`), with an argument count it accepts.
fn subcommand_accepts(table: &[(&str, RangeInclusive<usize>)], args: &[&str]) -> bool {
    let Some((name, values)) = args.split_first() else {
        return false;
    };
    table.iter().any(|(handler, counts)| {
        handler.eq_ignore_ascii_case(name) && counts.contains(&values.len())
    })
}

/// The other `output` subcommands sway has
/// (`sway/sway/commands/output.c:9-34`), with the argument counts each
/// handler accepts (`sway/sway/commands/output/*.c`). `background` needs the
/// scaling mode as well as the file (`background.c:33-40`), and `unplug`
/// takes none (`unplug.c:30-44`).
const OUTPUT_SUBCOMMANDS: &[(&str, RangeInclusive<usize>)] = &[
    ("allow_tearing", AT_LEAST_ONE),
    ("background", 2..=usize::MAX),
    ("bg", 2..=usize::MAX),
    ("color_profile", AT_LEAST_ONE),
    ("hdr", AT_LEAST_ONE),
    ("max_render_time", AT_LEAST_ONE),
    ("scale_filter", AT_LEAST_ONE),
    ("subpixel", AT_LEAST_ONE),
    ("unplug", 0..=usize::MAX),
];

/// Whether sway's `color_profile` handler reads `args` as a profile instead
/// of refusing them as invalid (`sway/sway/commands/output/color_profile.c:
/// 54-131`). The handler has no `checkarg`: it takes an optional
/// `--device-primaries` before a `gamma22`, `srgb` or `icc` profile, each
/// compared with `strcmp`; `icc` needs the file after it, and is the one
/// profile `--device-primaries` cannot precede.
fn color_profile_accepts(args: &[&str]) -> bool {
    // The flag is only recognised when something follows it (`argc >= 2`).
    let (device_primaries, args) = match args {
        [first, rest @ ..] if !rest.is_empty() && *first == "--device-primaries" => (true, rest),
        _ => (false, args),
    };
    match args {
        ["gamma22", ..] | ["srgb", ..] => true,
        ["icc", path, ..] if !path.trim().is_empty() => !device_primaries,
        _ => false,
    }
}

/// The other options sway's key bindings take
/// (`sway/sway/commands/bind.c:354-377`).
const BIND_OPTIONS: &[&str] = &[
    "--border",
    "--exclude-titlebar",
    "--to-code",
    "--whole-window",
];

/// The rejection of a command name swayward has no handler for.
///
/// Sway has handlers for a few of these, so the refusal is a gap rather than
/// a mistake when the arguments are ones sway's handler accepts.
pub(super) fn unknown_command(args: &super::Args<'_>) -> ParseError {
    let refused_outright = COMMANDS
        .iter()
        .find(|(command, _)| *command == args.lower)
        .is_some_and(|(_, minimum)| args.rest.len() >= *minimum);
    // Sway's `seat` handler dispatches on its second argument
    // (`sway/sway/commands/seat.c:30-60`).
    let seat = args.lower == "seat"
        && args
            .rest
            .get(1..)
            .is_some_and(|rest| subcommand_accepts(SEAT_SUBCOMMANDS, rest));
    ParseError::unknown_command(format!("Unknown/invalid command '{}'", args.name))
        .unimplemented_when(refused_outright || seat)
}

/// The refusal of an `input` subcommand swayward has no handler for, which
/// sway runs when it is one of its own with an argument count it accepts.
pub(super) fn input_subcommand(rest: &[&str]) -> ParseError {
    let accepted = rest
        .get(1..)
        .is_some_and(|args| subcommand_accepts(INPUT_SUBCOMMANDS, args));
    ParseError::invalid(INPUT_SUBCOMMAND).unimplemented_when(accepted)
}

/// The refusal of an `output` subcommand swayward has no handler for, which
/// sway runs when it is one of its own with an argument count it accepts.
pub(super) fn output_subcommand(name: &str, rest: &[&str]) -> ParseError {
    let mut args = Vec::with_capacity(rest.len() + 1);
    args.push(name);
    args.extend_from_slice(rest);
    // `color_profile` reads its own arguments past the one the table counts,
    // and refuses the rest as CMD_INVALID.
    let accepted = subcommand_accepts(OUTPUT_SUBCOMMANDS, &args)
        && (!name.eq_ignore_ascii_case("color_profile") || color_profile_accepts(rest));
    ParseError::invalid(format!("Invalid output subcommand: {name}.")).unimplemented_when(accepted)
}

/// The refusal of a binding option swayward has no handler for.
pub(super) fn bind_option(command: &str, option: &str) -> ParseError {
    ParseError::invalid(format!("unsupported {command} option {option}"))
        .unimplemented_when(BIND_OPTIONS.contains(&option))
}

#[cfg(test)]
mod tests {
    use crate::command::{parse_with_variables, FocusedNode};

    /// Whether the first rejection in `input` is marked unimplemented.
    /// Every input here must be refused as CMD_INVALID
    fn unimplemented(input: &str) -> bool {
        let failure = parse_with_variables(input, &[])
            .into_iter()
            .find_map(Result::err)
            .unwrap_or_else(|| panic!("{input} is accepted"));
        let unimplemented = failure.is_unimplemented();
        let outcome = failure.resolve(FocusedNode::View);
        assert_eq!(outcome.parse_error, Some(true), "{input}");
        unimplemented
    }

    #[test]
    fn commands_sway_accepts_are_marked_unimplemented() {
        for input in [
            // The probes tests/sway/compatibility.toml records as rejected.
            "bindgesture swipe:3:left nop",
            "unbindgesture swipe:3:left",
            "client.background #000000",
            "client.placeholder #000000 #0c0c0c #ffffff",
            "client.focused #4c7899 #285577 #ffffff #2e9ef4 #285577",
            "client.focused_inactive #333333 #5f676a #ffffff #484e50 #5f676a",
            "client.unfocused #333333 #222222 #888888 #292d2e #222222",
            "client.urgent #2f343a #900000 #ffffff #900000 #900000",
            "seat seat0 hide_cursor 1000",
            "seat * hide_cursor when-typing enable",
            "seat - cursor move 10 10",
            // Forms of an implemented command.
            "urgent allow",
            "bar bar-0 position top",
            "bindswitch --reload lid:on nop",
            "bindsym --to-code Mod4+a nop",
            "bindsym --whole-window button1 nop",
            "unbindcode --border 38",
            "mode resize bindsym --to-code Mod4+a nop",
            "mode resize bindgesture swipe:3:left nop",
            "mode resize unbindgesture swipe:3:left",
            "input type:touchpad tap enabled",
            "input type:touchpad TAP enabled",
            "input type:touchpad calibration_matrix 1 0 0 0 1 0",
            "input * XKB_Layout us",
            "output eDP-1 bg #000000 solid_color",
            "output eDP-1 unplug",
            "output eDP-1 color_profile srgb",
            "output eDP-1 color_profile --device-primaries gamma22",
            "output eDP-1 color_profile icc /nonexistent.icc",
            "output eDP-1 scale 2 Subpixel rgb",
            "output eDP-1 adaptive_sync toggle",
            "hide_edge_borders --i3 smart",
            "swap container with id 1",
            // X11 criteria, wherever a criteria list is read.
            "[class=\"Firefox\"] kill",
            "for_window [window_role=\"pop-up\"] floating enable",
            "assign [instance=\"term\"] workspace 2",
            "no_focus [window_type=\"dialog\"]",
            "[class=\"Firefox\" app_id=\"foot\"] kill",
            "[id=42] kill",
        ] {
            assert!(unimplemented(input), "{input}");
        }
    }

    #[test]
    fn mistakes_are_not_marked_unimplemented() {
        for input in [
            "kil",
            // Fewer arguments than sway's handler takes.
            "seat",
            "seat seat0",
            "seat seat0 hide_cursorr 1000",
            "seat seat0 fallback",
            "seat seat0 hide_cursor when-typing enable 1000",
            "input * tap",
            "input * calibration_matrix 1 0 0",
            "bindgesture swipe:3:left",
            "unbindgesture",
            "mode resize bindgesture swipe:3:left",
            "input *",
            "resize rgrow width 10px",
            "focus sideways",
            "urgent",
            "bindsym --to-cod Mod4+a nop",
            "bindswitch --to-code lid:on nop",
            "input type:touchpad tapp enabled",
            "input type:touchpad",
            "output eDP-1 backgroundd #000000 solid_color",
            // Fewer arguments than sway's own output handler takes
            // (`sway/sway/commands/output/background.c:33-40`).
            "output eDP-1 bg",
            "output eDP-1 bg #000000",
            "output eDP-1 hdr",
            // `icc` without its file, and the other arguments
            // `color_profile` itself refuses
            // (`sway/sway/commands/output/color_profile.c:84-131`).
            "output eDP-1 color_profile icc",
            "output eDP-1 color_profile --device-primaries icc /nonexistent.icc",
            "output eDP-1 color_profile --device-primaries",
            "output eDP-1 color_profile gamma",
            "output eDP-1 color_profile",
            "output * adaptive_sync toggle",
            "hide_edge_borders --i3 sideways",
            "swap container with pid 1",
            "[klass=\"Firefox\"] kill",
            // Sway requires a value (`sway/criteria.c:635-642`) and checks
            // every token.
            "[class] kill",
            "for_window [window_role] floating enable",
            "[id=x] kill",
            "[class=\"Firefox\" bogus=\"x\"] kill",
            "inhibit_idle always",
        ] {
            assert!(!unimplemented(input), "{input}");
        }
    }
}
