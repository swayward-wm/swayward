mod cast;
mod monitor;
mod mru;
mod overview;
mod screenshot;
mod session;
mod tree;
mod window;
mod workspace;

use super::*;

impl State {
    pub fn handle_bind(&mut self, bind: Bind) {
        let finishes_press = is_paired_protocol_release(&bind);
        let allow_when_locked = bind.allow_when_locked || finishes_press;
        if self.swayward.is_locked() && !(allow_when_locked || allowed_when_locked(&bind.action)) {
            return;
        }
        // Binds are also filtered when looked up, but a key repeat or a held release bind can get
        // here after the screenshot UI opens.
        if self.swayward.screenshot_ui.is_open()
            && !(finishes_press || allowed_during_screenshot(&bind.action))
        {
            return;
        }

        if let Some(cooldown) = bind.cooldown {
            let cooldown_key = bind.cooldown_identity();
            match self
                .swayward
                .bind_cooldown_timers
                .entry(cooldown_key.clone())
            {
                Entry::Occupied(_) => return,
                Entry::Vacant(entry) => {
                    let timer = Timer::from_duration(cooldown);
                    let token = self
                        .swayward
                        .event_loop
                        .insert_source(timer, move |_, _, state| {
                            if state
                                .swayward
                                .bind_cooldown_timers
                                .remove(&cooldown_key)
                                .is_none()
                            {
                                error!("bind cooldown timer entry disappeared");
                            }
                            TimeoutAction::Drop
                        })
                        .unwrap();
                    entry.insert(token);
                }
            }
        }

        let event = sway_binding_event(&bind, self.backend.mod_key(&self.swayward.config.borrow()));
        let succeeded = match bind.action {
            Action::SwayCommand(command) => crate::command::execute(self, &command)
                .into_iter()
                .all(|outcome| outcome.success),
            action => {
                self.do_action(action, allow_when_locked);
                false
            }
        };
        if succeeded {
            if let (Some(server), Some(event)) = (&self.swayward.ipc_server, event) {
                server.send_event(event);
            }
        }
    }

    pub(super) fn focused_view_id(&self) -> Option<i64> {
        let workspace = self.swayward.layout.active_workspace()?;
        if workspace
            .focused_container_node()
            .is_some_and(|node| workspace.is_tiling_split(node))
        {
            return None;
        }
        self.swayward
            .layout
            .focus()
            .map(|window| crate::ipc::tree::window_id(window.id()))
    }

    pub(super) fn emit_window_move(&mut self, moved: bool, id: Option<i64>) {
        if !moved {
            return;
        }
        self.ipc_refresh_layout();
        if let (Some(server), Some(id)) = (&self.swayward.ipc_server, id) {
            server.send_event(swayward_ipc::legacy::Event::WindowMoved { id });
        }
    }

    pub fn do_action(&mut self, action: Action, allow_when_locked: bool) {
        if self.swayward.is_locked() && !(allow_when_locked || allowed_when_locked(&action)) {
            return;
        }

        if let Some(touch) = self.swayward.seat.get_touch() {
            touch.cancel(self);
        }

        // Native bindings move the seat as commands do: sway's `set_workspace` records the
        // previous workspace on every focus change (sway/input/seat.c:1098-1113).
        self.swayward.layout.sync_seat_workspace_if_moved();
        self.do_action_unsynced(action);
        self.swayward.layout.sync_seat_workspace();
    }

    fn do_action_unsynced(&mut self, action: Action) {
        match action {
            Action::SwayCommand(..)
            | Action::Quit(..)
            | Action::ChangeVt(..)
            | Action::Suspend
            | Action::GlobalShortcutActivateAction(..)
            | Action::GlobalShortcutDeactivateAction(..)
            | Action::XxHotkeyPress(..)
            | Action::XxHotkeyRelease(..)
            | Action::PowerOffMonitors
            | Action::PowerOnMonitors
            | Action::ToggleDebugTint
            | Action::DebugToggleOpaqueRegions
            | Action::DebugToggleDamage
            | Action::ToggleTouchpad
            | Action::Spawn(..)
            | Action::SpawnSh(..)
            | Action::DoScreenTransition(..)
            | Action::ForceSendFrameCallbacks => self.do_session_action(action),
            Action::ScreenshotScreen(..)
            | Action::ConfirmScreenshot { .. }
            | Action::CancelScreenshot
            | Action::ScreenshotTogglePointer
            | Action::Screenshot(..)
            | Action::ScreenshotWindow(..) => self.do_screenshot_action(action),
            Action::ToggleKeyboardShortcutsInhibit
            | Action::CloseWindow
            | Action::CloseWindowById(..)
            | Action::FullscreenWindow
            | Action::ToggleWindowedFullscreen
            | Action::SetColumnWidth(..)
            | Action::SetWindowWidth(..)
            | Action::SetWindowHeight(..)
            | Action::ResetWindowHeight
            | Action::ExpandColumnToAvailableWidth
            | Action::ShowHotkeyOverlay
            | Action::ToggleWindowFloating
            | Action::MoveWindowToFloating
            | Action::MoveWindowToTiling
            | Action::FocusFloating
            | Action::FocusTiling
            | Action::SwitchFocusBetweenFloatingAndTiling
            | Action::ToggleWindowRuleOpacity => self.do_window_action(action),
            Action::FocusPanelNext => self.swayward.focus_panel(true),
            Action::FocusPanelPrevious => self.swayward.focus_panel(false),
            Action::FocusWindowInColumn(..)
            | Action::FocusWindowPrevious(..)
            | Action::SwitchLayout(..)
            | Action::MoveColumnLeft
            | Action::MoveColumnRight
            | Action::MoveColumnToFirst
            | Action::MoveColumnToLast
            | Action::MoveWindowDown
            | Action::MoveWindowUp
            | Action::ConsumeOrExpelWindowLeft
            | Action::ConsumeOrExpelWindowRight
            | Action::FocusColumnLeft
            | Action::FocusColumnLeftUnderMouse
            | Action::FocusColumnRight
            | Action::FocusColumnRightUnderMouse
            | Action::FocusColumnFirst
            | Action::FocusColumnLast
            | Action::FocusColumnRightOrFirst
            | Action::FocusColumnLeftOrLast
            | Action::FocusColumn(..)
            | Action::FocusWindowDown
            | Action::FocusWindowUp
            | Action::FocusWindowDownOrColumnLeft
            | Action::FocusWindowDownOrColumnRight
            | Action::FocusWindowUpOrColumnLeft
            | Action::FocusWindowUpOrColumnRight
            | Action::FocusWindowTop
            | Action::FocusWindowBottom
            | Action::FocusWindowDownOrTop
            | Action::FocusWindowUpOrBottom
            | Action::MoveColumnToIndex(..)
            | Action::ConsumeWindowIntoColumn
            | Action::ExpelWindowFromColumn
            | Action::SwapWindowRight
            | Action::SwapWindowLeft
            | Action::ToggleColumnTabbedDisplay
            | Action::SetColumnDisplay(..)
            | Action::SwitchPresetColumnWidth
            | Action::SwitchPresetColumnWidthBack
            | Action::SwitchPresetWindowWidth
            | Action::SwitchPresetWindowWidthBack
            | Action::SwitchPresetWindowHeight
            | Action::SwitchPresetWindowHeightBack
            | Action::CenterColumn
            | Action::CenterWindow
            | Action::CenterVisibleColumns
            | Action::MaximizeColumn
            | Action::MaximizeWindowToEdges => self.do_tree_action(action),
            Action::MoveWindowDownOrToWorkspaceDown
            | Action::MoveWindowUpOrToWorkspaceUp
            | Action::FocusWindowOrWorkspaceDown
            | Action::FocusWindowOrWorkspaceUp
            | Action::MoveWindowToWorkspaceDown(..)
            | Action::MoveWindowToWorkspaceUp(..)
            | Action::MoveWindowToWorkspace(..)
            | Action::MoveColumnToWorkspaceDown(..)
            | Action::MoveColumnToWorkspaceUp(..)
            | Action::MoveColumnToWorkspace(..)
            | Action::FocusWorkspaceDown
            | Action::FocusWorkspaceDownUnderMouse
            | Action::FocusWorkspaceUp
            | Action::FocusWorkspaceUpUnderMouse
            | Action::FocusWorkspace(..)
            | Action::FocusWorkspacePrevious
            | Action::MoveWorkspaceDown
            | Action::MoveWorkspaceUp
            | Action::MoveWorkspaceToIndex(..)
            | Action::SetWorkspaceName(..)
            | Action::UnsetWorkspaceName => self.do_workspace_action(action),
            Action::MoveColumnLeftOrToMonitorLeft
            | Action::MoveColumnRightOrToMonitorRight
            | Action::FocusWindowOrMonitorUp
            | Action::FocusWindowOrMonitorDown
            | Action::FocusColumnOrMonitorLeft
            | Action::FocusColumnOrMonitorRight
            | Action::FocusMonitorLeft
            | Action::FocusMonitorRight
            | Action::FocusMonitorDown
            | Action::FocusMonitorUp
            | Action::FocusMonitorPrevious
            | Action::FocusMonitorNext
            | Action::FocusMonitor(..)
            | Action::MoveWindowToMonitorLeft
            | Action::MoveWindowToMonitorRight
            | Action::MoveWindowToMonitorDown
            | Action::MoveWindowToMonitorUp
            | Action::MoveWindowToMonitorPrevious
            | Action::MoveWindowToMonitorNext
            | Action::MoveWindowToMonitor(..)
            | Action::MoveColumnToMonitorLeft
            | Action::MoveColumnToMonitorRight
            | Action::MoveColumnToMonitorDown
            | Action::MoveColumnToMonitorUp
            | Action::MoveColumnToMonitorPrevious
            | Action::MoveColumnToMonitorNext
            | Action::MoveColumnToMonitor(..)
            | Action::MoveWorkspaceToMonitorLeft
            | Action::MoveWorkspaceToMonitorRight
            | Action::MoveWorkspaceToMonitorDown
            | Action::MoveWorkspaceToMonitorUp
            | Action::MoveWorkspaceToMonitorPrevious
            | Action::MoveWorkspaceToMonitorNext
            | Action::MoveWorkspaceToMonitor(..) => self.do_monitor_action(action),
            Action::SetDynamicCastWindow
            | Action::SetDynamicCastMonitor(..)
            | Action::ClearDynamicCastTarget => self.do_cast_action(action),
            Action::ToggleOverview | Action::OpenOverview | Action::CloseOverview => {
                self.do_overview_action(action)
            }
            Action::MruConfirm
            | Action::MruCancel
            | Action::MruAdvance { .. }
            | Action::MruCloseCurrentWindow
            | Action::MruFirst
            | Action::MruLast
            | Action::MruSetScope(..)
            | Action::MruCycleScope => self.do_mru_action(action),
        }
    }
}
