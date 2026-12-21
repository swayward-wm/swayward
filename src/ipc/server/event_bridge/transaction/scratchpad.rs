//! The scratchpad pass: sway's order and snapshots for a show or a hide.

use std::collections::HashMap;

use super::*;

/// The window changes a scratchpad show or hide emits, in the order sway
/// emits them.
fn is_scratchpad_change(event: &Event) -> bool {
    matches!(event, Event::SwayWindowChanged { change, .. }
        if matches!(change.as_str(), "floating" | "move" | "focus"))
}

/// Put the window events of a scratchpad `order` back in sway's order, and
/// give each one the snapshot sway's mutation site carried.
pub(super) fn restore_order(events: &mut [Event], order: ScratchpadEventOrder) {
    let snapshots = Snapshots::collect(events);
    let mut reordered = reordered(events, order).into_iter();
    for slot in events.iter_mut() {
        if !is_scratchpad_change(slot) {
            continue;
        }
        let Some(mut event) = reordered.next() else {
            break;
        };
        if let Event::SwayWindowChanged { change, container } = &mut event {
            if let Some(node) = container_node(container) {
                set_container_node(container, &snapshots.restore(node, change, order));
            }
        }
        *slot = event;
    }
}

/// The scratchpad events of `events`, sorted into sway's order: a hide emits
/// the container's `floating` change first, a show its `focus` change.
fn reordered(events: &[Event], order: ScratchpadEventOrder) -> Vec<Event> {
    let mut reordered = events
        .iter()
        .filter(|event| is_scratchpad_change(event))
        .cloned()
        .collect::<Vec<_>>();
    reordered.sort_by_key(|event| match (&order, event) {
        (ScratchpadEventOrder::Hide, Event::SwayWindowChanged { change, .. })
            if change == "floating" =>
        {
            0
        }
        (ScratchpadEventOrder::Show, Event::SwayWindowChanged { change, .. })
            if change == "focus" =>
        {
            0
        }
        _ => 1,
    });
    reordered
}

/// The visible and hidden snapshot of each container the transaction moved.
///
/// They are paired by container id: a criteria command can move several
/// independent windows in one transaction, and taking the first snapshot made
/// every event describe one window.
struct Snapshots {
    visible: HashMap<i64, swayward_ipc::Node>,
    hidden: HashMap<i64, swayward_ipc::Node>,
}

impl Snapshots {
    fn collect(events: &[Event]) -> Self {
        let mut snapshots = Self {
            visible: HashMap::new(),
            hidden: HashMap::new(),
        };
        for event in events.iter().filter(|event| is_scratchpad_change(event)) {
            let Event::SwayWindowChanged { container, .. } = event else {
                continue;
            };
            let Some(node) = container_node(container) else {
                continue;
            };
            match node.scratchpad_state.as_deref() {
                Some("fresh") => {
                    snapshots.hidden.insert(node.id, node);
                }
                Some("none") => {
                    snapshots.visible.insert(node.id, node);
                }
                _ => {}
            }
        }
        snapshots
    }

    /// The snapshot sway's mutation site carried for this change: a hide's
    /// `floating` describes the container still visible and focused, and its
    /// `move` the hidden one it has become.
    fn restore(
        &self,
        node: swayward_ipc::Node,
        change: &str,
        order: ScratchpadEventOrder,
    ) -> swayward_ipc::Node {
        let mut node = node;
        match order {
            ScratchpadEventOrder::Hide if change == "floating" => {
                if let Some(snapshot) = self.visible.get(&node.id) {
                    node = snapshot.clone();
                }
                node.scratchpad_state = Some("none".into());
                node.focused = true;
                set_visible(&mut node, true);
            }
            ScratchpadEventOrder::Hide if change == "move" => {
                if let Some(snapshot) = self.hidden.get(&node.id) {
                    node = snapshot.clone();
                }
                node.focused = false;
                set_visible(&mut node, false);
            }
            _ => {}
        }
        node
    }
}
