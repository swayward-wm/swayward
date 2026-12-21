//! The dispatch table for a command without a criteria block: sway's
//! handler reads the seat's focused container
//! (`sway/sway/commands.c:181-200`).

use swayward_ipc::command::Command;

use super::super::settings::{execute_global_setting, set_client_colors};
use super::super::targeted::{mark_focused, unmark_focused};
use super::super::{
    bindings, failure, focus, gaps, handled, layout, movement, output, rules, scratchpad, session,
    window, workspace, HandlerResult,
};
use crate::swayward::State;

pub(super) fn run(state: &mut State, command: Command) -> HandlerResult {
    match command {
        Command::Swap(target) => movement::swap_focused(state, target),
        // A bare `focus` without criteria has no container to focus
        // (sway/sway/commands/focus.c:381-383).
        Command::Focus => Err(failure("No container to focus was specified.")),
        Command::FocusWorkspace => Err(failure("No container to focus was specified.")),
        Command::FocusDirection(direction) => Ok(focus::direction(state, direction)),
        Command::FocusOutput(identifier) => handled(focus::output(state, &identifier)),
        Command::FocusParent => {
            focus::parent(state);
            Ok(None)
        }
        Command::FocusChild => {
            focus::child(state);
            Ok(None)
        }
        Command::FocusNext => Ok(focus::next_or_prev(state, true)),
        Command::FocusPrev => Ok(focus::next_or_prev(state, false)),
        Command::FocusNextSibling => Ok(focus::next_prev_sibling(state, true)),
        Command::FocusPrevSibling => Ok(focus::next_prev_sibling(state, false)),
        Command::FocusFloating => focus::mode(state, true),
        Command::FocusTiling => focus::mode(state, false),
        Command::FocusModeToggle => focus::mode_toggle(state),
        Command::MoveDirection { direction, pixels } => {
            movement::direction_focused(state, direction, pixels)
        }
        Command::MovePosition(position) => movement::position_focused(state, position),
        Command::MoveToWorkspace {
            target,
            auto_back_and_forth,
        } => movement::to_workspace_focused(state, target, auto_back_and_forth),
        Command::MoveToMark(mark) => movement::to_mark_focused(state, &mark),
        Command::MoveToOutput(target) => movement::to_output_focused(state, &target),
        Command::MoveWorkspaceToOutput(target) => {
            movement::workspace_to_output_focused(state, &target)
        }
        Command::MoveScratchpad => scratchpad::move_focused(state),
        Command::ScratchpadShow => scratchpad::show_focused(state),
        Command::LayoutDefault => handled(layout::default(state)),
        Command::LayoutToggle(cycle) => handled(layout::toggle(state, &cycle)),
        Command::Layout(value) => handled(layout::set(state, value)),
        Command::Split(value) => handled(layout::split(state, value)),
        Command::Fullscreen { mode, global } => {
            layout::fullscreen(state, mode, global);
            Ok(None)
        }
        Command::Opacity(value) => window::opacity_focused(state, value, false),
        Command::OpacityRelative(value) => window::opacity_focused(state, value, true),
        Command::TitleFormat(format) => window::title_format_focused(state, &format),
        Command::ShortcutsInhibitor(enable) => window::shortcuts_inhibitor_focused(state, enable),
        Command::InhibitIdle(mode) => window::inhibit_idle_focused(state, mode),
        Command::AllowTearing(allow) => window::allow_tearing_focused(state, allow),
        Command::MaxRenderTime(msec) => window::max_render_time_focused(state, msec),
        Command::Sticky(value) => window::sticky_focused(state, &value),
        Command::Border(border) => window::border_focused(state, &border),
        Command::Floating(mode) => window::floating_focused(state, mode),
        Command::Urgent(value) => window::urgent_focused(state, &value),
        Command::Workspace {
            target,
            auto_back_and_forth,
        } => workspace::activate(state, target, auto_back_and_forth),
        Command::AssignWorkspace { target, outputs } => workspace::assign(state, target, &outputs),
        Command::RenameWorkspace { old, new_name } => workspace::rename(state, old, new_name),
        Command::Kill => window::kill_focused(state),
        Command::ResizeSet { width, height } => window::resize_set_focused(state, width, height),
        Command::Resize {
            grow,
            axis,
            first,
            second,
        } => window::resize_focused(state, grow, axis, first, second),
        Command::Reload => session::reload(state),
        Command::Exit => session::exit(state),
        Command::CreateOutput => output::create(state),
        Command::InputSwitchLayout { identifier, target } => {
            output::switch_layout(state, &identifier, target)
        }
        Command::Output { target, actions } => output::configure(state, target, actions),
        Command::SetClientColors { class, colors } => {
            set_client_colors(state, class, colors);
            Ok(None)
        }
        Command::SetLayoutOption(option) => Err(execute_global_setting(state, &option)),
        Command::Gaps {
            inner,
            sides,
            all,
            operation,
            amount,
        } => gaps::update(state, inner, sides, all, operation, amount),
        Command::GapsDefaults {
            inner,
            sides,
            amount,
        } => gaps::defaults(state, inner, sides, amount),
        Command::WorkspaceGaps {
            name,
            inner,
            sides,
            amount,
        } => gaps::workspace(state, name, inner, sides, amount),
        Command::Mode {
            name,
            pango_markup,
            subcommand,
        } => bindings::mode(state, name, pango_markup, subcommand),
        Command::Set { name, value } => {
            bindings::set_variable(state, name, value);
            Ok(None)
        }
        Command::Bind {
            key,
            command,
            keycode,
            release,
            locked,
            inhibited,
            no_repeat,
            input_device,
        } => bindings::bind(
            state,
            bindings::BindingCommand {
                key,
                command,
                keycode,
                release,
                locked,
                inhibited,
                no_repeat,
                input_device,
            },
        ),
        Command::SwitchBind {
            switch,
            command,
            locked,
        } => bindings::switch_bind(state, switch, command, locked),
        Command::Nop => Ok(None),
        Command::Exec {
            command,
            no_startup_id,
        } => session::exec(state, command, no_startup_id),
        Command::Mark {
            add,
            toggle,
            identifier,
        } => mark_focused(state, add, toggle, &identifier),
        Command::Unmark(identifier) => unmark_focused(state, identifier.as_deref()),
        Command::Assign { criteria, target } => rules::assign(state, criteria, target),
        Command::NoFocus { criteria } => rules::no_focus(state, criteria),
        Command::ForWindow { criteria, command } => rules::for_window(state, criteria, command),
    }
}
