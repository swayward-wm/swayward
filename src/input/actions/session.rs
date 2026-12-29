use smithay::backend::input::InputTime;

use super::*;
use crate::utils::get_monotonic_time;

impl State {
    pub(super) fn do_session_action(&mut self, action: Action) {
        match action {
            Action::SwayCommand(command) => {
                let _ = crate::command::execute(self, &command);
            }
            Action::Quit(skip_confirmation) => {
                if !skip_confirmation && self.swayward.exit_confirm_dialog.show() {
                    self.swayward.queue_redraw_all();
                    return;
                }

                info!("quitting as requested");
                self.request_stop("exit")
            }
            Action::ChangeVt(vt) => {
                // Changing VT may not deliver the key releases, so release held inputs while the
                // session is still usable.
                self.release_held_inputs(InputTime::from_millis(
                    get_monotonic_time().as_millis() as u32
                ));
                self.backend.change_vt(i32::from(vt));
            }
            Action::Suspend => {
                self.backend.suspend();
                // Suspend may not deliver the key releases, so release held inputs.
                self.release_held_inputs(InputTime::from_millis(
                    get_monotonic_time().as_millis() as u32
                ));
            }
            Action::GlobalShortcutActivateAction(action) => {
                #[cfg(not(feature = "dbus"))]
                let _ = action;
                #[cfg(feature = "dbus")]
                {
                    let Some(shell) = self.swayward.gnome_shell.as_ref() else {
                        error!(
                            "attempted to activate global shortcut {action} \
                             but gnome_shell is missing"
                        );
                        return;
                    };
                    let time = InputTime::from_millis(get_monotonic_time().as_millis() as u32);
                    shell.activate_action(action, time, &mut self.swayward.activation_state);
                }
            }
            Action::GlobalShortcutDeactivateAction(action) => {
                #[cfg(not(feature = "dbus"))]
                let _ = action;
                #[cfg(feature = "dbus")]
                {
                    let Some(shell) = self.swayward.gnome_shell.as_ref() else {
                        error!(
                            "attempted to deactivate global shortcut {action} \
                             but gnome_shell is missing"
                        );
                        return;
                    };
                    let time = InputTime::from_millis(get_monotonic_time().as_millis() as u32);
                    shell.deactivate_action(action, time, &mut self.swayward.activation_state);
                }
            }
            Action::XxHotkeyPress(id) => {
                let serial = SERIAL_COUNTER.next_serial();
                let time = get_monotonic_time().as_millis() as u32;
                self.swayward.xx_hotkey_state.press(id, serial, time);
            }
            Action::XxHotkeyRelease(id) => {
                let serial = SERIAL_COUNTER.next_serial();
                let time = get_monotonic_time().as_millis() as u32;
                self.swayward.xx_hotkey_state.release(id, serial, time);
            }
            Action::PowerOffMonitors => {
                self.swayward.deactivate_monitors(&mut self.backend);
            }
            Action::PowerOnMonitors => {
                self.swayward.activate_monitors(&mut self.backend);
            }
            Action::ToggleDebugTint => {
                self.backend.toggle_debug_tint();
                self.swayward.queue_redraw_all();
            }
            Action::DebugToggleOpaqueRegions => {
                self.swayward.debug_draw_opaque_regions = !self.swayward.debug_draw_opaque_regions;
                self.swayward.queue_redraw_all();
            }
            Action::DebugToggleDamage => {
                self.swayward.debug_toggle_damage();
            }
            Action::ToggleTouchpad => {
                let disabled = !self.swayward.touchpad_disabled_by_toggle;
                self.swayward.touchpad_disabled_by_toggle = disabled;
                let config = self.swayward.config.borrow();
                for mut device in self.swayward.devices.iter().cloned() {
                    if device.config_tap_finger_count() > 0 {
                        apply_libinput_settings(&config.input, &mut device, disabled);
                    }
                }
            }
            Action::Spawn(command) => {
                let (token, _) = self.swayward.activation_state.create_external_token(None);
                spawn(command, Some(token.clone()));
            }
            Action::SpawnSh(command) => {
                let (token, _) = self.swayward.activation_state.create_external_token(None);
                spawn_sh(command, Some(token.clone()));
            }
            Action::DoScreenTransition(delay_ms) => {
                self.backend.with_primary_renderer(|renderer| {
                    self.swayward.do_screen_transition(renderer, delay_ms);
                });
            }
            Action::ForceSendFrameCallbacks => {
                self.swayward.force_send_frame_callbacks();
            }
            _ => error!(?action, "misrouted action"),
        }
    }
}
