use super::*;

impl<W: LayoutElement> TilingTree<W> {
    pub(super) fn alloc(&mut self, node: Node<W>) -> NodeId {
        let id = NodeId(NODE_ID_COUNTER.next());
        self.nodes.insert(id, node);
        id
    }

    pub(super) fn insert_with_id(&mut self, old_id: NodeId, node: Node<W>) -> NodeId {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.nodes.entry(old_id) {
            entry.insert(node);
            old_id
        } else {
            self.alloc(node)
        }
    }

    pub(super) fn remove_node(&mut self, id: NodeId) -> Option<Node<W>> {
        let node = self.nodes.remove(&id)?;
        let was_fullscreen = self.fullscreen_mode(id).is_some();
        for (_, table) in side_tables!(self, &mut) {
            table.forget(id);
        }
        // Destroying the fullscreen container ends fullscreen
        // (`container_begin_destroy`, sway/tree/container.c:480-482), so the
        // next arrange lays out the views that were hidden under it.
        if was_fullscreen && self.fullscreen_node().is_none() {
            self.clear_fullscreen_exclusions();
        }
        // tab_active also names nodes in its values: a container's shown child.
        self.tab_active.retain(|_, active| *active != id);
        // So does last_entered_by: the leaf whose focus raised a container.
        self.last_entered_by.retain(|_, leaf| *leaf != id);
        Some(node)
    }

    pub(super) fn split_children_mut(&mut self, id: NodeId) -> Option<&mut SplitChildren> {
        match &mut self.nodes.get_mut(&id)?.value {
            TreeNode::Split { children, .. } => Some(children),
            TreeNode::Leaf { .. } => None,
        }
    }

    pub(super) fn split_children(&self, id: NodeId) -> Option<&SplitChildren> {
        match &self.nodes.get(&id)?.value {
            TreeNode::Split { children, .. } => Some(children),
            TreeNode::Leaf { .. } => None,
        }
    }

    pub(super) fn insert_child(&mut self, parent: NodeId, child: NodeId, after: Option<NodeId>) {
        let Some(children) = self.split_children(parent) else {
            return;
        };
        let index = after
            .and_then(|id| children.index(id))
            .map_or(children.len(), |index| index + 1);
        self.insert_child_at(parent, child, index);
    }

    pub(super) fn insert_child_at(&mut self, parent: NodeId, child: NodeId, index: usize) {
        if !self.nodes.contains_key(&child) {
            debug_assert!(false, "inserted child must be present in the arena");
            return;
        }
        if let Some(children) = self.split_children_mut(parent) {
            children.insert_fresh(index, child);
            self.nodes
                .get_mut(&child)
                .expect("invariant: the validated inserted child remains in the arena")
                .parent = Some(parent);
        }
    }

    pub(super) fn share_as_fresh(&mut self, parent: NodeId, fresh: &[NodeId]) {
        if let Some(children) = self.split_children_mut(parent) {
            children.share_as_fresh(fresh);
        }
    }

    pub(super) fn set_child_percent(&mut self, parent: NodeId, child: NodeId, percent: f64) {
        if let Some(children) = self.split_children_mut(parent) {
            children.set_percent(child, percent);
        }
    }

    pub(super) fn insert_existing_child(
        &mut self,
        parent: NodeId,
        child: NodeId,
        index: usize,
        split_share_of: NodeId,
    ) {
        if !self.nodes.contains_key(&child) {
            debug_assert!(false, "inserted child must be present in the arena");
            return;
        }
        if self
            .split_children_mut(parent)
            .is_some_and(|children| children.insert_halving(index, child, split_share_of))
        {
            self.nodes
                .get_mut(&child)
                .expect("invariant: the validated inserted child remains in the arena")
                .parent = Some(parent);
        }
    }

    pub(super) fn change_split_layout(&mut self, id: NodeId, layout: Layout) {
        if let Some(TreeNode::Split {
            layout: current,
            children,
            ..
        }) = self.nodes.get_mut(&id).map(|node| &mut node.value)
        {
            if matches!(*current, Layout::SplitH | Layout::SplitV) {
                children.remember_fraction_axis(*current);
            }
            *current = layout;
            children.sync_fraction_axis(layout);
        }
    }

    pub(super) fn remove_child(&mut self, parent: NodeId, child: NodeId) {
        if let Some(children) = self.split_children_mut(parent) {
            children.remove(child);
        }
    }

    pub(super) fn child_index(&self, parent: NodeId, child: NodeId) -> Option<usize> {
        self.split_children(parent)?.index(child)
    }

    pub(super) fn child_at(&self, parent: NodeId, index: usize) -> Option<NodeId> {
        self.split_children(parent)?.get(index).copied()
    }

    pub(super) fn split_len(&self, id: NodeId) -> Option<usize> {
        Some(self.split_children(id)?.len())
    }

    pub(super) fn detach_subtree_only(&mut self, id: NodeId) -> Option<NodeId> {
        let parent = self.nodes.get(&id).and_then(|node| node.parent)?;
        self.remove_child(parent, id);
        self.nodes.get_mut(&id)?.parent = None;
        Some(parent)
    }

    pub(super) fn root_children(&self) -> Option<&[NodeId]> {
        Some(self.split_children(self.root)?.as_slice())
    }

    pub(super) fn root_branch(&self, mut id: NodeId) -> Option<NodeId> {
        loop {
            let parent = self.nodes.get(&id)?.parent?;
            if parent == self.root {
                return Some(id);
            }
            id = parent;
        }
    }

    pub(super) fn tile(&self, id: NodeId) -> Option<&Tile<W>> {
        match &self.nodes.get(&id)?.value {
            TreeNode::Leaf { tile } => Some(tile),
            TreeNode::Split { .. } => None,
        }
    }

    pub(super) fn tile_mut(&mut self, id: NodeId) -> Option<&mut Tile<W>> {
        match &mut self.nodes.get_mut(&id)?.value {
            TreeNode::Leaf { tile } => Some(tile),
            TreeNode::Split { .. } => None,
        }
    }

    /// Tests membership without allocating a tree traversal stack.
    pub(in crate::layout) fn has_window(&self, window: &W::Id) -> bool {
        self.nodes.values().any(
            |node| matches!(&node.value, TreeNode::Leaf { tile } if tile.window().id() == window),
        )
    }

    pub(crate) fn node_for_window(&self, window: &W::Id) -> Option<NodeId> {
        self.leaf_for_window(window).map(|(id, _)| id)
    }

    pub(super) fn leaf_for_window(&self, window: &W::Id) -> Option<(NodeId, &Tile<W>)> {
        self.leaf_tiles_in(self.root)
            .find(|(_, tile)| tile.window().id() == window)
    }

    pub(in crate::layout) fn leaf_tiles_in(
        &self,
        id: NodeId,
    ) -> impl Iterator<Item = (NodeId, &Tile<W>)> {
        self.leaf_tiles_in_order(id, None)
    }

    pub(super) fn leaf_tiles_in_order(
        &self,
        root: NodeId,
        first: Option<NodeId>,
    ) -> impl Iterator<Item = (NodeId, &Tile<W>)> {
        self.depth_first_from::<false>(root, first)
            .filter_map(|(id, node)| match node {
                TreeNode::Leaf { tile } => Some((id, tile.as_ref())),
                TreeNode::Split { .. } => None,
            })
    }

    pub(super) fn leaf_ids_in(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.leaf_tiles_in(id).map(|(id, _)| id)
    }

    pub(super) fn first_leaf(&self) -> Option<NodeId> {
        self.first_leaf_in(self.root)
    }

    pub(super) fn first_leaf_in(&self, id: NodeId) -> Option<NodeId> {
        self.leaf_ids_in(id).next()
    }

    pub(super) fn last_leaf(&self) -> Option<NodeId> {
        self.depth_first_from::<true>(self.root, None)
            .find_map(|(id, node)| matches!(node, TreeNode::Leaf { .. }).then_some(id))
    }

    pub fn iter_depth_first(&self) -> impl Iterator<Item = (NodeId, &TreeNode<W>)> {
        self.depth_first_from::<false>(self.root, None)
    }

    // Store iterators over siblings rather than pushing every sibling ID, so
    // short-circuiting visits only a prefix and the stack is depth-bounded.
    fn depth_first_from<const REVERSE: bool>(
        &self,
        root: NodeId,
        first: Option<NodeId>,
    ) -> impl Iterator<Item = (NodeId, &TreeNode<W>)> {
        let first = first.filter(|id| *id != root);
        let mut roots = first.into_iter().chain(Some(root));
        let mut stack: Vec<std::slice::Iter<'_, NodeId>> = Vec::new();
        std::iter::from_fn(move || loop {
            let id = if stack.is_empty() {
                roots.next()?
            } else {
                let siblings = stack.last_mut()?;
                let next = if REVERSE {
                    siblings.next_back()
                } else {
                    siblings.next()
                };
                let Some(&id) = next else {
                    stack.pop();
                    continue;
                };
                // The priority subtree has already been visited in full.
                if first == Some(id) {
                    continue;
                }
                id
            };
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            if let TreeNode::Split { children, .. } = &node.value {
                if !children.is_empty() {
                    stack.push(children.iter());
                }
            }
            return Some((id, &node.value));
        })
    }

    pub fn contains_node(&self, ancestor: NodeId, mut id: NodeId) -> bool {
        loop {
            if id == ancestor {
                return true;
            }
            let Some(parent) = self.nodes.get(&id).and_then(|node| node.parent) else {
                return false;
            };
            id = parent;
        }
    }
}
