use super::*;
use crate::swayward::PointContents;

mod axis;
mod button;
mod buttons;
mod gesture;
mod motion;
mod scroll_binds;

use buttons::{classify_press, floating_drag_policy, PressContext, PressIntent, PressTarget};
use scroll_binds::synthetic_bind;

struct PointerBindEligibility {
    region: MouseRegions,
    on_workspace: bool,
    check_region: bool,
    screenshot_open: bool,
}

impl PointerBindEligibility {
    fn unrestricted_region(screenshot_open: bool) -> Self {
        Self {
            region: MouseRegions::empty(),
            on_workspace: false,
            check_region: false,
            screenshot_open,
        }
    }

    fn matches_region(&self, bind: &Bind) -> bool {
        !self.check_region
            || mouse_regions_match(bind.mouse_regions, self.region, self.on_workspace)
    }

    fn allows_in_screenshot(&self, bind: &Bind) -> bool {
        !self.screenshot_open || allowed_during_screenshot(&bind.action)
    }
}

impl State {
    fn pointer_bind_eligibility(&self, contents: &PointContents) -> PointerBindEligibility {
        let (region, on_workspace) = match contents.window.as_ref().map(|(_, hit)| hit) {
            Some(HitType::Input { .. }) => (MouseRegions::CONTENTS, false),
            Some(HitType::Activate {
                is_tab_indicator: true,
            }) => (MouseRegions::TITLEBAR, false),
            Some(HitType::Activate {
                is_tab_indicator: false,
            }) => (MouseRegions::BORDER, false),
            None if contents.layer.is_none() => (MouseRegions::all(), true),
            None => (MouseRegions::empty(), false),
        };
        PointerBindEligibility {
            region,
            on_workspace,
            check_region: true,
            screenshot_open: self.swayward.screenshot_ui.is_open(),
        }
    }
}
