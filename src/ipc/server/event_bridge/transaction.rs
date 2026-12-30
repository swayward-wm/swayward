//! The operation-local event transaction.
//!
//! Sway emits its workspace and window events from the tree mutation sites a
//! command walks, so the events arrive in mutation order and each one carries
//! the tree as it stood there. Swayward diffs the tree once the command has
//! settled, so a transaction holds the events a command produced and replays
//! them in sway's order and shape before they reach a subscriber.
//!
//! One pass per concern, over the same event list, in the order sway's
//! mutation sites would have produced their effects:
//!
//! 1. [`scratchpad`] puts a scratchpad show or hide back in sway's order and restores the snapshot
//!    each of its events carried there.
//! 2. [`ordering`] restores the mutation order of the adjacent pairs the diff can discover the
//!    wrong way round, and parks a suppressed move's output change behind the last `empty`.
//! 3. [`sticky`] knows which sticky floating roots each refresh moved between workspaces, which the
//!    workspace events then describe themselves against.
//! 4. [`settle`] rewrites each surviving event against the settled tree and drops the ones sway
//!    never emits.

use super::*;

mod ordering;
mod scratchpad;
mod settle;
mod sticky;

pub(super) use sticky::StickyMove;

#[cfg(test)]
thread_local! {
    /// How many outer commits on this thread described the settled tree.
    static SETTLED_TREE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn settled_tree_builds() -> usize {
    SETTLED_TREE_BUILDS.with(std::cell::Cell::get)
}

impl State {
    pub(crate) fn ipc_begin_workspace_transaction(&mut self) {
        let Some(server) = &self.swayward.ipc_server else {
            return;
        };
        server
            .workspace_event_depth
            .set(server.workspace_event_depth.get().saturating_add(1));
        if server.has_event_streams() && server.workspace_events.borrow().is_none() {
            *server.workspace_events.borrow_mut() = Some(WorkspaceEventTransaction::default());
        }
    }

    pub(crate) fn ipc_order_scratchpad_events(&mut self, order: ScratchpadEventOrder) {
        let Some(server) = &self.swayward.ipc_server else {
            return;
        };
        if let Some(transaction) = server.workspace_events.borrow_mut().as_mut() {
            transaction.scratchpad = Some(order);
        }
    }

    pub(crate) fn ipc_suppress_workspace_moves(&mut self) {
        let Some(server) = &self.swayward.ipc_server else {
            return;
        };
        if let Some(transaction) = server.workspace_events.borrow_mut().as_mut() {
            transaction.suppress_workspace_moves = true;
        }
    }

    pub(crate) fn ipc_commit_workspace_transaction(&mut self) {
        let Some(server) = &self.swayward.ipc_server else {
            return;
        };
        let depth = server.workspace_event_depth.get().saturating_sub(1);
        server.workspace_event_depth.set(depth);
        if depth > 0 {
            return;
        }
        let Some(transaction) = server.workspace_events.borrow_mut().take() else {
            return;
        };
        let mut events = transaction.events;
        if let Some(order) = transaction.scratchpad {
            scratchpad::restore_order(&mut events, order);
        }
        ordering::restore_mutation_order(&mut events);

        // Only a workspace focus change reads the settled tree, so a command
        // that stays on its workspace does not describe it. The layout has
        // not changed since the command settled: the passes above only
        // reorder events.
        let settled_tree = events
            .iter()
            .any(|event| matches!(event, Event::WorkspaceFocusChanged { .. }))
            .then(|| {
                #[cfg(test)]
                SETTLED_TREE_BUILDS.with(|builds| builds.set(builds.get() + 1));
                crate::ipc::tree::describe_tree(
                    &self.swayward.layout,
                    &self.swayward.global_space,
                    &self.swayward.marks_by_window,
                    &self.swayward.marks_by_container,
                )
            });
        let settled = settled_tree.as_ref().map(TreeIndex::new);

        let settle = settle::Settle {
            has_workspace_move: events
                .iter()
                .any(|event| matches!(event, Event::WorkspaceMoved { .. })),
            sticky_moves: &transaction.sticky_moves,
            suppress_workspace_moves: transaction.suppress_workspace_moves,
            settled: settled.as_ref(),
        };
        if settle.suppress_workspace_moves {
            ordering::defer_output_change(&mut events);
        }

        for event in settle.run(events) {
            server.send_event_now(event);
        }
    }
}
