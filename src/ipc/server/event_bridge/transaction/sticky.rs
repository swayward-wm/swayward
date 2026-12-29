//! The sticky pass: the floating roots a workspace switch carries along.
//!
//! Sway emits the workspace `focus` event before it moves the sticky floaters
//! of the workspace it hides to the one it shows
//! (`sway/sway/input/seat.c:1195,1209-1221`), so the event still finds them on
//! the old workspace. The diff only runs once they have moved. Each refresh
//! therefore records which roots changed workspace, and the settle pass puts
//! those roots, and no others, back where the event found them.
//!
//! The record compares trees rather than reading the `move` events: the views
//! of a floating group are not among the windows the window diff walks, so a
//! group that moves produces no `move` event.

use swayward_ipc::Node;

use super::*;

/// Whether an event carries a sticky container.
pub(super) fn is_sticky(container: &serde_json::Value) -> bool {
    container["sticky"] == true
}

/// A sticky floating root one refresh found on another workspace than the
/// refresh before it.
pub(in super::super) struct StickyMove {
    /// The root as the workspace it left held it.
    pub(super) root: Node,
    /// The tree ids of the workspaces it left and reached.
    pub(super) from: i64,
    pub(super) to: i64,
    /// Its place in the `floating_nodes` and `focus` of the workspace it left.
    floating_index: usize,
    focus_index: usize,
    /// Which of the transaction's workspace focus events the same refresh
    /// produced, if it produced one.
    pub(super) focus_event: Option<usize>,
}

fn is_focus_event(event: &Event) -> bool {
    matches!(event, Event::WorkspaceFocusChanged { .. })
}

impl WorkspaceEventTransaction {
    /// Record the sticky roots that changed workspace between two refreshes.
    /// `events` are the workspace events of the second one, not yet sent.
    pub(in super::super) fn record_sticky_moves(
        &mut self,
        previous: &TreeIndex,
        current: &TreeIndex,
        events: &[Event],
    ) {
        let focus_event = events.iter().any(is_focus_event).then(|| {
            self.events
                .iter()
                .filter(|event| is_focus_event(event))
                .count()
        });
        let mut moves = current
            .sticky_roots()
            .filter_map(|root| {
                let to = current.parent(root.id)?.id;
                let from = previous.parent(root.id)?;
                let floating_index = from
                    .floating_nodes
                    .iter()
                    .position(|node| node.id == root.id)?;
                (from.id != to).then(|| StickyMove {
                    root: from.floating_nodes[floating_index].clone(),
                    from: from.id,
                    to,
                    floating_index,
                    focus_index: from
                        .focus
                        .iter()
                        .position(|id| *id == root.id)
                        .unwrap_or(from.focus.len()),
                    focus_event,
                })
            })
            .collect::<Vec<_>>();
        moves.sort_by_key(|moved| (moved.from, moved.floating_index));
        self.sticky_moves.extend(moves);
    }
}

/// Take the `moved` roots off `workspace`.
pub(super) fn remove(workspace: &mut Node, moved: &[&StickyMove]) {
    let is_moved = |id: i64| moved.iter().any(|moved| moved.root.id == id);
    workspace.floating_nodes.retain(|node| !is_moved(node.id));
    workspace.focus.retain(|id| !is_moved(*id));
}

/// Put the `moved` roots back on the `workspace` they left, each in its old
/// place among the floaters and the focus history.
pub(super) fn restore(workspace: &mut Node, moved: &[&StickyMove]) {
    remove(workspace, moved);
    for moved in moved {
        let mut root = moved.root.clone();
        clear_workspace_focus(&mut root, false);
        let index = moved.floating_index.min(workspace.floating_nodes.len());
        workspace.floating_nodes.insert(index, root);
    }
    let mut by_focus = moved.to_vec();
    by_focus.sort_by_key(|moved| moved.focus_index);
    for moved in by_focus {
        let index = moved.focus_index.min(workspace.focus.len());
        workspace.focus.insert(index, moved.root.id);
    }
}
