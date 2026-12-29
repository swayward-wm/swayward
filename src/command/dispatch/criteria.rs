//! The dispatch table for a command with a criteria block: sway's handler
//! reads the container the criteria matched, once per match
//! (`sway/sway/commands.c:236-262`, `305-326`).

use swayward_ipc::command::Command;

use super::super::movement::{
    move_direction, move_position, move_target_to_mark, move_target_to_workspace,
    move_workspace_to_output, MoveTarget,
};
use super::super::settings::{execute_global_setting, set_client_colors};
use super::super::targeted::{
    mark_target, set_allow_tearing, set_inhibit_idle, set_max_render_time, set_shortcuts_inhibitor,
    unmark_target, Match,
};
use super::super::{
    failure, focus, handled, handled_outcome, layout, movement, scratchpad, success, window,
    workspace, HandlerResult,
};
use crate::swayward::State;

/// `None`, with nothing changed, for a command that takes no criteria target.
pub(super) fn run(state: &mut State, command: &Command, found: Match) -> Option<HandlerResult> {
    let target = found.target;
    Some(match command {
        Command::Mark {
            add,
            toggle,
            identifier,
        } => {
            mark_target(state, target, identifier, *add, *toggle);
            Ok(None)
        }
        // `unmark` changes only the marks, which the event diff at the end
        // of the command list reports. Re-baselining the IPC view here
        // would fold the change into the baseline and lose the event, so
        // the handler answers without the shared epilogue.
        Command::Unmark(identifier) => {
            unmark_target(state, target, identifier.as_deref());
            Err(success())
        }
        Command::Swap(swap_target) => {
            handled_outcome(movement::swap_target(state, target, swap_target))
        }
        Command::MoveDirection { direction, pixels } => handled_outcome(move_direction(
            state,
            target,
            *direction,
            *pixels,
            crate::layout::ActivateWindow::No,
            false,
        )),
        Command::MovePosition(position) => {
            let moved = move_position(state, MoveTarget::Criteria(target), position);
            if moved.is_ok() {
                state.swayward.queue_redraw_all();
            }
            handled(moved.map_err(failure))
        }
        Command::MoveToWorkspace {
            target: workspace_target,
            auto_back_and_forth,
        } => {
            let auto_back_and_forth = *auto_back_and_forth
                && state
                    .swayward
                    .config
                    .borrow()
                    .input
                    .workspace_auto_back_and_forth;
            handled_outcome(move_target_to_workspace(
                state,
                target,
                workspace_target.clone(),
                true,
                auto_back_and_forth,
            ))
        }
        Command::MoveToMark(mark) => movement::refuse_global_fullscreen_move(state, target)
            .and_then(|()| handled_outcome(move_target_to_mark(state, target, mark))),
        Command::MoveWorkspaceToOutput(output) => handled_outcome(move_workspace_to_output(
            state,
            MoveTarget::Criteria(target),
            output,
        )),
        Command::MoveToOutput(output) => movement::to_output_targeted(state, target, output),
        Command::MoveScratchpad => handled(scratchpad::move_targeted(state, target)),
        Command::ScratchpadShow => handled(scratchpad::show_targeted(state, target)),
        Command::Fullscreen { mode, global } => {
            handled(layout::fullscreen_targeted(state, target, *mode, *global))
        }
        Command::ShortcutsInhibitor(enable) => {
            handled(set_shortcuts_inhibitor(state, target, *enable))
        }
        Command::InhibitIdle(mode) => handled(set_inhibit_idle(state, target, *mode)),
        Command::AllowTearing(allow) => handled(set_allow_tearing(state, target, *allow)),
        Command::MaxRenderTime(msec) => handled(set_max_render_time(state, target, *msec)),
        Command::Sticky(value) => handled(window::sticky(state, target, value)),
        Command::SetClientColors { class, colors } => {
            set_client_colors(state, *class, *colors);
            Ok(None)
        }
        Command::Opacity(value) => handled(window::opacity(state, target, *value, false)),
        Command::OpacityRelative(value) => handled(window::opacity(state, target, *value, true)),
        Command::TitleFormat(format) => handled(window::title_format(state, target, format)),
        Command::Border(border) => handled(window::border(state, target, border)),
        Command::Floating(mode) => handled(window::floating(state, found.subject(), *mode)),
        Command::Urgent(value) => handled(window::urgent(state, target, value)),
        Command::Kill => handled(window::kill(state, found.subject())),
        Command::ResizeSet { width, height } => {
            handled(window::resize_set(state, target, *width, *height))
        }
        Command::Resize {
            grow,
            axis,
            first,
            second,
        } => handled(window::resize(state, target, *grow, *axis, *first, *second)),
        Command::Focus => handled(focus::targeted(state, target)),
        Command::FocusWorkspace => handled(focus::targeted_workspace(state, target)),
        Command::FocusDirection(direction) => {
            handled(focus::targeted_direction(state, target, *direction))
        }
        Command::FocusOutput(identifier) => handled(focus::output(state, identifier)),
        Command::Layout(value) => handled(layout::targeted(state, target, *value)),
        Command::LayoutToggle(toggle) => handled(layout::toggle_targeted(state, target, toggle)),
        Command::LayoutDefault => handled(layout::default_targeted(state, target)),
        Command::Split(value) => handled(layout::split_targeted(state, target, *value)),
        Command::RenameWorkspace { old, new_name } => {
            workspace::rename_targeted(state, target, old.as_ref(), new_name)
        }
        Command::Nop => Ok(None),
        // A sway global handler: the matched container is irrelevant, so
        // the dispatcher runs this one per match without resolving the
        // match and never reaches this arm.
        Command::SetLayoutOption(option) => Err(execute_global_setting(state, option)),
        Command::FocusParent
        | Command::FocusChild
        | Command::FocusNext
        | Command::FocusPrev
        | Command::FocusNextSibling
        | Command::FocusPrevSibling
        | Command::FocusFloating
        | Command::FocusTiling
        | Command::FocusModeToggle
        | Command::Workspace { .. }
        | Command::AssignWorkspace { .. }
        | Command::Reload
        | Command::Exit
        | Command::CreateOutput
        | Command::InputSwitchLayout { .. }
        | Command::Output { .. }
        | Command::Gaps { .. }
        | Command::GapsDefaults { .. }
        | Command::WorkspaceGaps { .. }
        | Command::Mode { .. }
        | Command::Set { .. }
        | Command::Bind { .. }
        | Command::SwitchBind { .. }
        | Command::Exec { .. }
        | Command::Assign { .. }
        | Command::NoFocus { .. }
        | Command::ForWindow { .. } => return None,
    })
}
