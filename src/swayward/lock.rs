use super::*;

impl State {
    pub fn begin_session_lock(&mut self, confirmation: SessionLocker) {
        if !self.swayward.lock(confirmation) {
            return;
        }

        // End existing grabs and move focus off the desktop before dispatching another request.
        let time = InputTime::now();
        if let Some(pointer) = self.swayward.seat.get_pointer() {
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
        }
        if let Some(touch) = self.swayward.seat.get_touch() {
            touch.unset_grab(self);
            touch.cancel(self);
        }
        for tool in self.swayward.seat.tablet_seat().get_tools().into_values() {
            tool.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
        }
        self.swayward.tablet_cursor_location = None;
        self.refresh_pointer_contents();
        self.update_keyboard_focus();
    }
}

impl Swayward {
    pub(super) fn ensure_lock_redraw(&mut self, output: &Output) {
        let Some(frame) = self.lock_frame(output) else {
            return;
        };
        let output = output.downgrade();
        self.event_loop
            .insert_source(
                Timer::from_duration(Duration::from_millis(100)),
                move |_, _, state| {
                    let swayward = &mut state.swayward;
                    let Some(output) = output.upgrade() else {
                        return TimeoutAction::Drop;
                    };
                    if !swayward.output_exists(&output)
                        || swayward.lock_frame(&output) != Some(frame)
                        || !swayward.needs_lock_frame(&output)
                    {
                        return TimeoutAction::Drop;
                    }

                    swayward.queue_redraw(&output);
                    TimeoutAction::ToDuration(Duration::from_millis(100))
                },
            )
            .unwrap();
    }

    #[cfg(test)]
    pub(crate) fn set_test_lock_deadline(&mut self, deadline: Duration) {
        self.lock_deadline = deadline;
    }

    /// Shortens the real out-of-sight suspend timer so tests can observe both
    /// sides of its expiry without sleeping for seconds.
    #[cfg(test)]
    pub(crate) fn set_test_suspend_delay(&mut self, delay: Duration) {
        self.suspend_delay = delay;
    }

    #[cfg(test)]
    pub(crate) fn test_suspend_delay(&self) -> Duration {
        self.suspend_delay
    }

    /// Includes arming and orphaned locks: neither may expose the desktop or its input.
    pub fn is_locked(&self) -> bool {
        !matches!(self.lock_state, LockState::Unlocked)
    }

    pub(crate) fn desktop_capture_allowed(&self, generation: u64) -> bool {
        !self.is_locked() && self.lock_generation == generation
    }

    pub fn lock_frame(&self, output: &Output) -> Option<LockFrame> {
        self.is_locked().then(|| LockFrame {
            generation: self.lock_generation,
            scanout_epoch: self.output_state[output].lock_scanout_epoch,
        })
    }

    pub fn needs_lock_frame(&self, output: &Output) -> bool {
        let state = &self.output_state[output];
        self.is_locked()
            && !state.scanout_blanked
            && state.presented_lock_generation != Some(self.lock_generation)
    }

    pub fn lock_frame_presented(&mut self, output: &Output, frame: Option<LockFrame>) {
        let Some(frame) = frame else { return };
        if self.lock_frame(output) != Some(frame) {
            return;
        }
        self.output_state
            .get_mut(output)
            .unwrap()
            .presented_lock_generation = Some(frame.generation);
        self.maybe_confirm_lock();
    }

    pub fn invalidate_lock_scanout(&mut self, output: &Output) {
        let state = self.output_state.get_mut(output).unwrap();
        state.lock_scanout_epoch = state.lock_scanout_epoch.wrapping_add(1);
        state.presented_lock_generation = None;
        state.scanout_blanked = false;
        self.ensure_lock_redraw(output);
    }

    pub fn lock_scanout_blanked(&mut self, output: &Output) {
        self.invalidate_lock_scanout(output);
        let state = self.output_state.get_mut(output).unwrap();
        state.scanout_blanked = true;
        state.vblank_throttle.reset();
        // Clearing the DRM surface also discards the frame we were waiting for.
        if matches!(state.redraw_state, RedrawState::WaitingForVBlank { .. }) {
            state.redraw_state = RedrawState::Idle;
        }
        self.maybe_confirm_lock();
    }

    fn lock_owner(&self) -> Option<&ExtSessionLockV1> {
        match &self.lock_state {
            LockState::Unlocked | LockState::Abandoned => None,
            LockState::WaitingForSurfaces { confirmation, .. }
            | LockState::Locking(confirmation) => Some(confirmation.ext_session_lock()),
            LockState::Locked(lock) => Some(lock),
        }
    }

    pub fn observe_lock_owner(&mut self) {
        // Smithay's lock_destroyed callback covers explicit destroy requests before
        // confirmation, but not disconnects (in either phase).
        if let Some(lock) = self.lock_owner().filter(|lock| !lock.is_alive()).cloned() {
            self.lock_owner_destroyed(&lock);
        }
    }

    pub fn lock_owner_destroyed(&mut self, lock: &ExtSessionLockV1) {
        if self.lock_owner() != Some(lock) {
            return;
        }

        info!("session locker disappeared; keeping the session closed");
        let previous = mem::replace(&mut self.lock_state, LockState::Abandoned);
        if let LockState::WaitingForSurfaces { deadline_token, .. } = previous {
            self.event_loop.remove(deadline_token);
        }
        for state in self.output_state.values_mut() {
            state.lock_surface = None;
        }
        self.queue_redraw_all();
    }

    fn lock(&mut self, confirmation: SessionLocker) -> bool {
        self.observe_lock_owner();
        if self.lock_owner().is_some() {
            info!("refusing lock as another client owns it");
            return false;
        }

        info!("locking session");
        self.lock_generation = self.lock_generation.wrapping_add(1);
        let generation = self.lock_generation;

        // Paint the fallback immediately, but allow time for the lock client to paint its
        // surfaces before we confirm. The deadline also handles clients without surfaces.
        #[cfg(not(test))]
        let lock_deadline = Duration::from_millis(1000);
        #[cfg(test)]
        let lock_deadline = self.lock_deadline;
        let deadline_token = self
            .event_loop
            .insert_source(Timer::from_duration(lock_deadline), move |_, _, state| {
                let swayward = &mut state.swayward;
                swayward.observe_lock_owner();
                if swayward.lock_generation == generation
                    && matches!(swayward.lock_state, LockState::WaitingForSurfaces { .. })
                {
                    trace!("lock deadline expired, continuing");
                    swayward.continue_to_locking();
                }
                TimeoutAction::Drop
            })
            .unwrap();
        self.lock_state = LockState::WaitingForSurfaces {
            confirmation,
            deadline_token,
        };

        self.screenshot_ui.close();
        self.exit_confirm_dialog.hide();
        self.cursor_manager
            .set_cursor_image(CursorImageStatus::default_named());
        self.cancel_mru();
        self.dnd_icon = None;
        self.pointer_constraint_position_hint = None;
        if let Some(pointer) = self.seat.get_pointer() {
            if let Some(surface) = pointer.current_focus() {
                with_pointer_constraint(&surface, &pointer, |constraint| {
                    if let Some(constraint) = constraint {
                        constraint.deactivate();
                    }
                });
            }
        }
        for state in self.output_state.values_mut() {
            state.screen_transition = None;
        }

        self.activation_state.retain_tokens(|_, _| false);
        for window in self.unmapped_windows.values_mut() {
            window.activation_token_data = None;
        }
        self.screencopy_state.cancel_frames();
        // Window image-copy sessions use the same desktop-only rendering path as window casts.
        self.image_copy_sessions
            .retain(|s| image_copy_capture_impl::source_mapped_id(&s.session.source()).is_none());
        self.image_copy_cursor_sessions
            .retain(|s| image_copy_capture_impl::source_mapped_id(&s.session.source()).is_none());
        #[cfg(feature = "xdp-gnome-screencast")]
        self.stop_window_casts_for_lock();

        use smithay::wayland::selection::{data_device, primary_selection};
        data_device::set_data_device_focus(&self.display_handle, &self.seat, None);
        primary_selection::set_primary_focus(&self.display_handle, &self.seat, None);
        data_device::clear_data_device_selection(&self.display_handle, &self.seat);
        primary_selection::clear_primary_selection(&self.display_handle, &self.seat);

        for output in self.output_state.keys().cloned().collect::<Vec<_>>() {
            self.ensure_lock_redraw(&output);
        }
        self.queue_redraw_all();
        self.maybe_continue_to_locking();
        true
    }

    pub fn maybe_continue_to_locking(&mut self) {
        if !matches!(self.lock_state, LockState::WaitingForSurfaces { .. }) {
            return;
        }
        if self.output_state.values().all(|state| {
            state
                .lock_surface
                .as_ref()
                .is_some_and(|surface| is_mapped(surface.wl_surface()))
        }) {
            self.continue_to_locking();
        }
    }

    fn continue_to_locking(&mut self) {
        let LockState::WaitingForSurfaces {
            confirmation,
            deadline_token,
        } = mem::take(&mut self.lock_state)
        else {
            unreachable!();
        };
        self.event_loop.remove(deadline_token);
        self.lock_state = LockState::Locking(confirmation);
        self.queue_redraw_all();
        self.maybe_confirm_lock();
    }

    fn lock_coverage_complete(&self) -> bool {
        self.output_state
            .keys()
            .all(|output| !self.needs_lock_frame(output))
    }

    pub(super) fn maybe_confirm_lock(&mut self) {
        self.observe_lock_owner();
        if !matches!(self.lock_state, LockState::Locking(_)) || !self.lock_coverage_complete() {
            return;
        }
        let LockState::Locking(confirmation) = mem::take(&mut self.lock_state) else {
            unreachable!();
        };
        let lock = confirmation.ext_session_lock().clone();
        confirmation.lock();
        self.lock_state = LockState::Locked(lock);
    }

    pub fn unlock(&mut self) {
        info!("unlocking session");
        self.lock_state = LockState::Unlocked;
        for output_state in self.output_state.values_mut() {
            output_state.lock_surface = None;
            output_state.presented_lock_generation = None;
        }
        self.queue_redraw_all();
    }

    #[cfg(feature = "dbus")]
    pub(super) fn update_locked_hint(&mut self) {
        use std::sync::LazyLock;

        if !self.is_session_instance {
            return;
        }

        static XDG_SESSION_ID: LazyLock<Option<String>> = LazyLock::new(|| {
            let id = std::env::var("XDG_SESSION_ID").ok();
            if id.is_none() {
                warn!(
                    "env var 'XDG_SESSION_ID' is unset or invalid; logind LockedHint won't be set"
                );
            }
            id
        });

        let Some(session_id) = &*XDG_SESSION_ID else {
            return;
        };

        fn call(session_id: &str, locked: bool) -> anyhow::Result<()> {
            let conn = zbus::blocking::Connection::system()
                .context("error connecting to the system bus")?;

            let message = conn
                .call_method(
                    Some("org.freedesktop.login1"),
                    "/org/freedesktop/login1",
                    Some("org.freedesktop.login1.Manager"),
                    "GetSession",
                    &(session_id),
                )
                .context("failed to call GetSession")?;

            let message_body = message.body();
            let session_path: zbus::zvariant::ObjectPath = message_body
                .deserialize()
                .context("failed to deserialize GetSession reply")?;

            conn.call_method(
                Some("org.freedesktop.login1"),
                session_path,
                Some("org.freedesktop.login1.Session"),
                "SetLockedHint",
                &(locked),
            )
            .context("failed to call SetLockedHint")?;

            Ok(())
        }

        // Consider only the fully locked state here. When using the locked hint with sleep
        // inhibitor tools, we want to allow sleep only after the screens are fully cleared with
        // the lock screen, which corresponds to the Locked state.
        let locked = matches!(self.lock_state, LockState::Locked(_))
            || matches!(self.lock_state, LockState::Abandoned) && self.lock_coverage_complete();

        if self.locked_hint.is_some_and(|h| h == locked) {
            return;
        }

        self.locked_hint = Some(locked);

        let res = thread::Builder::new()
            .name("Logind LockedHint Updater".to_owned())
            .spawn(move || {
                let _span = tracy_client::span!("LockedHint");

                if let Err(err) = call(session_id, locked) {
                    warn!("failed to set logind LockedHint: {err:?}");
                }
            });

        if let Err(err) = res {
            warn!("error spawning a thread to set logind LockedHint: {err:?}");
        }
    }

    pub fn new_lock_surface(&mut self, surface: LockSurface, output: &Output) {
        let Some(lock) = self.lock_owner() else {
            return;
        };

        if lock.client() != surface.wl_surface().client() {
            debug!("ignoring lock surface from an unrelated client");
            return;
        }

        if lock != surface.ext_session_lock() {
            debug!("ignoring lock surface from an unrelated lock instance");
            return;
        }

        let Some(output_state) = self.output_state.get_mut(output) else {
            error!("missing output state");
            return;
        };

        output_state.lock_surface = Some(surface);
    }
}
