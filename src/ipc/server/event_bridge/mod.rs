use super::query_state::{clear_workspace_focus, describe_input, find_focused_node};
use super::*;

mod legacy;
mod transaction;
mod windows;
mod workspaces;

#[cfg(test)]
pub(crate) use transaction::settled_tree_builds;

/// A described node as a sway event carries it.
///
/// [`Event::SwayWindowChanged`] holds the serialised container, so a bridge
/// pass converts the one node it emits rather than the tree around it.
fn container_value(node: &swayward_ipc::Node) -> serde_json::Value {
    serde_json::to_value(node).unwrap_or_default()
}

/// The typed node a sway window event carries.
fn container_node(container: &serde_json::Value) -> Option<swayward_ipc::Node> {
    serde_json::from_value(container.clone()).ok()
}

/// Put `node` back into the event that carried it, leaving the event as it
/// stands if it cannot be serialised.
fn set_container_node(container: &mut serde_json::Value, node: &swayward_ipc::Node) {
    if let Ok(value) = serde_json::to_value(node) {
        *container = value;
    }
}

/// Set a view node's `visible`. Only a view reports one.
fn set_visible(node: &mut swayward_ipc::Node, visible: bool) {
    if let swayward_ipc::NodeProperties::View(view) = &mut node.properties {
        view.visible = visible;
    }
}

#[derive(Default)]
pub(super) struct WorkspaceEventTransaction {
    pub(super) events: Vec<Event>,
    pub(super) suppress_workspace_moves: bool,
    pub(super) scratchpad: Option<ScratchpadEventOrder>,
    sticky_moves: Vec<transaction::StickyMove>,
}

#[derive(Clone, Copy)]
pub(crate) enum ScratchpadEventOrder {
    Hide,
    Show,
}
