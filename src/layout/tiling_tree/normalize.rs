use super::*;

impl<W: LayoutElement> TilingTree<W> {
    pub(super) fn reap_empty_from(&mut self, mut id: NodeId) {
        loop {
            let (parent, empty) = match self.nodes.get(&id) {
                Some(Node {
                    parent,
                    value: TreeNode::Split { children, .. },
                }) => (*parent, children.is_empty()),
                _ => return,
            };
            if id == self.root || !empty {
                return;
            }
            let Some(parent) = parent else { return };
            let refocus = self.focus == Some(id);
            if refocus {
                self.set_focus_id(Some(parent));
            }
            self.remove_node(id);
            self.remove_child(parent, id);
            if refocus {
                self.focus_view_after_reap(parent);
            }
            self.raise_view_after_reap(parent);
            id = parent;
        }
    }

    /// Destroying the focused container moves focus to the most recent view under its
    /// parent, walking up to the workspace when none is left there
    /// (`handle_seat_node_destroy`, sway/input/seat.c:263-315). The seat refuses a view a
    /// fullscreen container hides (sway/input/seat.c:1148-1151), so then focus stays put.
    fn focus_view_after_reap(&mut self, parent: NodeId) {
        let Some(view) = self.recent_view_from(parent) else {
            return;
        };
        if self
            .fullscreen_node()
            .is_some_and(|fullscreen| !self.contains_node(fullscreen, view))
        {
            return;
        }
        self.set_focus_id(Some(view));
    }

    /// The most recent view under `parent`, else under each ancestor in turn.
    fn recent_view_from(&self, mut parent: NodeId) -> Option<NodeId> {
        loop {
            if let Some(view) = self.focus_history.iter().copied().find(|candidate| {
                self.tile(*candidate).is_some() && self.contains_node(parent, *candidate)
            }) {
                return Some(view);
            }
            parent = self.nodes.get(&parent).and_then(|node| node.parent)?;
        }
    }

    /// Sway's seat-node destroy handler raises the most recent view under the reaped
    /// container's parent into the focus stack below the current focus
    /// (`handle_seat_node_destroy`, sway/input/seat.c:273-323).
    fn raise_view_after_reap(&mut self, parent: NodeId) {
        let Some(view) = self.recent_view_from(parent) else {
            return;
        };
        if Some(view) == self.focus {
            return;
        }
        self.focus_history.retain(|candidate| *candidate != view);
        let index = usize::from(
            self.focus
                .is_some_and(|focus| self.focus_history.first() == Some(&focus)),
        );
        self.focus_history
            .insert(index.min(self.focus_history.len()), view);
    }

    pub(super) fn collapse_from(&mut self, mut id: NodeId) {
        loop {
            let (parent, only_child, empty) = match self.nodes.get(&id) {
                Some(Node {
                    parent,
                    value: TreeNode::Split { children, .. },
                }) => (*parent, children.first().copied(), children.is_empty()),
                _ => return,
            };
            if id == self.root {
                return;
            }
            let Some(parent) = parent else { return };
            if empty {
                if self.focus == Some(id) {
                    self.set_focus_id(Some(parent));
                }
                self.remove_node(id);
                self.remove_child(parent, id);
                id = parent;
                continue;
            }
            let Some(child) = only_child.filter(|_| self.split_len(id) == Some(1)) else {
                return;
            };
            if self
                .split_children_mut(parent)
                .and_then(|children| children.replace(id, child))
                .is_none()
            {
                return;
            }
            self.nodes
                .get_mut(&child)
                .expect("invariant: a split's only child is present in the arena")
                .parent = Some(parent);
            if let Some(fullscreen) = self.pending_modes.get(&id).and_then(|mode| mode.fullscreen) {
                self.set_pending_fullscreen(child, Some(fullscreen));
            }
            if self.focus == Some(id) {
                self.set_focus_id(Some(child));
            }
            self.remove_node(id);
            id = parent;
        }
    }

    /// Squashes every redundant split pair. A pair that holds the fullscreen mode directly below
    /// the workspace stays: squashing it would leave the mode on the workspace root, which sway
    /// has no container for.
    pub(super) fn compact_tree(&mut self) {
        loop {
            let squashable = self.iter_depth_first().find_map(|(id, _)| {
                let child = self.squashable_child(id)?;
                let holds_root_fullscreen = self.parent_of_node(id) == Some(self.root)
                    && [id, child]
                        .into_iter()
                        .any(|id| self.fullscreen_mode(id).is_some());
                (!holds_root_fullscreen).then_some(id)
            });
            let Some(id) = squashable else { return };
            self.squash(id);
        }
    }

    pub(super) fn squashable_child(&self, id: NodeId) -> Option<NodeId> {
        let TreeNode::Split { children, .. } = &self.nodes.get(&id)?.value else {
            return None;
        };
        let [child] = children.as_slice() else {
            return None;
        };
        self.is_squashable(id, *child).then_some(*child)
    }

    /// A split holding a single split child of the perpendicular orientation, whose own parent
    /// runs parallel to that child, is redundant and squashed (`container_is_squashable`,
    /// sway/tree/container.c:1670-1677).
    pub(super) fn is_squashable(&self, id: NodeId, child: NodeId) -> bool {
        let Some(parent) = self.nodes.get(&id).and_then(|node| node.parent) else {
            return false;
        };
        if self.resident_root && parent == self.root {
            return false;
        }
        let Some(TreeNode::Split {
            layout: parent_layout,
            ..
        }) = self.nodes.get(&parent).map(|node| &node.value)
        else {
            return false;
        };
        let Some(TreeNode::Split {
            layout, children, ..
        }) = self.nodes.get(&id).map(|node| &node.value)
        else {
            return false;
        };
        let Some(TreeNode::Split {
            layout: child_layout,
            ..
        }) = self.nodes.get(&child).map(|node| &node.value)
        else {
            return false;
        };
        children.len() == 1
            && matches!(layout, Layout::SplitH | Layout::SplitV)
            && matches!(child_layout, Layout::SplitH | Layout::SplitV)
            && !Self::layouts_parallel(*layout, *child_layout)
            && Self::layouts_parallel(*parent_layout, *child_layout)
    }

    /// Tabbed lays out like SplitH and stacked like SplitV for sway's parallelism tests
    /// (`is_parallel`, sway/tree/container.c:1656-1668).
    pub(super) fn layouts_parallel(first: Layout, second: Layout) -> bool {
        matches!(
            (first, second),
            (
                Layout::SplitH | Layout::Tabbed,
                Layout::SplitH | Layout::Tabbed
            ) | (
                Layout::SplitV | Layout::Stacked,
                Layout::SplitV | Layout::Stacked
            )
        )
    }

    pub(super) fn squash(&mut self, id: NodeId) {
        let Some(parent) = self.nodes.get(&id).and_then(|node| node.parent) else {
            return;
        };
        let Some(child) = self.squashable_child(id) else {
            return;
        };
        let Some(grandchildren) = self.split_children(child).cloned() else {
            return;
        };
        if self
            .split_children_mut(parent)
            .and_then(|children| children.adopt(id, &grandchildren, false))
            .is_none()
        {
            return;
        }
        for grandchild in &grandchildren {
            self.nodes
                .get_mut(grandchild)
                .expect("invariant: every squashed grandchild is present in the arena")
                .parent = Some(parent);
        }
        let replacement = grandchildren.first().copied().unwrap_or(parent);
        if let Some(fullscreen) = [id, child]
            .into_iter()
            .find_map(|id| self.pending_modes.get(&id).and_then(|mode| mode.fullscreen))
        {
            self.set_pending_fullscreen(parent, Some(fullscreen));
        }
        if self.focus == Some(id) || self.focus == Some(child) {
            self.set_focus_id(Some(replacement));
        }
        self.remove_node(id);
        self.remove_node(child);
    }

    /// Sway's `workspace_squash`, run only by directional moves
    /// (sway/commands/move.c:137,150,412; sway/tree/workspace.c:1124-1129).
    /// Unlike `compact_tree` it makes one top-down pass, reinserts a
    /// squashed pair's grandchildren in reverse because each is inserted at
    /// the same index, and gives each grandchild its own fraction rather
    /// than a share of the removed pair's (`container_squash`,
    /// sway/tree/container.c:1686-1716; `apply_horiz_layout` normalizes the
    /// fractions, sway/tree/arrange.c).
    ///
    /// `fresh` is a node whose fraction sway zeroed, so the next arrange gives
    /// it the average of its siblings' (`apply_horiz_layout`,
    /// sway/tree/arrange.c).
    pub(super) fn squash_for_move(&mut self, fresh: Option<NodeId>) {
        let mut index = 0;
        while let Some(child) = self.child_at(self.root, index) {
            index = index.saturating_add_signed(self.squash_for_move_from(child));
            index += 1;
        }
        let Some((fresh, parent)) =
            fresh.and_then(|fresh| Some((fresh, self.nodes.get(&fresh)?.parent?)))
        else {
            return;
        };
        if let Some(children) = self.split_children_mut(parent) {
            if children.len() > 1 {
                children.share_as_fresh(&[fresh]);
            }
        }
    }

    fn squash_for_move_from(&mut self, id: NodeId) -> isize {
        let Some(len) = self.split_len(id) else {
            return 0;
        };
        let squash = (len == 1)
            .then(|| self.squashable_child(id))
            .flatten()
            .zip(self.nodes.get(&id).and_then(|node| node.parent));
        let Some((child, parent)) = squash else {
            let mut index = 0;
            while let Some(grandchild) = self.child_at(id, index) {
                index = index.saturating_add_signed(self.squash_for_move_from(grandchild));
                index += 1;
            }
            return 0;
        };
        let Some(moved) = self.split_children(child).cloned() else {
            return 0;
        };
        if self
            .split_children_mut(parent)
            .and_then(|children| children.adopt(id, &moved, true))
            .is_none()
        {
            return 0;
        }
        for grandchild in &moved {
            self.nodes
                .get_mut(grandchild)
                .expect("invariant: every squashed grandchild is present in the arena")
                .parent = Some(parent);
        }
        if self.focus == Some(id) || self.focus == Some(child) {
            self.set_focus_id(Some(moved.last().copied().unwrap_or(parent)));
        }
        self.remove_node(id);
        self.remove_node(child);
        moved.len() as isize - 1
    }
}
