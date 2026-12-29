use std::str::FromStr;

use miette::miette;
use swayward_ipc::command::Modifier;
// Sway's `mouse_warping` is set by command as well as by config, so its three
// states are defined once in `swayward-ipc`.
pub use swayward_ipc::command::MouseWarping;

use crate::binds::Modifiers;
use crate::utils::Percent;

/// The KDL spelling of `focus-follows-mouse`.
///
/// Presence means enabled, which is sway's `yes`.
#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq)]
pub struct FocusFollowsMousePart {
    #[knuffel(property)]
    pub outputs_only: Option<bool>,
    #[knuffel(property, str)]
    pub max_scroll_amount: Option<Percent>,
}

/// Sway's `focus_follows_mouse` policy when it is enabled.
///
/// Sway stores three states, `FOLLOWS_NO`, `FOLLOWS_YES` and
/// `FOLLOWS_ALWAYS` (`sway/include/sway/config.h:458-462`). `FOLLOWS_NO` is
/// this type's absence, so the enum has two variants and cannot disagree with
/// the `Option` wrapping it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusFollowsMouse {
    pub mode: FocusFollowsMouseMode,
    /// Only switch outputs; leave the focused window and layer surface alone.
    pub outputs_only: bool,
    pub max_scroll_amount: Option<Percent>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum FocusFollowsMouseMode {
    /// Focus the hovered window only when the hovered window changed.
    #[default]
    Yes,
    /// Also focus it when focus moved away for another reason while the
    /// pointer stayed put (`sway/sway/input/seatop_default.c:590-598`).
    Always,
}

/// Sway's `floating_modifier` state.
#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloatingModifier {
    /// `ModKey::None` is sway's `floating_modifier none`: the drag is off.
    #[knuffel(argument, str)]
    pub modifier: ModKey,
    /// Swaps the move and resize buttons
    /// (`sway/sway/input/seatop_default.c:360-363`).
    #[knuffel(property, default)]
    pub inverse: bool,
}

#[derive(knuffel::Decode, Debug, PartialEq, Eq, Clone, Copy)]
pub struct WarpMouseToFocus {
    #[knuffel(property, str)]
    pub mode: Option<WarpMouseToFocusMode>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum WarpMouseToFocusMode {
    CenterXy,
    CenterXyAlways,
}

impl FromStr for WarpMouseToFocusMode {
    type Err = miette::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "center-xy" => Ok(Self::CenterXy),
            "center-xy-always" => Ok(Self::CenterXyAlways),
            _ => Err(miette!(
                r#"invalid mode for warp-mouse-to-focus, can be "center-xy" or "center-xy-always" (or leave unset for separate centering)"#
            )),
        }
    }
}

/// A modifier swayward can use as a mod key.
///
/// This is [`Modifier`] without the two lock modifiers, which smithay's
/// keyboard state exposes as latched state rather than as a mod key.
#[derive(Debug, PartialEq, Eq, Clone, Copy, Hash)]
pub enum ModKey {
    None,
    Ctrl,
    Shift,
    Alt,
    Super,
    IsoLevel3Shift,
    IsoLevel5Shift,
}

impl TryFrom<Modifier> for ModKey {
    type Error = Modifier;

    fn try_from(modifier: Modifier) -> Result<Self, Self::Error> {
        match modifier {
            Modifier::Ctrl => Ok(Self::Ctrl),
            Modifier::Shift => Ok(Self::Shift),
            Modifier::Alt => Ok(Self::Alt),
            Modifier::Super => Ok(Self::Super),
            Modifier::IsoLevel3Shift => Ok(Self::IsoLevel3Shift),
            Modifier::IsoLevel5Shift => Ok(Self::IsoLevel5Shift),
            lock @ (Modifier::Lock | Modifier::Num) => Err(lock),
        }
    }
}

impl ModKey {
    pub fn is_pressed(self, modifiers: Modifiers) -> bool {
        self != Self::None && modifiers.contains(self.to_modifiers())
    }

    pub fn to_modifiers(&self) -> Modifiers {
        match self {
            ModKey::None => Modifiers::empty(),
            ModKey::Ctrl => Modifiers::CTRL,
            ModKey::Shift => Modifiers::SHIFT,
            ModKey::Alt => Modifiers::ALT,
            ModKey::Super => Modifiers::SUPER,
            ModKey::IsoLevel3Shift => Modifiers::ISO_LEVEL3_SHIFT,
            ModKey::IsoLevel5Shift => Modifiers::ISO_LEVEL5_SHIFT,
        }
    }

    pub fn from_keysym(keysym: smithay::input::keyboard::Keysym) -> Option<Self> {
        match keysym.raw() {
            smithay::input::keyboard::keysyms::KEY_Control_L
            | smithay::input::keyboard::keysyms::KEY_Control_R => Some(Self::Ctrl),
            smithay::input::keyboard::keysyms::KEY_Shift_L
            | smithay::input::keyboard::keysyms::KEY_Shift_R => Some(Self::Shift),
            smithay::input::keyboard::keysyms::KEY_Alt_L
            | smithay::input::keyboard::keysyms::KEY_Alt_R => Some(Self::Alt),
            smithay::input::keyboard::keysyms::KEY_Super_L
            | smithay::input::keyboard::keysyms::KEY_Super_R => Some(Self::Super),
            smithay::input::keyboard::keysyms::KEY_ISO_Level3_Shift => Some(Self::IsoLevel3Shift),
            smithay::input::keyboard::keysyms::KEY_ISO_Level5_Shift => Some(Self::IsoLevel5Shift),
            _ => None,
        }
    }

    pub fn matches_keysym(self, keysym: smithay::input::keyboard::Keysym) -> bool {
        Self::from_keysym(keysym) == Some(self)
    }
}

impl FromStr for ModKey {
    type Err = miette::Error;

    /// `none` is sway's `floating_modifier none`; every other name comes from
    /// the one modifier table, so a bind, a `mod-key` and the
    /// `floating_modifier` command accept the same spellings.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("none") {
            return Ok(Self::None);
        }
        s.parse::<Modifier>()
            .ok()
            .and_then(|modifier| Self::try_from(modifier).ok())
            .ok_or_else(|| miette!("invalid Mod key: {s}"))
    }
}
