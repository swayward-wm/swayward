//! The sticky pass: the floating root a sticky move belongs to.

use super::*;

/// Whether an event carries a sticky container.
pub(super) fn is_sticky(container: &serde_json::Value) -> bool {
    container["sticky"] == true
}

/// The floating root the transaction's sticky `move` belongs to: the moved
/// container itself when it is the root, otherwise its parent in the settled
/// tree. With no sticky move, the first sticky floating root the tree holds.
///
/// A workspace the sticky container visits describes itself with that root
/// below it, the way sway's workspace events do.
pub(super) fn root(
    events: &[Event],
    settled_tree: &swayward_ipc::Node,
    settled: &TreeIndex,
) -> Option<swayward_ipc::Node> {
    moved(events)
        .as_ref()
        .and_then(|container| {
            if container["type"] == "floating_con" {
                return container_node(container);
            }
            settled.parent(container["id"].as_i64()?).cloned()
        })
        .or_else(|| first_sticky_root(settled_tree).cloned())
}

/// The container of the transaction's sticky `move`, if it has one.
fn moved(events: &[Event]) -> Option<serde_json::Value> {
    events.iter().find_map(|event| match event {
        Event::SwayWindowChanged { change, container }
            if change == "move" && is_sticky(container) =>
        {
            Some(container.clone())
        }
        _ => None,
    })
}

/// The first sticky floating root below `node`.
fn first_sticky_root(node: &swayward_ipc::Node) -> Option<&swayward_ipc::Node> {
    (node.node_type == swayward_ipc::NodeType::FloatingCon && node.sticky)
        .then_some(node)
        .or_else(|| {
            node.nodes
                .iter()
                .chain(&node.floating_nodes)
                .find_map(first_sticky_root)
        })
}
