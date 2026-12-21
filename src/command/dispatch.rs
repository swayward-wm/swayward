use swayward_ipc::command::parse_with_variables;
use swayward_ipc::CommandOutcome;

use super::settings::execute_global_setting;
use super::targeted::{
    execute_targeted, focused_con_id, mark_focused, matching_targets, set_client_colors,
    unmark_focused, unmark_target, Match,
};
use super::{
    bindings, failure, focus, gaps, layout, movement, output, rules, scratchpad, session, success,
    window, workspace, Command, ParsedCommand,
};
use crate::swayward::State;

pub fn execute(state: &mut State, input: &str) -> Vec<CommandOutcome> {
    state.ipc_begin_workspace_transaction();
    let outermost = state.swayward.command_node_remaps.is_none();
    state.swayward.command_node_remaps.get_or_insert_default();
    // Sway expands variables before dispatch, for every argument except the
    // name being defined by `set` (`sway/sway/commands.c:283-285`). This is the
    // single choke point for both IPC commands and key bindings, matching
    // sway, where a binding re-enters execute_command at press time
    // (`sway/sway/commands/bind.c:635`).
    let parsed = parse_with_variables(input, &state.swayward.sway_variables);
    // Sway stops the list after the first CMD_INVALID result, whether the
    // parser or a handler produced it, and continues past CMD_FAILURE
    // (`sway/sway/commands.c:296-299`, `316-321`).
    let mut retained_targets = None;
    let mut outcomes = Vec::new();
    // Focus may have moved since the last command (pointer, bindings).
    state.swayward.layout.sync_seat_workspace_if_moved();
    for parsed in parsed {
        let outcome = match parsed {
            Ok(parsed) => {
                if parsed.criteria_start {
                    retained_targets = None;
                }
                // `container_swap` saves and restores the seat's
                // `prev_workspace_name` around its focus changes
                // (sway/sway/tree/container.c:1850-1869).
                let saved = matches!(parsed.command, Command::Swap(_))
                    .then(|| state.swayward.layout.seat_back_and_forth());
                // `move <direction>` never calls `seat_set_focus`, so the seat keeps
                // its workspace and `prev_workspace_name` even when the view crosses
                // outputs (sway/sway/commands/move.c:277-298, 672-745). Nor does
                // `move [absolute] position|center|mouse`, which re-homes a floater
                // through `container_floating_move_to` (sway/sway/tree/container.c:
                // 1113-1145; sway/sway/commands/move.c:775, 831, 917).
                let keeps_seat = matches!(
                    parsed.command,
                    Command::MoveDirection { .. } | Command::MovePosition(_)
                );
                // Sway clears a view's urgency in `seat_set_focus` whichever
                // command moves seat focus onto it (sway/sway/input/seat.c:
                // 1223-1240). When seat focus returns from a split or the
                // workspace to the view that kept keyboard focus, no keyboard
                // focus change follows, so clear it here.
                let seat_view_before = focus::seat_focused_view(state);
                let focus_before = seat_focus(state);
                let outcome = execute_one(state, parsed, &mut retained_targets);
                focus::refocus_clears_urgency(state, seat_view_before);
                match saved {
                    Some(saved) => state.swayward.layout.restore_seat_back_and_forth(saved),
                    // Only `seat_set_focus` moves `seat->workspace`
                    // (sway/sway/input/seat.c:1098-1113, 1195), so a command
                    // that changes no focus leaves a stale seat workspace alone.
                    None if keeps_seat || seat_focus(state) == focus_before => state
                        .swayward
                        .layout
                        .observe_active_workspace_without_seat_focus(),
                    None => state.swayward.layout.sync_seat_workspace(),
                }
                outcome
            }
            // Sway sets the handler context per command, after earlier
            // commands in the list have moved focus
            // (`sway/sway/commands.c:288-293`).
            Err(error) => error.resolve(super::targeted::focused_node(state)),
        };
        let invalid = is_invalid(&outcome);
        outcomes.push(outcome);
        if invalid {
            break;
        }
    }
    // A command that arranged a workspace through its tiling tree also put its fullscreen
    // floating group back at the output box (sway/tree/arrange.c:310-316).
    state.swayward.layout.sync_floating_arranges();
    state.ipc_commit_workspace_transaction();
    if outermost {
        state.swayward.command_node_remaps = None;
    }
    outcomes
}

/// The seat's focused workspace and node, to tell whether a command changed
/// seat focus.
fn seat_focus(
    state: &State,
) -> (
    Option<crate::layout::workspace::WorkspaceId>,
    swayward_ipc::command::FocusedNode,
    Option<super::CommandTarget>,
) {
    (
        state
            .swayward
            .layout
            .active_workspace()
            .map(|workspace| workspace.id()),
        super::targeted::focused_node(state),
        super::targeted::focused_target(state),
    )
}

/// Whether an outcome is sway's CMD_INVALID, which ends a command list.
fn is_invalid(outcome: &CommandOutcome) -> bool {
    !outcome.success && outcome.parse_error == Some(true)
}

/// Run a handler once per criteria match as sway does: every match runs, the
/// last failure is reported, and a CMD_INVALID stops the remaining matches
/// (`sway/sway/commands.c:305-323`).
fn for_each_match<T>(
    targets: impl IntoIterator<Item = T>,
    mut run: impl FnMut(T) -> CommandOutcome,
) -> CommandOutcome {
    let mut last_failure = None;
    for target in targets {
        let outcome = run(target);
        if is_invalid(&outcome) {
            return outcome;
        }
        if !outcome.success {
            last_failure = Some(outcome);
        }
    }
    last_failure.unwrap_or_else(success)
}

fn run_focused(state: &mut State, command: Command) -> super::HandlerResult {
    match command {
        Command::Swap(target) => movement::swap_focused(state, target),
        // A bare `focus` without criteria has no container to focus
        // (sway/sway/commands/focus.c:381-383).
        Command::Focus => Err(failure("No container to focus was specified.")),
        Command::FocusWorkspace => Err(failure("No container to focus was specified.")),
        Command::FocusDirection(direction) => Ok(focus::direction(state, direction)),
        Command::FocusOutput(identifier) => super::handled(focus::output(state, &identifier)),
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
        Command::LayoutDefault => super::handled(layout::default(state)),
        Command::LayoutToggle(cycle) => super::handled(layout::toggle(state, &cycle)),
        Command::Layout(value) => super::handled(layout::set(state, value)),
        Command::Split(value) => super::handled(layout::split(state, value)),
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

fn execute_one(
    state: &mut State,
    parsed: ParsedCommand,
    retained_targets: &mut Option<(usize, Vec<Match>)>,
) -> CommandOutcome {
    let (remap_start, targets) = match parsed.criteria.as_ref() {
        // The block was parsed, and its regexes compiled, when the command
        // was parsed. Only `con_id=__focused__` depends on the focus the
        // command runs under, and sway treats a block that resolves to
        // nothing as empty (`sway/sway/criteria.c:19-42`), which its handler
        // answers with CMD_INVALID (`sway/sway/commands.c:236-242`).
        Some(criteria) if criteria.is_empty_with(focused_con_id(state)) => {
            return swayward_ipc::command::parse_error("Criteria is empty");
        }
        Some(criteria) => retained_targets
            .get_or_insert_with(|| {
                let remap_start = state
                    .swayward
                    .command_node_remaps
                    .as_ref()
                    .map_or(0, Vec::len);
                (remap_start, matching_targets(state, criteria))
            })
            .clone(),
        None => (0, Vec::new()),
    };
    if parsed.criteria.is_some() {
        if targets.is_empty() {
            return failure("No matching node.");
        }
        if matches!(parsed.command, Command::Exit | Command::Reload) {
            let name = if matches!(parsed.command, Command::Exit) {
                "exit"
            } else {
                "reload"
            };
            return failure(format!("criteria are not supported for {name}"));
        }
        // Every layout option is a sway global handler, and sway runs a
        // handler once per criteria match whether or not it reads the matched
        // container (`sway/sway/commands.c:305-326`).
        if let Command::SetLayoutOption(option) = &parsed.command {
            return for_each_match(targets, |_| execute_global_setting(state, option));
        }
        // Sway's handlers move seat focus as they run, so the focus a match leaves behind is
        // already on the seat stack when the next match runs: after `move` refocuses the old
        // workspace (sway/commands/move.c:598-608) that view ranks as recently focused even
        // if the next match moves it too.
        return for_each_match(targets, |found| {
            let Some(found) = found.resolve(state, remap_start) else {
                return failure("No matching node.");
            };
            if let Command::Unmark(identifier) = &parsed.command {
                unmark_target(state, found.target, identifier.as_deref());
                return success();
            }
            let command = &parsed.command;
            let arrange = super::arrange::before(state, command, Some(found.target));
            let outcome = execute_targeted(state, command, found);
            if let Some(arrange) = arrange.filter(|_| outcome.success) {
                super::arrange::after(state, arrange);
            }
            state.update_keyboard_focus();
            outcome
        });
    }

    let arrange = super::arrange::before(
        state,
        &parsed.command,
        super::targeted::focused_target(state),
    );
    let action = match run_focused(state, parsed.command) {
        Ok(action) => action,
        Err(outcome) => return outcome,
    };
    if let Some(arrange) = arrange {
        super::arrange::after(state, arrange);
    }

    if let Some(action) = action {
        state.do_action(action, false);
    }
    state.ipc_refresh_layout();
    success()
}
