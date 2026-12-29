use super::*;

impl<W: LayoutElement> TilingTree<W> {
    pub fn detach_subtree_for_swap(
        &mut self,
        id: NodeId,
    ) -> Option<(DetachedSubtree<W>, DetachedSlot)> {
        if id == self.root {
            return None;
        }
        let parent = self.nodes.get(&id)?.parent?;
        let index = self.child_index(parent, id)?;
        let percent = *self.split_children(parent)?.percents().get(index)?;
        let focus_rank = self
            .focus_history
            .iter()
            .position(|candidate| self.contains_node(id, *candidate))
            .unwrap_or(self.focus_history.len());
        let focused = self
            .focus
            .is_some_and(|focus| self.contains_node(id, focus));
        // The swapped-in container takes the fullscreen mode at this slot
        // (`container_swap`, sway/tree/container.c:1884-1889), and the swap's
        // arranges reach only it (sway/commands/swap.c:93-104,
        // sway/tree/arrange.c:310-316), so views hidden under fullscreen here
        // stay as they were.
        let hidden = (self.fullscreen_node() == Some(id)).then(|| {
            (
                self.mapped_under_fullscreen.clone(),
                self.moved_under_fullscreen.clone(),
            )
        });
        let (subtree, _) = self.detach_subtree(id)?;
        if let Some((mut mapped, mut moved)) = hidden {
            mapped.retain(|node| self.nodes.contains_key(node));
            moved.retain(|node, _| self.nodes.contains_key(node));
            self.mapped_under_fullscreen = mapped;
            self.moved_under_fullscreen = moved;
        }
        Some((
            subtree,
            DetachedSlot {
                parent,
                index,
                percent,
                focus_rank,
                focused,
            },
        ))
    }

    pub fn attach_subtree_for_swap(
        &mut self,
        subtree: DetachedSubtree<W>,
        slot: DetachedSlot,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        if !matches!(
            self.nodes.get(&slot.parent).map(|node| &node.value),
            Some(TreeNode::Split { .. })
        ) {
            debug_assert!(false, "detached swap slot parent must remain a split");
            return self.attach_subtree_at(subtree, None);
        }
        let mut remapped = Vec::new();
        let id = self.insert_detached_node(subtree.node, None, &mut remapped);
        self.split_children_mut(slot.parent)
            .expect("invariant: the validated swap slot parent remains a split")
            .insert_at_share(slot.index, id, slot.percent);
        self.nodes
            .get_mut(&id)
            .expect("invariant: a freshly inserted detached node remains in the arena")
            .parent = Some(slot.parent);
        let arrived = remap_focus_history(subtree.focus_history, &remapped);
        self.reinsert_focus_history(&arrived, slot.focus_rank);
        if !slot.focused {
            // Sway's focus stack is seat-wide, so a swapped-in view keeps its own place on it
            // rather than the departing container's: a view focused more recently than the
            // tabs beside it becomes the visible tab (`swap_places`, sway/tree/container.c:
            // 1717-1763; `view_is_visible`, sway/tree/view.c:1180-1193).
            for leaf in arrived.into_iter().rev() {
                self.rank_arrived_leaf_by_focus_timestamp(leaf);
            }
        }
        if slot.focused || self.focus.is_none() {
            self.set_focus_id(self.focused_leaf_in(id));
        }
        self.focus_swapped_fullscreen([id, id]);
        self.request_window_sizes();
        (id, remapped)
    }

    pub fn detach_subtree(&mut self, id: NodeId) -> Option<(DetachedSubtree<W>, Option<NodeId>)> {
        if !self.nodes.contains_key(&id) {
            return None;
        }
        self.interactive_resize = None;
        let root_focused = self.focus == Some(id);
        let leaves: HashSet<_> = self.leaf_ids_in(id).collect();
        let focus_history = self
            .focus_history
            .iter()
            .filter(|candidate| leaves.contains(candidate))
            .copied()
            .collect();
        let parent = if id == self.root {
            None
        } else {
            let parent = self.detach_subtree_only(id)?;
            Some(parent)
        };
        let moved_fullscreen = self.fullscreen_node() == Some(id);
        let node = if id == self.root {
            self.take_root_as_detached()?
        } else {
            self.take_detached_node(id)?
        };
        self.fullscreen_tile_slot = false;
        if moved_fullscreen {
            self.fullscreen_pending_box = None;
            self.clear_fullscreen_exclusions();
            self.stale_fullscreen_rects.clear();
            self.wrapper_arranged_boxes.clear();
            self.fullscreen_rearranged = false;
        }
        self.focus = self.focused_leaf_in(self.root);
        self.request_window_sizes();
        Some((
            DetachedSubtree {
                node,
                focus_history,
                root_focused,
                wrapped_workspace: id == self.root,
            },
            parent,
        ))
    }

    /// Detaches the root's contents as a new split, leaving an empty root behind.
    fn take_root_as_detached(&mut self) -> Option<DetachedNode<W>> {
        let id = self.root;
        // `workspace_wrap_children` gives the new container a copy of the
        // workspace layout and leaves `ws->layout` alone, so the emptied
        // workspace keeps reporting it (sway/tree/workspace.c:898-910).
        let root_layout = self.split_layout(id)?;
        let TreeNode::Split {
            layout,
            children,
            meta,
        } = std::mem::replace(
            &mut self.nodes.get_mut(&id)?.value,
            TreeNode::Split {
                layout: root_layout,
                children: SplitChildren::default(),
                meta: SplitMeta::default(),
            },
        )
        else {
            return None;
        };
        self.empty_representation_layout = Some(root_layout);
        let children = children
            .try_map(|child| self.take_detached_node(child).ok_or(()))
            .ok()?;
        // The emptied root stays behind with its ID, like sway's workspace
        // keeping its identity while `workspace_wrap_children` creates a new
        // container (`sway/tree/workspace.c:898-910`). Handing the root's ID
        // to the detached split would leave the ID live in both trees.
        Some(DetachedNode::Split(DetachedSplit {
            old_id: NodeId(NODE_ID_COUNTER.next()),
            layout,
            children,
            meta,
            pending_mode: self.pending_modes.remove(&id),
        }))
    }

    pub fn attach_subtree(
        &mut self,
        subtree: DetachedSubtree<W>,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let target = self.focus;
        self.attach_subtree_at(subtree, target)
    }

    pub fn attach_subtree_at(
        &mut self,
        subtree: DetachedSubtree<W>,
        target: Option<NodeId>,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        self.attach_subtree_with(subtree, target, true)
    }

    /// Attaches a container a directional move brought from another output.
    /// `container_move_to_workspace_from_direction` inserts the container
    /// itself, never unwrapping it into an empty workspace
    /// (sway/commands/move.c:168-196), and places it by edge or beside the
    /// focus-inactive container.
    pub fn attach_subtree_from_direction(
        &mut self,
        subtree: DetachedSubtree<W>,
        direction: Direction,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let (id, remapped) = self.attach_subtree_with(subtree, None, false);
        self.place_node_from_direction(id, direction);
        (id, remapped)
    }

    /// [`Self::attach_subtree_from_direction`] for a workspace-fullscreen
    /// container, which `workspace_add_tiling` appends to the workspace
    /// (sway/commands/move.c:198-231).
    pub fn attach_subtree_at_workspace_end(
        &mut self,
        subtree: DetachedSubtree<W>,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        self.attach_subtree_with(subtree, None, false)
    }

    /// Attaches a subtree without unwrapping it into an empty root: sway
    /// unwraps only into a workspace that `workspace_is_empty`, which a
    /// non-sticky floater rules out (sway/commands/move.c:221-230,
    /// sway/tree/workspace.c:752-764).
    pub fn attach_subtree_at_wrapped(
        &mut self,
        subtree: DetachedSubtree<W>,
        target: Option<NodeId>,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        self.attach_subtree_with(subtree, target, false)
    }

    /// Attaches a floating group that is returning to tiling. Sway adds the group container
    /// itself with `workspace_add_tiling`, keeping it as a split even on an empty workspace
    /// (`container_set_floating`, sway/tree/container.c:976-1003), rather than unwrapping its
    /// children into the workspace as a workspace move does.
    pub fn attach_unfloated_subtree(
        &mut self,
        subtree: DetachedSubtree<W>,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let target = self.focus;
        self.attach_subtree_with(subtree, target, false)
    }

    fn attach_subtree_with(
        &mut self,
        subtree: DetachedSubtree<W>,
        target: Option<NodeId>,
        unwrap_into_empty_root: bool,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        if subtree.has_fullscreen() {
            if let Some(current) = self.fullscreen_node() {
                self.replace_fullscreen_state(current, None);
            }
        }
        let focus_history = subtree.focus_history;
        let wrapped_workspace = subtree.wrapped_workspace;
        let mut remapped = Vec::new();
        let node = match subtree.node {
            DetachedNode::Split(split) if self.is_empty() && unwrap_into_empty_root => {
                self.attach_split_to_empty_root(split, focus_history, &mut remapped);
                return (self.root, remapped);
            }
            node => node,
        };
        let height = node.height();
        let id = self.insert_detached_node(node, None, &mut remapped);
        let (parent, after) = self.attach_slot(target);
        // Placing a deep subtree under a deep target could exceed the depth
        // bound; the workspace root always has room, because the subtree came
        // from a tree that respected it.
        let (parent, after) = if self.fits_below(parent, height) {
            (parent, after)
        } else {
            (self.root, None)
        };
        self.unarranged_under_fullscreen.clear();
        self.insert_child(parent, id, after);
        // Attaching a container refreshes the workspace representation
        // (`workspace_insert_tiling_direct`, `container_add_child`,
        // sway/tree/workspace.c, sway/tree/container.c).
        self.has_had_tile = true;
        if self
            .fullscreen_node()
            .is_some_and(|fullscreen| self.contains_node(id, fullscreen))
        {
            self.fullscreen_arrived = true;
        }
        if wrapped_workspace {
            self.ipc_stale_nodes.insert(id);
        }
        self.restore_transferred_focus(focus_history, &remapped);
        if self.focus.is_none() {
            self.set_focus_id(self.focused_leaf_in(id));
        }
        self.request_window_sizes();
        (id, remapped)
    }

    /// Where an attached subtree goes: after a target leaf, inside a target split, else at the
    /// end of the root.
    fn attach_slot(&self, target: Option<NodeId>) -> (NodeId, Option<NodeId>) {
        match target.and_then(|target| self.nodes.get(&target).map(|node| (target, node))) {
            Some((
                target,
                Node {
                    parent: Some(parent),
                    value: TreeNode::Leaf { .. },
                },
            )) => (*parent, Some(target)),
            Some((
                target,
                Node {
                    value: TreeNode::Split { .. },
                    ..
                },
            )) => (target, None),
            _ => (self.root, None),
        }
    }

    fn attach_split_to_empty_root(
        &mut self,
        split: DetachedSplit<W>,
        focus_history: Vec<NodeId>,
        remapped: &mut Vec<(NodeId, NodeId)>,
    ) {
        let DetachedSplit {
            old_id,
            layout,
            children,
            meta: detached_meta,
            pending_mode: _,
        } = split;
        if old_id != self.root {
            remapped.push((old_id, self.root));
        }
        let Some(TreeNode::Split {
            layout: root_layout,
            meta,
            ..
        }) = self.nodes.get_mut(&self.root).map(|node| &mut node.value)
        else {
            unreachable!();
        };
        *root_layout = layout;
        // The root keeps any metadata the detached split does not set.
        if detached_meta.previous_layout.is_some() {
            meta.previous_layout = detached_meta.previous_layout;
        }
        if detached_meta.title_format.is_some() {
            meta.title_format = detached_meta.title_format;
        }
        meta.sticky |= detached_meta.sticky;
        // The split's children are unwrapped into the workspace and the split itself is gone,
        // its fullscreen mode with it (sway/commands/move.c:221-230): a workspace root is never
        // fullscreen. No other mode applies to a split.
        let attached = self.insert_detached_children(children, self.root, remapped);
        *self
            .split_children_mut(self.root)
            .expect("invariant: the root is a split") = attached;
        self.has_had_tile = true;
        self.restore_transferred_focus(focus_history, remapped);
        self.request_window_sizes();
    }

    pub(super) fn restore_transferred_focus(
        &mut self,
        history: Vec<NodeId>,
        remapped: &[(NodeId, NodeId)],
    ) {
        let history = remap_focus_history(history, remapped);
        self.reinsert_focus_history(&history, usize::from(self.focus.is_some()));
        if self.focus.is_none() {
            self.set_focus_id(self.focused_leaf_in(self.root));
        }
    }

    pub fn finish_subtree_detach(&mut self, old_parent: Option<NodeId>) {
        // Sway refocuses the most recent focus entry under the old parent before reaping it,
        // falling back to the workspace (sway/commands/move.c:598-608).
        // The subtree is already detached, so nothing under the old parent needs excluding.
        let target = old_parent.and_then(|_| self.transfer_focus_target(None, old_parent));
        if let Some(parent) = old_parent {
            self.reap_empty_from(parent);
        }
        self.compact_tree();
        if !self.resolve_transfer_focus(target) {
            self.focus = self.focused_leaf_in(self.root);
        }
        self.request_window_sizes();
    }

    pub(super) fn take_detached_node(&mut self, id: NodeId) -> Option<DetachedNode<W>> {
        let pending_mode = self.pending_modes.get(&id).copied();
        let mapped_under_fullscreen = self.mapped_under_fullscreen.contains(&id);
        let node = self.remove_node(id)?;
        match node.value {
            TreeNode::Split {
                layout,
                children,
                meta,
            } => Some(DetachedNode::Split(DetachedSplit {
                old_id: id,
                layout,
                children: children
                    .try_map(|child| self.take_detached_node(child).ok_or(()))
                    .ok()?,
                meta,
                pending_mode,
            })),
            TreeNode::Leaf { tile } => Some(DetachedNode::Leaf {
                old_id: id,
                tile,
                pending_mode,
                mapped_under_fullscreen,
            }),
        }
    }

    pub(super) fn insert_detached_node(
        &mut self,
        node: DetachedNode<W>,
        parent: Option<NodeId>,
        remapped: &mut Vec<(NodeId, NodeId)>,
    ) -> NodeId {
        match node {
            DetachedNode::Split(split) => self.insert_detached_split(split, parent, remapped),
            DetachedNode::Leaf {
                old_id,
                mut tile,
                pending_mode,
                mapped_under_fullscreen,
            } => {
                tile.update_config(self.view_size, self.scale, self.options.clone());
                tile.set_sway_csd_floating(false);
                let id = self.insert_with_id(
                    old_id,
                    Node {
                        parent,
                        value: TreeNode::Leaf { tile },
                    },
                );
                if id != old_id {
                    remapped.push((old_id, id));
                }
                if let Some(mode) = pending_mode {
                    self.pending_modes.insert(id, mode);
                }
                if mapped_under_fullscreen {
                    self.mapped_under_fullscreen.insert(id);
                }
                id
            }
        }
    }

    fn insert_detached_split(
        &mut self,
        split: DetachedSplit<W>,
        parent: Option<NodeId>,
        remapped: &mut Vec<(NodeId, NodeId)>,
    ) -> NodeId {
        let DetachedSplit {
            old_id,
            layout,
            children,
            meta,
            pending_mode,
        } = split;
        let id = self.insert_with_id(
            old_id,
            Node {
                parent,
                value: TreeNode::Split {
                    layout,
                    children: SplitChildren::default(),
                    meta,
                },
            },
        );
        if id != old_id {
            remapped.push((old_id, id));
        }
        let attached = self.insert_detached_children(children, id, remapped);
        *self
            .split_children_mut(id)
            .expect("invariant: the freshly allocated split is still a split") = attached;
        if let Some(mode) = pending_mode {
            self.pending_modes.insert(id, mode);
        }
        id
    }

    fn insert_detached_children(
        &mut self,
        children: SplitChildren<DetachedNode<W>>,
        parent: NodeId,
        remapped: &mut Vec<(NodeId, NodeId)>,
    ) -> SplitChildren {
        let mut child_ids = HashMap::new();
        let mut children = children.map(|child| {
            let old = child.old_id();
            let id = self.insert_detached_node(child, Some(parent), remapped);
            if id != old {
                child_ids.insert(old, id);
            }
            id
        });
        children.remap_latent(|old| child_ids.get(&old).copied().unwrap_or(old));
        children
    }
}

/// Detached leaves keep their node IDs unless the receiving arena already owns
/// them. Translate conflicts once, not by searching for each window again.
fn remap_focus_history(mut history: Vec<NodeId>, remapped: &[(NodeId, NodeId)]) -> Vec<NodeId> {
    if !remapped.is_empty() {
        let ids: HashMap<_, _> = remapped.iter().copied().collect();
        for leaf in &mut history {
            if let Some(id) = ids.get(leaf) {
                *leaf = *id;
            }
        }
    }
    history
}
