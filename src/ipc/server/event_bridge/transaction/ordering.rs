//! The ordering pass: adjacent events the diff can discover the wrong way
//! round, and the output change a suppressed workspace move leaves behind.

use super::*;

/// Sway emits these at their tree mutation sites. Swayward's fallback diff
/// may discover an adjacent pair in the opposite order, so restore the
/// mutation order before flushing the operation-local transaction.
pub(super) fn restore_mutation_order(events: &mut [Event]) {
    let mut index = 0;
    while index + 1 < events.len() {
        let reverse_workspace_move = matches!(events[index], Event::WorkspaceMoved { .. })
            && matches!(events[index + 1], Event::WorkspaceEmptied { .. });
        let reverse_urgency = matches!(events[index], Event::WorkspaceUrgencyChanged { .. })
            && matches!(events[index + 1], Event::SwayWindowChanged { ref change, .. } if change == "urgent");
        if reverse_workspace_move || reverse_urgency {
            events.swap(index, index + 1);
        }
        index += 1;
    }
}

/// An operation whose workspace moves are suppressed emits its output change
/// where the last workspace it emptied left it, not where the diff found it.
pub(super) fn defer_output_change(events: &mut Vec<Event>) {
    let Some(output_event) = events
        .iter()
        .position(|event| matches!(event, Event::OutputChanged))
    else {
        return;
    };
    let event = events.remove(output_event);
    match events
        .iter()
        .rposition(|event| matches!(event, Event::WorkspaceEmptied { .. }))
    {
        Some(empty) => events.insert(empty + 1, event),
        None => events.push(event),
    }
}
