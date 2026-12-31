use super::*;

/// `client.<class> <border> <background> <text> [indicator] [child_border]`
/// (`sway/sway/commands/client.c`).
pub(super) fn parse_client_colors(name: &str, args: &[&str]) -> Result<Command, ParseError> {
    checkarg(args.len(), name, Expected::AtLeast(3))?;
    checkarg(args.len(), name, Expected::AtMost(5))?;

    let Some(class) = ClientColorClass::ALL
        .into_iter()
        .find(|class| class.command_name() == name)
    else {
        return Err(ParseError::unknown_command(format!(
            "Unknown/invalid command '{name}'"
        )));
    };
    // sway/sway/config.c initializes a different indicator per class.
    let default_indicator = match class {
        ClientColorClass::Focused | ClientColorClass::FocusedTabTitle => "#2e9ef4ff",
        ClientColorClass::FocusedInactive => "#484e50ff",
        ClientColorClass::Unfocused => "#292d2eff",
        ClientColorClass::Urgent => "#900000ff",
    };
    let [border, background, text, rest @ ..] = args else {
        return Err(arity_error(args.len(), name, Expected::AtLeast(3)).into());
    };
    let properties = [
        ("border", *border),
        ("background", *background),
        ("text", *text),
        (
            "indicator",
            rest.first().copied().unwrap_or(default_indicator),
        ),
        ("child_border", rest.get(1).copied().unwrap_or(background)),
    ];
    let mut parsed = [[0; 4]; 5];
    for (slot, (property, value)) in parsed.iter_mut().zip(properties) {
        *slot =
            parse_sway_color(value).ok_or_else(|| format!("Invalid {property} color {value}"))?;
    }
    let [border, background, text, ..] = parsed;

    if class != ClientColorClass::FocusedTabTitle {
        return Err(ParseError::unimplemented(CLIENT_COLOURS));
    }

    Ok(Command::SetClientColors {
        class,
        colors: ClientColors {
            border,
            background,
            text,
        },
    })
}

pub(super) fn parse_sway_color(value: &str) -> Option<[u8; 4]> {
    let value = value.strip_prefix('#').unwrap_or(value);
    if !matches!(value.len(), 6 | 8) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let parsed = u32::from_str_radix(value, 16).ok()?;
    let rgba = if value.len() == 6 {
        (parsed << 8) | 0xff
    } else {
        parsed
    };
    Some(rgba.to_be_bytes())
}

/// Sway's error text for the two-argument defaults form
/// (`sway/sway/commands/gaps.c:46-47`).
pub(super) const GAPS_EXPECTED_DEFAULTS: &str =
    "'gaps inner|outer|horizontal|vertical|top|right|bottom|left <px>'";
/// Sway's error text for the four-argument runtime form
/// (`sway/sway/commands/gaps.c:134-136`).
pub(super) const GAPS_EXPECTED_RUNTIME: &str =
    "'gaps inner|outer|horizontal|vertical|top|right|bottom|left \
     current|all set|plus|minus|toggle <px>'";

/// Sway sets each side independently, so `horizontal` and `vertical` select
/// pairs rather than distinct kinds (`sway/sway/commands/gaps.c:62-84`).
pub(super) fn parse_gaps_kind(kind: &str) -> Option<(bool, Sides)> {
    Some(match kind.to_ascii_lowercase().as_str() {
        "inner" => (true, Sides::NONE),
        "outer" => (false, Sides::ALL),
        "horizontal" => (false, Sides::HORIZONTAL),
        "vertical" => (false, Sides::VERTICAL),
        "left" => (false, Sides::LEFT),
        "right" => (false, Sides::RIGHT),
        "top" => (false, Sides::TOP),
        "bottom" => (false, Sides::BOTTOM),
        _ => return None,
    })
}

/// Everything C's `strtol(raw, &end, 10)` leaves for its caller to test.
///
/// Sway's settings read the value and `end`; the two that check their input
/// closely also test `errno` for `ERANGE` and compare `end` with the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strtol<'a> {
    /// The converted value, saturated at the `long` range as strtol does.
    pub value: i64,
    /// The input from `end` on: what the conversion did not consume.
    pub rest: &'a str,
    /// `end == raw`: no digits were consumed, and `value` is 0.
    pub no_digits: bool,
    /// `errno == ERANGE`: the number is outside the `long` range and `value`
    /// is the limit it saturated at.
    pub out_of_range: bool,
}

/// C's `strtol(raw, &end, 10)`: optional leading whitespace and sign, then
/// as many decimal digits as follow, saturating at the `long` range as
/// strtol does. With no digits the value is 0 and the rest is the whole
/// input, as strtol leaves `end` at the start.
pub fn strtol_full(raw: &str) -> Strtol<'_> {
    let no_digits = Strtol {
        value: 0,
        rest: raw,
        no_digits: true,
        out_of_range: false,
    };
    // Match C's `isspace`, which includes vertical tab (`\x0b`) alongside
    // Rust's `is_ascii_whitespace()`.
    let trimmed = raw.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (negative, unsigned) = match (trimmed.strip_prefix('-'), trimmed.strip_prefix('+')) {
        (Some(digits), _) => (true, digits),
        (None, Some(digits)) => (false, digits),
        (None, None) => (false, trimmed),
    };
    let digit_len = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    let Some((digits, rest)) = unsigned.split_at_checked(digit_len) else {
        return no_digits;
    };
    if digits.is_empty() {
        return no_digits;
    }
    // Stop one past the magnitude of LONG_MIN, so that a number too large in
    // either direction stays out of the `long` range after the sign.
    let limit = i128::from(i64::MAX) + 2;
    let value = digits.bytes().fold(0i128, |value, digit| {
        (value * 10 + i128::from(digit - b'0')).min(limit)
    });
    let value = if negative { -value } else { value };
    Strtol {
        value: value.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
        rest,
        no_digits: false,
        out_of_range: value < i128::from(i64::MIN) || value > i128::from(i64::MAX),
    }
}

/// The value and unparsed rest of [`strtol_full`], for the callers that read
/// strtol as sway's own helpers do and ignore `errno`.
pub fn strtol(raw: &str) -> (i64, &str) {
    let parsed = strtol_full(raw);
    (parsed.value, parsed.rest)
}

/// C's `(int)strtol(raw, &end, 10)` with `*end == '\0'` required, as sway's
/// integer settings read their arguments. The long to int conversion keeps the
/// low 32 bits, as it does on sway's platforms, so 2147483648 is -2147483648.
/// An empty argument has no digits and leaves `end` at its terminator, so it
/// reads as 0, as in C.
pub(super) fn strtol_int(raw: &str) -> Option<i32> {
    let (value, rest) = strtol(raw);
    rest.is_empty().then_some(value as i32)
}

/// C's `atoi`: strtol's leading integer, and 0 when there are no digits.
/// Out-of-range values saturate at the `int` range, where C's behaviour is
/// undefined.
pub(super) fn atoi(raw: &str) -> i32 {
    strtol(raw)
        .0
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Sway reads the amount with `strtol` into an int and rejects any trailing
/// text other than a case-insensitive "px"
/// (`sway/sway/commands/gaps.c:55-58, 194-198`). With no digits strtol gives
/// 0 and leaves the whole input as the rest, so a bare `px` is 0. The long
/// to int conversion keeps the low 32 bits, as it does on sway's platforms.
pub(super) fn parse_gaps_amount(raw: &str) -> Option<i32> {
    let (amount, rest) = strtol(raw);
    (rest.is_empty() || rest.eq_ignore_ascii_case("px")).then_some(amount as i32)
}

pub(super) fn parse_gaps(args: &[&str]) -> Result<Command, ParseError> {
    // Sway dispatches on argument count, and rejects anything that is neither
    // shape with both expectations named (`sway/sway/commands/gaps.c:205-223`).
    match args {
        [kind, raw_amount] => {
            let Some((inner, sides)) = parse_gaps_kind(kind) else {
                return Err(format!("Expected {GAPS_EXPECTED_DEFAULTS}").into());
            };
            let Some(amount) = parse_gaps_amount(raw_amount) else {
                return Err(format!("Expected {GAPS_EXPECTED_DEFAULTS}").into());
            };
            Ok(Command::GapsDefaults {
                inner,
                sides,
                amount,
            })
        }
        [kind, scope, operation, raw_amount] => {
            let Some((inner, sides)) = parse_gaps_kind(kind) else {
                return Err(format!("Expected {GAPS_EXPECTED_RUNTIME}").into());
            };
            let all = match scope.to_ascii_lowercase().as_str() {
                "all" => true,
                "current" => false,
                _ => return Err(format!("Expected {GAPS_EXPECTED_RUNTIME}").into()),
            };
            let operation = match operation.to_ascii_lowercase().as_str() {
                "set" => GapOperation::Set,
                "plus" => GapOperation::Plus,
                "minus" => GapOperation::Minus,
                "toggle" => GapOperation::Toggle,
                _ => return Err(format!("Expected {GAPS_EXPECTED_RUNTIME}").into()),
            };
            let Some(amount) = parse_gaps_amount(raw_amount) else {
                return Err(format!("Expected {GAPS_EXPECTED_RUNTIME}").into());
            };
            Ok(Command::Gaps {
                inner,
                sides,
                all,
                operation,
                amount,
            })
        }
        args if args.len() < 2 => Err(arity_error(args.len(), "gaps", Expected::AtLeast(2)).into()),
        _ => Err(format!("Expected {GAPS_EXPECTED_RUNTIME} or {GAPS_EXPECTED_DEFAULTS}").into()),
    }
}

pub(super) const FOCUS_FOLLOWS_MOUSE_USAGE: &str = "Expected 'focus_follows_mouse no|yes|always'";
pub(super) const MOUSE_WARPING_USAGE: &str = "Expected 'mouse_warping output|container|none'";
pub(super) const INVALID_SIZE: &str = "Invalid size specified";

/// Build a `SetLayoutOption` command, which every setting here answers with.
fn set(option: LayoutOption) -> Result<Command, ParseError> {
    Ok(Command::SetLayoutOption(option))
}

/// `sway/sway/commands/focus_wrapping.c`: force and workspace are literal,
/// everything else goes through parse_boolean.
pub(super) fn focus_wrapping(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err("Expected 'focus_wrapping yes|no|force|workspace'".into());
    };
    let value = value.to_ascii_lowercase();
    let argument = match value.as_str() {
        "force" => FocusWrappingArg::Set(FocusWrapping::Force),
        "workspace" => FocusWrappingArg::Set(FocusWrapping::Workspace),
        "toggle" => FocusWrappingArg::Toggle,
        other if parse_boolean(other, false) => FocusWrappingArg::Set(FocusWrapping::Yes),
        _ => FocusWrappingArg::Set(FocusWrapping::No),
    };
    set(LayoutOption::FocusWrapping(argument))
}

/// Deprecated in sway, which keeps it as a boolean alias selecting between
/// force and yes (`sway/sway/commands/force_focus_wrapping.c`).
pub(super) fn force_focus_wrapping(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err("Expected 'force_focus_wrapping <yes|no>'".into());
    };
    set(LayoutOption::ForceFocusWrapping(parse_boolean_toggle(
        value,
    )))
}

/// `sway/sway/commands/hide_edge_borders.c:7-45`: an optional `--i3` only as
/// argv[0], then a strcmp-matched value; later arguments are ignored. `--i3`
/// enables hide_lone_tab, which swayward's titlebar model cannot express, so
/// it fails loudly rather than being accepted and dropped
/// (docs/KNOWN_DEVIATIONS.md).
pub(super) fn hide_edge_borders(rest: &[&str]) -> Result<Command, ParseError> {
    const USAGE: &str = "Expected 'hide_edge_borders [--i3] \
                         none|vertical|horizontal|both|smart|smart_no_gaps";
    let (lone_tab, rest) = match rest {
        ["--i3", rest @ ..] => (true, rest),
        rest => (false, rest),
    };
    let option = match rest.first().copied() {
        Some("smart") => LayoutOption::HideEdgeBordersSmart(SmartBorders::On),
        Some("smart_no_gaps") => LayoutOption::HideEdgeBordersSmart(SmartBorders::NoGaps),
        Some(value) => match value.parse() {
            Ok(mode) => LayoutOption::HideEdgeBorders(mode),
            Err(_) => return Err(USAGE.into()),
        },
        None => return Err(USAGE.into()),
    };
    if lone_tab {
        return Err(ParseError::unimplemented(HIDE_EDGE_BORDERS_I3));
    }
    set(option)
}

/// `sway/sway/commands/smart_borders.c:12-18`: `strcmp(argv[0], "no_gaps")`,
/// so only that exact spelling, and every other value goes through
/// parse_boolean with the current value as the toggle, which the parser
/// resolves to off. `NO_GAPS` and the KDL alias `no-gaps` are not sway
/// command words and mean off, as they do in sway; the KDL value keeps its
/// own spellings in [`SmartBorders`]'s `FromStr`, which this does not use.
pub(super) fn smart_borders(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err("Expected 'smart_borders on|no_gaps|off'".into());
    };
    let mode = if *value == "no_gaps" {
        SmartBorders::NoGaps
    } else if parse_boolean(value, true) {
        SmartBorders::On
    } else {
        SmartBorders::Off
    };
    set(LayoutOption::SmartBorders(mode))
}

/// `sway/sway/commands/smart_gaps.c:9-23`: at least one argument, later ones
/// ignored. `inverse_outer` is matched with strcmp, every other value goes
/// through parse_boolean.
pub(super) fn smart_gaps(rest: &[&str]) -> Result<Command, ParseError> {
    let [value, ..] = rest else {
        return Err("Expected 'smart_gaps on|off|toggle|inverse_outer'".into());
    };
    let argument = match *value {
        "inverse_outer" => SmartGapsArg::Set(SmartGaps::InverseOuter),
        other if other.eq_ignore_ascii_case("toggle") => SmartGapsArg::Toggle,
        other if parse_boolean(other, true) => SmartGapsArg::Set(SmartGaps::On),
        _ => SmartGapsArg::Set(SmartGaps::Off),
    };
    set(LayoutOption::SmartGaps(argument))
}

pub(super) fn show_marks(rest: &[&str]) -> Result<Command, ParseError> {
    let Some((value, _)) = rest.split_first() else {
        return Err("Expected 'show_marks yes|no'".into());
    };
    set(LayoutOption::ShowMarks(parse_boolean_toggle(value)))
}

/// `sway/sway/commands/title_align.c:12-28` reads argv[0] only.
pub(super) fn title_align(rest: &[&str]) -> Result<Command, ParseError> {
    match rest.first().map(|value| value.parse()) {
        Some(Ok(alignment)) => set(LayoutOption::TitleAlignment(alignment)),
        _ => Err("Expected 'title_align left|center|right'".into()),
    }
}

pub(super) fn tiling_drag(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err("Expected 'tiling_drag enable|disable|toggle'".into());
    };
    set(LayoutOption::TilingDrag(parse_boolean_toggle(value)))
}

/// `sway/sway/commands/tiling_drag_threshold.c:12-16` reads an int with
/// strtol, so 2147483648 wraps negative and is rejected.
pub(super) fn tiling_drag_threshold(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err("Expected 'tiling_drag_threshold <threshold>'".into());
    };
    strtol_int(value)
        .and_then(|value| u32::try_from(value).ok())
        .map(|value| Command::SetLayoutOption(LayoutOption::TilingDragThreshold(value)))
        .ok_or_else(|| "Invalid threshold specified".into())
}

/// `sway/sway/commands/force_display_urgency_hint.c:12-23`: strtol with
/// nothing after the number but an optional "ms", then an optional argv[1]
/// that must be "ms"; later arguments are ignored. strtol reads a long that
/// sway casts to int, and a negative timeout is stored as 0.
pub(super) fn force_display_urgency_hint(rest: &[&str]) -> Result<Command, ParseError> {
    const USAGE: &str = "Expected 'force_display_urgency_hint <timeout> [ms]'";
    let [value, rest @ ..] = rest else {
        return Err(USAGE.into());
    };
    // Unlike the settings that go through strtol_int, this one checks `errno` and `end` itself:
    // leading whitespace is skipped and the long is cast to int, but an out-of-range number
    // (ERANGE) and an argument with no digits at all, such as a bare "ms", are both rejected.
    let parsed = strtol_full(value.strip_suffix("ms").unwrap_or(value));
    if parsed.no_digits || parsed.out_of_range || !parsed.rest.is_empty() {
        return Err("timeout integer invalid".into());
    }
    let value = parsed.value as i32;
    if rest.first().is_some_and(|unit| *unit != "ms") {
        return Err(USAGE.into());
    }
    set(LayoutOption::ForceDisplayUrgencyHint(value.max(0) as u32))
}

pub(super) fn focus_on_window_activation(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err("Expected 'focus_on_window_activation smart|urgent|focus|none'".into());
    };
    set(LayoutOption::FocusOnWindowActivation(value.parse()?))
}

/// Sway reports a bad value as CMD_FAILURE
/// (`sway/sway/commands/focus_follows_mouse.c:17-18`).
pub(super) fn focus_follows_mouse(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err(ParseError::failure(FOCUS_FOLLOWS_MOUSE_USAGE));
    };
    match value.parse() {
        Ok(mode) => set(LayoutOption::FocusFollowsMouse(mode)),
        Err(message) => Err(ParseError::failure(message)),
    }
}

pub(super) fn workspace_auto_back_and_forth(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err("Expected 'workspace_auto_back_and_forth <yes|no>'".into());
    };
    set(LayoutOption::WorkspaceAutoBackAndForth(
        parse_boolean_toggle(value),
    ))
}

/// `sway/sway/commands/default_border.c`: a style, then an optional width
/// that sway reads with atoi and only for `pixel` and `normal`. `new_window`
/// and `new_float` are the older i3 spellings of the same two settings.
pub(super) fn default_border(name: &str, rest: &[&str]) -> Result<Command, ParseError> {
    let floating = matches!(name, "default_floating_border" | "new_float");
    let canonical = if floating {
        "default_floating_border"
    } else {
        "default_border"
    };
    let usage = || {
        format!("Expected '{canonical} <none|normal|pixel>' or '{canonical} <normal|pixel> <px>'")
    };
    // Sway accepts at least one argument and reads the width only when there
    // are exactly two (`EXPECTED_AT_LEAST, 1`, `argc == 2`). The style is
    // matched with strcmp, so case matters.
    let (style, width) = match rest {
        [style, width] => (*style, Some(*width)),
        [style, ..] => (*style, None),
        [] => return Err(usage().into()),
    };
    let Ok(style) = style.parse() else {
        return Err(usage().into());
    };
    // Sway reads the width with atoi, so trailing text is ignored and a width
    // without leading digits is 0. A negative width is stored as is and
    // aborts sway when the next window maps (wlr_scene_rect_set_size asserts
    // width >= 0), so there is no sway behaviour to copy: swayward clamps it
    // to 0.
    let width = width.map(|width| atoi(width).clamp(0, i32::from(u16::MAX)) as u16);
    set(LayoutOption::DefaultBorder {
        floating,
        border: Border { style, width },
    })
}

pub(super) fn popup_during_fullscreen(rest: &[&str]) -> Result<Command, ParseError> {
    match rest {
        [value] => set(LayoutOption::PopupDuringFullscreen(value.parse()?)),
        _ => Err("Expected 'popup_during_fullscreen smart|ignore|leave_fullscreen'".into()),
    }
}

/// `sway/sway/commands/floating_modifier.c:6-32`: at least one argument, then
/// an optional normal|inverse. `none` returns before the second argument is
/// read, so a trailing word is ignored for it. Extra arguments past the
/// second are ignored too because the check is EXPECTED_AT_LEAST.
pub(super) fn floating_modifier(rest: &[&str]) -> Result<Command, ParseError> {
    const USAGE: &str = "Usage: floating_modifier <mod> [inverse|normal]";
    let Some((modifier, mode)) = rest.split_first() else {
        return Err(arity_error(0, "floating_modifier", Expected::AtLeast(1)).into());
    };
    if modifier.eq_ignore_ascii_case("none") {
        return set(LayoutOption::FloatingModifier {
            modifier: None,
            inverse: false,
        });
    }
    // Sway validates the modifier before the mode, so an invalid modifier
    // wins over an invalid trailing word. Only sway's own spellings are
    // modifier names here: `logo`, `win` and `iso_level3_shift` are
    // swayward's KDL aliases, which `get_modifier_mask_by_name` does not have
    // (`sway/sway/input/keyboard.c:24-39`).
    let modifier = match Modifier::from_sway_name(modifier) {
        // Sway maps these to Caps Lock and Num Lock, which swayward's ModKey
        // cannot name. Refused rather than silently dropped to a different
        // modifier.
        Some(Modifier::Lock | Modifier::Num) => {
            return Err(format!(
                "swayward cannot use {modifier} as a floating modifier because it has no \
                 lock-modifier mod key"
            )
            .into())
        }
        Some(modifier) => modifier,
        None => return Err("Invalid modifier".into()),
    };
    let inverse = match mode.first() {
        None => false,
        Some(mode) if mode.eq_ignore_ascii_case("normal") => false,
        Some(mode) if mode.eq_ignore_ascii_case("inverse") => true,
        Some(_) => return Err(USAGE.into()),
    };
    set(LayoutOption::FloatingModifier {
        modifier: Some(modifier),
        inverse,
    })
}

/// Sway reports a bad value as CMD_FAILURE
/// (`sway/sway/commands/mouse_warping.c:16-17`).
pub(super) fn mouse_warping(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err(ParseError::failure(MOUSE_WARPING_USAGE));
    };
    match value.parse() {
        Ok(mode) => set(LayoutOption::MouseWarping(mode)),
        Err(message) => Err(ParseError::failure(message)),
    }
}

/// `sway/sway/commands/font.c` joins the remaining words and strips a leading
/// `pango:`, then reparses the description.
pub(super) fn titlebar_font(rest: &[&str]) -> Result<Command, ParseError> {
    if rest.is_empty() {
        return Err("Expected 'font <font>'".into());
    }
    let font = join_words(rest);
    let (font, pango_markup) = font
        .strip_prefix("pango:")
        .map_or((font.as_str(), false), |font| (font, true));
    set(LayoutOption::TitlebarFont {
        font: font.to_owned(),
        pango_markup,
    })
}

/// Sway reports a bad size as CMD_FAILURE
/// (`sway/sway/commands/titlebar_border_thickness.c:17`).
pub(super) fn titlebar_border_thickness(rest: &[&str]) -> Result<Command, ParseError> {
    let [value] = rest else {
        return Err(arity_error(
            rest.len(),
            "titlebar_border_thickness",
            Expected::EqualTo(1),
        )
        .into());
    };
    let value = value
        .parse()
        .map_err(|_| ParseError::failure(INVALID_SIZE))?;
    set(LayoutOption::TitlebarBorderThickness(value))
}

/// One value sets both axes; two set horizontal then vertical, and later
/// arguments are ignored. Each is an int read with strtol; negatives are
/// rejected, matching sway's `Invalid size specified`
/// (`sway/sway/commands/titlebar_padding.c:8-38`).
pub(super) fn titlebar_padding(rest: &[&str]) -> Result<Command, ParseError> {
    let size = |value: &str| strtol_int(value).ok_or_else(|| ParseError::failure(INVALID_SIZE));
    let (horizontal, vertical) = match rest {
        [value] => {
            let value = size(value)?;
            (value, value)
        }
        [horizontal, vertical, ..] => (size(horizontal)?, size(vertical)?),
        [] => return Err("Expected 'titlebar_padding <horizontal> [<vertical>]'".into()),
    };
    if horizontal < 0 || vertical < 0 {
        return Err(ParseError::failure(INVALID_SIZE));
    }
    set(LayoutOption::TitlebarPadding {
        horizontal,
        vertical,
    })
}

/// `sway/sway/commands/floating_minmax_size.c` wants exactly three words,
/// with a literal `x` between two integers, and rejects a trailing suffix
/// because it uses strtol and checks the remainder. The long is cast to int,
/// so 2147483648 is stored as INT_MIN.
pub(super) fn floating_size(name: &str, rest: &[&str]) -> Result<Command, ParseError> {
    let usage = || format!("Expected '{name} <width> x <height>'");
    let [width, "x", height] = rest else {
        return Err(usage().into());
    };
    let (Some(width), Some(height)) = (strtol_int(width), strtol_int(height)) else {
        return Err(usage().into());
    };
    set(if name == "floating_minimum_size" {
        LayoutOption::FloatingMinimumSize(width, height)
    } else {
        LayoutOption::FloatingMaximumSize(width, height)
    })
}
