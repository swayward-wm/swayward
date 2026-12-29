use swayward_ipc::criteria::Criteria;

use super::targeted::focused_con_id;
use super::HandlerResult;
use crate::swayward::State;

/// The criteria a rule stores.
///
/// The block was parsed, and its patterns compiled, with the command. Only
/// `con_id=__focused__` is left over: sway resolves it while parsing, so a
/// stored rule keeps the id the focus had when the rule was made
/// (`sway/sway/criteria.c:682-690`), and a block that resolves to nothing is
/// empty, which these handlers answer with CMD_INVALID
/// (`sway/sway/commands/for_window.c:15-20`).
fn stored(state: &State, mut criteria: Criteria) -> Result<Criteria, swayward_ipc::CommandOutcome> {
    let focused = focused_con_id(state);
    if criteria.is_empty_with(focused) {
        return Err(swayward_ipc::command::parse_error("Criteria is empty"));
    }
    criteria.pin_focused_con_id(focused);
    Ok(criteria)
}

pub(super) fn assign(
    state: &mut State,
    criteria: Criteria,
    target: swayward_ipc::command::AssignmentTarget,
) -> HandlerResult {
    let criteria = stored(state, criteria)?;
    state
        .swayward
        .runtime_window_rules
        .push(crate::swayward::RuntimeWindowRule::Assign(criteria, target));
    Ok(None)
}

pub(super) fn no_focus(state: &mut State, criteria: Criteria) -> HandlerResult {
    let criteria = stored(state, criteria)?;
    if !state.swayward.runtime_window_rules.iter().any(|rule| {
        matches!(rule, crate::swayward::RuntimeWindowRule::NoFocus(existing) if *existing == criteria)
    }) {
        state
            .swayward
            .runtime_window_rules
            .push(crate::swayward::RuntimeWindowRule::NoFocus(criteria));
    }
    Ok(None)
}

pub(super) fn for_window(state: &mut State, criteria: Criteria, command: String) -> HandlerResult {
    let criteria = stored(state, criteria)?;
    if !state
        .swayward
        .for_window
        .iter()
        .any(|(existing_criteria, existing_command)| {
            *existing_criteria == criteria && *existing_command == command
        })
    {
        state
            .swayward
            .runtime_for_window
            .insert((criteria.raw().to_owned(), command.clone()));
        state.swayward.for_window.push((criteria, command));
    }
    Ok(None)
}
