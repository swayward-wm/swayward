//! Flat views of one `GET_TREE` snapshot.
//!
//! The event bridge diffs the tree it last described against the live one,
//! and both diffs look up the same nodes once per window and once per
//! workspace. One walk builds the id and parent indexes they share, so a
//! refresh never re-walks, and never re-serialises, the tree.

use std::collections::HashMap;

use swayward_ipc::{Node, NodeType};

/// Every node of a tree by id, and the parent each one hangs from.
pub(super) struct TreeIndex<'a> {
    by_id: HashMap<i64, &'a Node>,
    parent_by_id: HashMap<i64, &'a Node>,
}

impl<'a> TreeIndex<'a> {
    pub(super) fn new(root: &'a Node) -> Self {
        let mut index = Self {
            by_id: HashMap::new(),
            parent_by_id: HashMap::new(),
        };
        index.insert(root);
        index
    }

    fn insert(&mut self, node: &'a Node) {
        self.by_id.insert(node.id, node);
        for child in node.nodes.iter().chain(&node.floating_nodes) {
            self.parent_by_id.insert(child.id, node);
            self.insert(child);
        }
    }

    /// The node with tree id `id`.
    pub(super) fn node(&self, id: i64) -> Option<&'a Node> {
        self.by_id.get(&id).copied()
    }

    /// The node holding `id` as a tiled or floating child.
    pub(super) fn parent(&self, id: i64) -> Option<&'a Node> {
        self.parent_by_id.get(&id).copied()
    }

    /// The sticky floating roots, in no particular order.
    pub(super) fn sticky_roots(&self) -> impl Iterator<Item = &'a Node> + '_ {
        self.by_id
            .values()
            .copied()
            .filter(|node| node.node_type == NodeType::FloatingCon && node.sticky)
    }

    /// The workspace node for the layout workspace `id`.
    pub(super) fn workspace(&self, id: u64) -> Option<&'a Node> {
        self.workspace_by_tree_id(crate::ipc::tree::workspace_id(id))
    }

    /// The workspace node with tree id `id`.
    pub(super) fn workspace_by_tree_id(&self, id: i64) -> Option<&'a Node> {
        self.node(id)
            .filter(|node| node.node_type == NodeType::Workspace)
    }
}

/// The node with tree id `id`, found by walking `root`.
///
/// For a single lookup against a tree no diff indexed, such as the baseline a
/// subscriber's `move` event reads.
pub(super) fn find_node(root: &Node, id: i64) -> Option<&Node> {
    if root.id == id {
        return Some(root);
    }
    root.nodes
        .iter()
        .chain(&root.floating_nodes)
        .find_map(|child| find_node(child, id))
}
