//! Sway's command list runner, and the two dispatch tables it feeds: one
//! for a command with a criteria block and one for a command without
//! (`sway/sway/commands.c:276-330`).

use swayward_ipc::command::parse_with_variables_iter;
use swayward_ipc::CommandOutcome;

use super::settings::execute_global_setting;
use super::targeted::{focused_con_id, matching_targets, Match};
use super::{failure, focus, success, Command, CommandTarget, ParsedCommand};
use crate::swayward::State;
use crate::window::mapped::MappedId;

mod criteria;
mod focused;

pub fn execute(state: &mut State, input: &str) -> Vec<CommandOutcome> {
    execute_in(state, input, None)
}

/// Runs a `for_window` command list on the view it matched. Sway passes that
/// view as `execute_command`'s `con`, which stands in for the focused
/// container in every command without its own criteria, past `;` as well as
/// `,`, and logs each failure (`sway/sway/tree/view.c:569-593`,
/// `sway/sway/commands.c:289-295`).
pub fn execute_for_window(state: &mut State, input: &str, window: MappedId) {
    for outcome in execute_in(state, input, Some(window)) {
        if !outcome.success {
            let error = outcome.error.as_deref().unwrap_or("unknown error");
            warn!("for_window command {input:?} failed: {error}");
        }
    }
}

/// `con` is the view a command without criteria acts on instead of the
/// focused container.
fn execute_in(state: &mut State, input: &str, con: Option<MappedId>) -> Vec<CommandOutcome> {
    state.ipc_begin_workspace_transaction();
    let outermost = state.swayward.command_node_remaps.is_none();
    state.swayward.command_node_remaps.get_or_insert_default();
    // Sway expands variables before dispatch, for every argument except the
    // name being defined by `set` (`sway/sway/commands.c:283-285`). This is the
    // single choke point for both IPC commands and key bindings, matching
    // sway, where a binding re-enters execute_command at press time
    // (`sway/sway/commands/bind.c:635`).
    // The iterator owns its copy of the variables, so it holds no borrow of
    // `state`, and it parses each command only when the loop reaches it, so a
    // list cut short by CMD_INVALID leaves its tail unparsed.
    let parsed = parse_with_variables_iter(input, &state.swayward.sway_variables);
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
                let outcome = execute_one(state, parsed, &mut retained_targets, con);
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
            Err(error) => error.resolve(match con {
                Some(_) => swayward_ipc::command::FocusedNode::View,
                None => super::targeted::focused_node(state),
            }),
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
        state.swayward.prune_container_marks();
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

/// How one entry of a command list is dispatched.
enum Dispatch {
    /// No criteria block: the handler runs once against the seat's focused
    /// container (`sway/sway/commands.c:181-200`).
    Focused,
    /// A criteria block: the handler runs once per match, in walk order
    /// (`sway/sway/commands.c:305-326`).
    Matches {
        /// Where this command's node remaps start, so a retained match an
        /// earlier command moved resolves to the node it became.
        remap_start: usize,
        targets: Vec<Match>,
    },
    /// The entry is answered before any handler runs; this is its outcome.
    Answered(CommandOutcome),
}

impl Dispatch {
    fn resolve(
        state: &mut State,
        parsed: &ParsedCommand,
        retained_targets: &mut Option<(usize, Vec<Match>)>,
    ) -> Self {
        let Some(criteria) = parsed.criteria.as_ref() else {
            return Self::Focused;
        };
        // The block was parsed, and its regexes compiled, when the command
        // was parsed. Only `con_id=__focused__` depends on the focus the
        // command runs under, and sway treats a block that resolves to
        // nothing as empty (`sway/sway/criteria.c:19-42`), which its handler
        // answers with CMD_INVALID (`sway/sway/commands.c:236-242`).
        if criteria.is_empty_with(focused_con_id(state)) {
            return Self::Answered(swayward_ipc::command::parse_error("Criteria is empty"));
        }
        let (remap_start, targets) = retained_targets
            .get_or_insert_with(|| {
                let remap_start = state
                    .swayward
                    .command_node_remaps
                    .as_ref()
                    .map_or(0, Vec::len);
                (remap_start, matching_targets(state, criteria))
            })
            .clone();
        if targets.is_empty() {
            return Self::Answered(failure("No matching node."));
        }
        if matches!(parsed.command, Command::Exit | Command::Reload) {
            let name = if matches!(parsed.command, Command::Exit) {
                "exit"
            } else {
                "reload"
            };
            return Self::Answered(failure(format!("criteria are not supported for {name}")));
        }
        Self::Matches {
            remap_start,
            targets,
        }
    }
}

/// The epilogue both dispatch tables share.
///
/// Sway's handler arranges what it changed before it returns
/// (`sway/sway/tree/arrange.c:310-316`), so the IPC view of the layout is
/// re-baselined after that arrange. A handler that answered with `Err`
/// returns that outcome as it stands, including the few successful outcomes
/// that intentionally skip this epilogue.
fn finish(
    state: &mut State,
    arrange: Option<super::arrange::PendingArrange>,
    handled: super::HandlerResult,
) -> CommandOutcome {
    let action = match handled {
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

fn execute_one(
    state: &mut State,
    parsed: ParsedCommand,
    retained_targets: &mut Option<(usize, Vec<Match>)>,
    con: Option<MappedId>,
) -> CommandOutcome {
    if let Some(window) = con.filter(|_| parsed.criteria.is_none()) {
        let found = Match {
            target: CommandTarget::Window(window),
            node: None,
        };
        // A command that reads no container (`exec`, `workspace`, `mode`)
        // runs as it does without one.
        if let Some(outcome) = execute_match(state, &parsed.command, found) {
            return outcome;
        }
    }
    match Dispatch::resolve(state, &parsed, retained_targets) {
        Dispatch::Answered(outcome) => outcome,
        Dispatch::Focused => {
            let target = super::targeted::focused_target(state);
            let arrange = super::arrange::before(state, &parsed.command, target);
            let handled = focused::run(state, parsed.command);
            finish(state, arrange, handled)
        }
        // Sway's handlers move seat focus as they run, so the focus a match leaves behind is
        // already on the seat stack when the next match runs: after `move` refocuses the old
        // workspace (sway/commands/move.c:598-608) that view ranks as recently focused even
        // if the next match moves it too.
        Dispatch::Matches {
            remap_start,
            targets,
        } => {
            let command = &parsed.command;
            for_each_match(targets, |found| {
                // Every layout option is a sway global handler, and sway runs
                // a handler once per criteria match whether or not it reads
                // the matched container (`sway/sway/commands.c:305-326`), so
                // the match is not resolved for one.
                if let Command::SetLayoutOption(option) = command {
                    return execute_global_setting(state, option);
                }
                let Some(found) = found.resolve(state, remap_start) else {
                    return failure("No matching node.");
                };
                execute_match(state, command, found).unwrap_or_else(|| {
                    failure("criteria targets are not implemented for this command yet")
                })
            })
        }
    }
}

/// Runs `command` on one container instead of the focused one. `None`, with
/// nothing changed, when the command takes no such target.
fn execute_match(state: &mut State, command: &Command, found: Match) -> Option<CommandOutcome> {
    let arrange = super::arrange::before(state, command, Some(found.target));
    let handled = criteria::run(state, command, found)?;
    // Early-return `Err(success())` (e.g. `unmark`) intentionally skips
    // both the arrange epilogue and `update_keyboard_focus`.
    let skip_focus = matches!(&handled, Err(outcome) if outcome.success);
    let outcome = finish(state, arrange, handled);
    if !skip_focus {
        state.update_keyboard_focus();
    }
    Some(outcome)
}
