use super::*;

pub(super) fn synthetic_bind(trigger: Trigger, action: Action, cooldown: Option<Duration>) -> Bind {
    Bind {
        key: Key {
            trigger,
            modifiers: Modifiers::empty(),
        },
        action,
        mouse_regions: MouseRegions::empty(),
        input_device: "*".into(),
        group: None,
        release: false,
        repeat: true,
        cooldown,
        allow_when_locked: false,
        allow_inhibiting: false,
        hotkey_overlay_title: None,
    }
}

impl State {
    pub(super) fn resolve_axis_binds(
        &mut self,
        triggers: (Trigger, Trigger),
        mods: ModifiersState,
        modifiers: Modifiers,
        mod_key: ModKey,
        input_device: &str,
        eligibility: &PointerBindEligibility,
    ) -> (Option<Bind>, Option<Bind>) {
        let (negative, positive) = triggers;
        let config = self.swayward.config.borrow();
        let bindings = make_binds_iter(
            &config,
            &self.swayward.binding_mode,
            &mut self.swayward.window_mru_ui,
            &self.swayward.xx_hotkey_state,
            #[cfg(feature = "dbus")]
            &self.swayward.global_shortcuts_portal_binds,
            modifiers,
        )
        .filter(|bind| eligibility.matches_region(bind));
        let negative = find_configured_bind_for_device(
            bindings.clone(),
            mod_key,
            negative,
            mods,
            input_device,
        )
        .filter(|bind| eligibility.allows_in_screenshot(bind));
        let positive =
            find_configured_bind_for_device(bindings, mod_key, positive, mods, input_device)
                .filter(|bind| eligibility.allows_in_screenshot(bind));
        (negative, positive)
    }

    /// Runs the bind for the direction of `amount` once per tick.
    ///
    /// Returns whether there is such a bind, even if there was no full tick yet.
    pub(super) fn fire_axis_ticks(
        &mut self,
        amount: f64,
        ticks: i8,
        negative: Option<Bind>,
        positive: Option<Bind>,
    ) -> bool {
        // The accumulated ticks always have the same sign as the amount that completed them.
        let Some(bind) = (if amount > 0. { positive } else { negative }) else {
            return false;
        };
        for _ in 0..ticks.unsigned_abs() {
            self.handle_bind(bind.clone());
        }
        true
    }
}
