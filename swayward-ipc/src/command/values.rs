//! The sway setting values both the IPC commands and the KDL config speak.
//!
//! Each type here is the single definition of one sway enum. The command
//! parser builds them from a sway command line and [`swayward_config`]
//! re-exports them as the resolved config's field types, so a setting has one
//! spelling table and one `FromStr` rather than one per crate.
//!
//! Sway is not consistent about case: a handler written with `strcmp` is
//! case-sensitive and one written with `strcasecmp` is not. Each `FromStr`
//! below matches the handler it stands in for and names it; the KDL spelling
//! follows the same rule so a value cannot mean one thing in a config file
//! and another in a command.

use std::fmt;
use std::str::FromStr;

/// Builds a `FromStr` from a table of accepted spellings.
///
/// `case_sensitive` stands in for sway's `strcmp` and `case_insensitive` for
/// its `strcasecmp`.
macro_rules! from_str {
    ($type:ty, $compare:ident, $error:expr, $($text:literal => $value:expr),+ $(,)?) => {
        impl FromStr for $type {
            type Err = String;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                $(if from_str!(@$compare value, $text) {
                    return Ok($value);
                })+
                Err($error(value))
            }
        }
    };
    (@case_sensitive $value:ident, $text:literal) => { $value == $text };
    (@case_insensitive $value:ident, $text:literal) => { $value.eq_ignore_ascii_case($text) };
}

fn unknown(kind: &str) -> impl Fn(&str) -> String + '_ {
    move |value| format!("unknown {kind} `{value}`")
}

/// A border style the `border` command accepts
/// (`sway/sway/commands/border.c:70-88`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    #[default]
    Normal,
    None,
    Pixel,
    Csd,
    Toggle,
}

from_str!(
    BorderStyle,
    case_insensitive,
    unknown("border style"),
    "normal" => Self::Normal,
    "none" => Self::None,
    "pixel" => Self::Pixel,
    "csd" => Self::Csd,
    "toggle" => Self::Toggle,
);

/// The subset of border styles a default may take.
///
/// `csd` and `toggle` are valid for the `border` command but not for
/// `default_border`, whose handler compares with `strcmp`
/// (`sway/sway/commands/default_border.c:12-21`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum DefaultBorderStyle {
    None,
    #[default]
    Normal,
    Pixel,
}

from_str!(
    DefaultBorderStyle,
    case_sensitive,
    unknown("border style"),
    "none" => Self::None,
    "normal" => Self::Normal,
    "pixel" => Self::Pixel,
);

/// A concrete border style applied when a matching window opens.
///
/// Unlike the `border` command, a window rule cannot use `toggle`: rules
/// describe initial state rather than an operation. `csd` remains valid
/// because sway accepts it in `for_window` commands
/// (`sway/sway/commands/border.c`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum WindowBorderStyle {
    None,
    #[default]
    Normal,
    Pixel,
    Csd,
}

from_str!(
    WindowBorderStyle,
    case_sensitive,
    unknown("border style"),
    "none" => Self::None,
    "normal" => Self::Normal,
    "pixel" => Self::Pixel,
    "csd" => Self::Csd,
);

impl From<DefaultBorderStyle> for BorderStyle {
    fn from(style: DefaultBorderStyle) -> Self {
        match style {
            DefaultBorderStyle::None => Self::None,
            DefaultBorderStyle::Normal => Self::Normal,
            DefaultBorderStyle::Pixel => Self::Pixel,
        }
    }
}

impl From<WindowBorderStyle> for BorderStyle {
    fn from(style: WindowBorderStyle) -> Self {
        match style {
            WindowBorderStyle::None => Self::None,
            WindowBorderStyle::Normal => Self::Normal,
            WindowBorderStyle::Pixel => Self::Pixel,
            WindowBorderStyle::Csd => Self::Csd,
        }
    }
}

/// A border style with the optional explicit width that goes with it.
///
/// The style varies with where the border is named: the `border` command
/// takes every [`BorderStyle`], `default_border` takes a
/// [`DefaultBorderStyle`], and a window rule takes a [`WindowBorderStyle`].
/// The width is read the same way in each, so it is spelt once here.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Border<S = BorderStyle> {
    pub style: S,
    pub width: Option<u16>,
}

/// Sway's `focus_wrapping` setting, without the `toggle` the command adds
/// (`sway/sway/commands/focus_wrapping.c:12-21`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum FocusWrapping {
    #[default]
    Yes,
    No,
    Force,
    Workspace,
}

from_str!(
    FocusWrapping,
    case_insensitive,
    unknown("focus wrapping mode"),
    "yes" => Self::Yes,
    "no" => Self::No,
    "force" => Self::Force,
    "workspace" => Self::Workspace,
);

/// A `focus_wrapping` argument. `Toggle` depends on the current value, so it
/// is resolved when the setting is applied
/// (`sway/sway/commands/focus_wrapping.c:12-21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusWrappingArg {
    Set(FocusWrapping),
    Toggle,
}

impl FocusWrappingArg {
    /// The value this argument selects with `current` configured.
    pub fn resolve(self, current: FocusWrapping) -> FocusWrapping {
        match self {
            Self::Set(value) => value,
            // Sway's toggle is between yes and no only.
            Self::Toggle if current == FocusWrapping::Yes => FocusWrapping::No,
            Self::Toggle => FocusWrapping::Yes,
        }
    }
}

/// Sway's `smart_gaps` setting, without the `toggle` the command adds
/// (`sway/sway/commands/smart_gaps.c:18-23`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SmartGaps {
    #[default]
    Off,
    On,
    InverseOuter,
}

from_str!(
    SmartGaps,
    case_insensitive,
    unknown("smart gaps mode"),
    "off" => Self::Off,
    "on" => Self::On,
    "inverse-outer" => Self::InverseOuter,
);

/// A `smart_gaps` argument. `Toggle` depends on the current value, so it is
/// resolved when the setting is applied
/// (`sway/sway/commands/smart_gaps.c:18-23`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartGapsArg {
    Set(SmartGaps),
    Toggle,
}

impl SmartGapsArg {
    /// The value this argument selects with `current` configured.
    pub fn resolve(self, current: SmartGaps) -> SmartGaps {
        match self {
            Self::Set(value) => value,
            Self::Toggle if current == SmartGaps::Off => SmartGaps::On,
            Self::Toggle => SmartGaps::Off,
        }
    }
}

/// Sway's `smart_borders` setting. Sway writes `no_gaps`; the KDL spelling is
/// `no-gaps` and both are accepted here, as both reach this type.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SmartBorders {
    #[default]
    Off,
    On,
    NoGaps,
}

from_str!(
    SmartBorders,
    case_sensitive,
    unknown("smart border mode"),
    "off" => Self::Off,
    "on" => Self::On,
    "no-gaps" => Self::NoGaps,
    "no_gaps" => Self::NoGaps,
);

/// Sway's `hide_edge_borders` setting, matched with `strcmp`
/// (`sway/sway/commands/hide_edge_borders.c:20-39`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum HideEdgeBorders {
    #[default]
    None,
    Vertical,
    Horizontal,
    Both,
}

from_str!(
    HideEdgeBorders,
    case_sensitive,
    unknown("edge border mode"),
    "none" => Self::None,
    "vertical" => Self::Vertical,
    "horizontal" => Self::Horizontal,
    "both" => Self::Both,
);

/// Sway's `title_align` setting, matched with `strcmp`
/// (`sway/sway/commands/title_align.c:12-28`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TitleAlignment {
    #[default]
    Left,
    Center,
    Right,
}

from_str!(
    TitleAlignment,
    case_sensitive,
    unknown("title alignment"),
    "left" => Self::Left,
    "center" => Self::Center,
    "right" => Self::Right,
);

/// Sway's `focus_on_window_activation` policy
/// (`sway/sway/commands/focus_on_window_activation.c:12-25`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum FocusOnWindowActivation {
    Smart,
    #[default]
    Urgent,
    Focus,
    None,
}

from_str!(
    FocusOnWindowActivation,
    case_sensitive,
    |_: &str| "Expected 'focus_on_window_activation smart|urgent|focus|none'".to_owned(),
    "smart" => Self::Smart,
    "urgent" => Self::Urgent,
    "focus" => Self::Focus,
    "none" => Self::None,
);

/// Sway's three `popup_during_fullscreen` modes
/// (`sway/sway/commands/popup_during_fullscreen.c`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PopupDuringFullscreen {
    #[default]
    Smart,
    Ignore,
    LeaveFullscreen,
}

from_str!(
    PopupDuringFullscreen,
    case_insensitive,
    |_: &str| "Expected 'popup_during_fullscreen smart|ignore|leave_fullscreen'".to_owned(),
    "smart" => Self::Smart,
    "ignore" => Self::Ignore,
    "leave_fullscreen" => Self::LeaveFullscreen,
);

/// Sway's three `focus_follows_mouse` states
/// (`sway/include/sway/config.h:458-462`).
///
/// `sway/sway/commands/focus_follows_mouse.c:9-18` compares with `strcmp`, so
/// the three names are case-sensitive, and it rejects anything else rather
/// than coercing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum FocusFollowsMouse {
    #[default]
    No,
    Yes,
    Always,
}

from_str!(
    FocusFollowsMouse,
    case_sensitive,
    |_: &str| "Expected 'focus_follows_mouse no|yes|always'".to_owned(),
    "no" => Self::No,
    "yes" => Self::Yes,
    "always" => Self::Always,
);

/// Sway's three `mouse_warping` states
/// (`sway/include/sway/config.h:471-475`).
///
/// `sway/sway/commands/mouse_warping.c:9-16` uses `strcasecmp`, so these are
/// case-insensitive, unlike `focus_follows_mouse`. swayward defaults to `No`
/// rather than sway's `Output`; see `docs/KNOWN_DEVIATIONS.md`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MouseWarping {
    #[default]
    No,
    /// Warp only when the newly focused target is on an output that does not
    /// contain the pointer.
    Output,
    /// Warp to the focused container on every qualifying focus change.
    Container,
}

from_str!(
    MouseWarping,
    case_insensitive,
    |_: &str| "Expected 'mouse_warping output|container|none'".to_owned(),
    "none" => Self::No,
    "output" => Self::Output,
    "container" => Self::Container,
);

/// A modifier key by name.
///
/// This is sway's whole accepted set, matched case-insensitively
/// (`sway/sway/input/keyboard.c:24-39`), plus the aliases swayward's KDL has
/// always taken. It is the single name table: the `floating_modifier`
/// command, a KDL `mod-key` and a bind's modifier list all read it, and
/// [`Modifier::from_sway_name`] is the half of it sway's own commands have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Modifier {
    Shift,
    /// Caps Lock, sway's `Mod2` in i3 numbering.
    Lock,
    Ctrl,
    Alt,
    /// Num Lock.
    Num,
    Super,
    IsoLevel3Shift,
    IsoLevel5Shift,
}

/// Every modifier spelling swayward reads, and whether sway's
/// `get_modifier_mask_by_name` has it. Sway's eleven names are its
/// `modifiers` table with the XKB constants resolved: Shift, Lock, Control,
/// Ctrl, Mod1, Alt, Mod2, Mod3, Mod4, Super and Mod5
/// (`sway/sway/input/keyboard.c:24-39`, `xkbcommon/xkbcommon-names.h`). The
/// rest are swayward's own KDL spellings, which a sway command must not take:
/// sway answers `floating_modifier logo` with "Invalid modifier".
const MODIFIERS: &[(&str, Modifier, Sway)] = &[
    ("shift", Modifier::Shift, Sway::Yes),
    ("lock", Modifier::Lock, Sway::Yes),
    ("control", Modifier::Ctrl, Sway::Yes),
    ("ctrl", Modifier::Ctrl, Sway::Yes),
    ("alt", Modifier::Alt, Sway::Yes),
    ("mod1", Modifier::Alt, Sway::Yes),
    ("mod2", Modifier::Num, Sway::Yes),
    ("num", Modifier::Num, Sway::No),
    ("super", Modifier::Super, Sway::Yes),
    ("logo", Modifier::Super, Sway::No),
    ("win", Modifier::Super, Sway::No),
    ("mod4", Modifier::Super, Sway::Yes),
    ("iso_level3_shift", Modifier::IsoLevel3Shift, Sway::No),
    ("mod5", Modifier::IsoLevel3Shift, Sway::Yes),
    ("iso_level5_shift", Modifier::IsoLevel5Shift, Sway::No),
    ("mod3", Modifier::IsoLevel5Shift, Sway::Yes),
];

/// Whether a modifier spelling is one of sway's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sway {
    Yes,
    No,
}

impl FromStr for Modifier {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        MODIFIERS
            .iter()
            .find(|(name, _, _)| name.eq_ignore_ascii_case(value))
            .map(|(_, modifier, _)| *modifier)
            .ok_or_else(|| format!("invalid modifier: {value}"))
    }
}

impl Modifier {
    /// The modifier a sway command's argument names.
    ///
    /// Sway looks every modifier up in one table, matched with `strcasecmp`
    /// (`sway/sway/input/keyboard.c:41-50`), so a command takes sway's
    /// spellings only: swayward's extra KDL aliases are not modifier names on
    /// the wire.
    pub fn from_sway_name(value: &str) -> Option<Self> {
        MODIFIERS
            .iter()
            .find(|(name, _, sway)| *sway == Sway::Yes && name.eq_ignore_ascii_case(value))
            .map(|(_, modifier, _)| *modifier)
    }

    /// The name swayward spells this modifier with, which is the name its
    /// `FromStr` round-trips.
    pub fn name(self) -> &'static str {
        match self {
            Self::Shift => "shift",
            Self::Lock => "lock",
            Self::Ctrl => "ctrl",
            Self::Alt => "alt",
            Self::Num => "num",
            Self::Super => "super",
            Self::IsoLevel3Shift => "iso_level3_shift",
            Self::IsoLevel5Shift => "iso_level5_shift",
        }
    }
}

impl fmt::Display for Modifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strcmp_handlers_stay_case_sensitive_and_strcasecmp_ones_do_not() {
        assert_eq!("PIXEL".parse::<BorderStyle>(), Ok(BorderStyle::Pixel));
        assert!("PIXEL".parse::<DefaultBorderStyle>().is_err());
        assert!("Csd".parse::<WindowBorderStyle>().is_err());
        assert!("Both".parse::<HideEdgeBorders>().is_err());
        assert!("On".parse::<SmartBorders>().is_err());
        assert!("Yes".parse::<FocusFollowsMouse>().is_err());
        assert!("Smart".parse::<FocusOnWindowActivation>().is_err());
        assert!("Center".parse::<TitleAlignment>().is_err());
        assert_eq!("wOrKsPaCe".parse(), Ok(FocusWrapping::Workspace));
        assert_eq!("Inverse-Outer".parse(), Ok(SmartGaps::InverseOuter));
        assert_eq!("center".parse(), Ok(TitleAlignment::Center));
        assert_eq!("Container".parse(), Ok(MouseWarping::Container));
        assert_eq!("SMART".parse(), Ok(PopupDuringFullscreen::Smart));
    }

    #[test]
    fn sways_smart_border_spelling_and_the_kdl_one_are_both_accepted() {
        assert_eq!("no_gaps".parse(), Ok(SmartBorders::NoGaps));
        assert_eq!("no-gaps".parse(), Ok(SmartBorders::NoGaps));
    }

    #[test]
    fn modifier_names_round_trip() {
        for modifier in [
            Modifier::Shift,
            Modifier::Lock,
            Modifier::Ctrl,
            Modifier::Alt,
            Modifier::Num,
            Modifier::Super,
            Modifier::IsoLevel3Shift,
            Modifier::IsoLevel5Shift,
        ] {
            assert_eq!(modifier.name().parse(), Ok(modifier));
        }
        assert_eq!("Mod4".parse(), Ok(Modifier::Super));
        assert_eq!("MOD3".parse(), Ok(Modifier::IsoLevel5Shift));
        assert_eq!("mod5".parse(), Ok(Modifier::IsoLevel3Shift));
        assert_eq!(
            "mod6".parse::<Modifier>(),
            Err("invalid modifier: mod6".into())
        );
    }

    #[test]
    fn toggles_resolve_against_the_current_value() {
        assert_eq!(
            FocusWrappingArg::Toggle.resolve(FocusWrapping::Yes),
            FocusWrapping::No
        );
        assert_eq!(
            FocusWrappingArg::Toggle.resolve(FocusWrapping::Force),
            FocusWrapping::Yes
        );
        assert_eq!(SmartGapsArg::Toggle.resolve(SmartGaps::Off), SmartGaps::On);
        assert_eq!(
            SmartGapsArg::Set(SmartGaps::InverseOuter).resolve(SmartGaps::On),
            SmartGaps::InverseOuter
        );
    }
}
