use super::*;

impl<W: LayoutElement> TilingTree<W> {
    pub fn focus(&self) -> Option<NodeId> {
        self.focus
    }

    /// Each container paired with the window whose focus last entered it.
    pub fn last_entered_windows(&self) -> impl Iterator<Item = (NodeId, &W::Id)> + '_ {
        self.last_entered_by
            .iter()
            .filter_map(|(node, leaf)| Some((*node, self.tile(*leaf)?.window().id())))
    }

    /// Each container a departing view raised, with that view's focus time.
    pub fn entered_by_departed(&self) -> impl Iterator<Item = (NodeId, std::time::Duration)> + '_ {
        self.entered_by_departed
            .iter()
            .map(|(node, stamp)| (*node, *stamp))
    }

    /// Each container whose seat-stack time a swap capped below an arrival's focus time, while
    /// no view inside it has been focused since.
    pub fn capped_entry_stamps(&self) -> impl Iterator<Item = (NodeId, std::time::Duration)> + '_ {
        self.capped_entry_stamps
            .iter()
            .filter(|(node, (_, arrival))| {
                self.leaf_tiles_in(**node).all(|(_, tile)| {
                    tile.window()
                        .focus_timestamp()
                        .is_none_or(|stamp| stamp <= *arrival)
                })
            })
            .map(|(node, (stamp, _))| (*node, *stamp))
    }

    /// Each split above `node` with the newest focus time of a view inside it: the time
    /// sway last raised the split, since focusing a view raises its ancestors
    /// (`seat_set_workspace_focus`, sway/input/seat.c:1178-1190).
    pub(crate) fn ancestor_entry_stamps(&self, node: NodeId) -> Vec<(NodeId, std::time::Duration)> {
        let mut stamps = Vec::new();
        let mut parent = self.nodes.get(&node).and_then(|node| node.parent);
        while let Some(ancestor) = parent.filter(|ancestor| *ancestor != self.root) {
            // A wrapper sway never raised stays at the tail of the stack, below every stamp.
            if self.ipc_stale_nodes.contains(&ancestor) {
                parent = self.nodes.get(&ancestor).and_then(|node| node.parent);
                continue;
            }
            let newest = self
                .leaf_tiles_in(ancestor)
                .filter_map(|(_, tile)| tile.window().focus_timestamp())
                .max();
            if let Some(stamp) = newest {
                stamps.push((ancestor, stamp));
            }
            parent = self.nodes.get(&ancestor).and_then(|node| node.parent);
        }
        stamps
    }

    /// As [`Self::ancestor_entry_stamps`], ignoring `node`'s own views: the times the splits
    /// above `node` had before it arrived among them.
    pub(crate) fn ancestor_entry_stamps_excluding(
        &self,
        node: NodeId,
    ) -> Vec<(NodeId, std::time::Duration)> {
        let moved: HashSet<_> = self.leaf_ids_in(node).collect();
        let mut stamps = Vec::new();
        let mut parent = self.nodes.get(&node).and_then(|node| node.parent);
        while let Some(ancestor) = parent.filter(|ancestor| *ancestor != self.root) {
            let newest = self
                .leaf_tiles_in(ancestor)
                .filter(|(leaf, _)| !moved.contains(leaf))
                .filter_map(|(_, tile)| tile.window().focus_timestamp())
                .max();
            if let Some(stamp) = newest {
                stamps.push((ancestor, stamp));
            }
            parent = self.nodes.get(&ancestor).and_then(|node| node.parent);
        }
        stamps
    }

    /// The ancestors of `node` sway never raised: wrappers still at the tail of its focus
    /// stack (`seat_node_from_node`, sway/input/seat.c:327-349).
    pub(crate) fn stale_ancestors(&self, node: NodeId) -> Vec<NodeId> {
        let mut stale = Vec::new();
        let mut parent = self.nodes.get(&node).and_then(|node| node.parent);
        while let Some(ancestor) = parent {
            if self.ipc_stale_nodes.contains(&ancestor) {
                stale.push(ancestor);
            }
            parent = self.nodes.get(&ancestor).and_then(|node| node.parent);
        }
        stale
    }

    /// Leaves `nodes` at the tail of the focus stack after a refocus that sway skips.
    pub(crate) fn keep_ipc_stale(&mut self, nodes: Vec<NodeId>) {
        self.ipc_stale_nodes.extend(
            nodes
                .into_iter()
                .filter(|node| self.nodes.contains_key(node)),
        );
    }

    /// Keeps each split in `stamps` at its own seat-stack time after `window` swapped into
    /// it without raising it. A split was raised just before the view inside it that was
    /// focused then (parents first, sway/input/seat.c:1178-1190), so it ranks just below
    /// that view.
    pub(crate) fn cap_entry_stamps_for_arrival(
        &mut self,
        window: &W::Id,
        stamps: Vec<(NodeId, std::time::Duration)>,
    ) {
        let Some(arrival) = self
            .leaf_for_window(window)
            .and_then(|(_, tile)| tile.window().focus_timestamp())
        else {
            return;
        };
        for (ancestor, stamp) in stamps {
            if arrival > stamp && self.nodes.contains_key(&ancestor) {
                let capped = stamp.saturating_sub(std::time::Duration::from_nanos(1));
                self.capped_entry_stamps.insert(ancestor, (capped, arrival));
            }
        }
    }

    /// Focus the container `parent` that a departing view focused at `stamp` raised.
    pub fn set_focus_raised_by_departed(
        &mut self,
        parent: NodeId,
        stamp: Option<std::time::Duration>,
    ) {
        if !self.nodes.contains_key(&parent) {
            return;
        }
        self.set_focus_id(Some(parent));
        if let Some(stamp) = stamp {
            let entry = self.entered_by_departed.entry(parent).or_insert(stamp);
            *entry = (*entry).max(stamp);
        }
    }

    /// Records that the focused split, and every split above it, held the seat focus at
    /// `stamp`. `seat_set_focus` on a split raises it and its parents but no view inside it
    /// (sway/input/seat.c:1178-1190), so the split ranks as recent as that.
    pub fn record_focused_split_entry(&mut self, stamp: std::time::Duration) {
        let Some(focus) = self
            .focus
            .filter(|focus| *focus != self.root && self.is_split(*focus))
        else {
            return;
        };
        let mut node = Some(focus);
        while let Some(id) = node.filter(|id| *id != self.root) {
            let entry = self.entered_by_departed.entry(id).or_insert(stamp);
            *entry = (*entry).max(stamp);
            node = self.nodes.get(&id).and_then(|node| node.parent);
        }
    }

    /// Keeps the seat-stack place of every container `window`'s focus last raised as the
    /// view leaves for the floating layer: leaving raises none of them, so each still ranks
    /// at that view's focus time (`container_set_floating`, sway/tree/container.c:951-975).
    pub fn remember_entries_of_departing(&mut self, window: &W::Id) {
        let Some(id) = self.node_for_window(window) else {
            return;
        };
        let Some(stamp) = self
            .tile(id)
            .and_then(|tile| tile.window().focus_timestamp())
        else {
            return;
        };
        let entered = self
            .last_entered_by
            .iter()
            .filter(|(_, leaf)| **leaf == id)
            .map(|(node, _)| *node)
            .collect::<Vec<_>>();
        for node in entered {
            let entry = self.entered_by_departed.entry(node).or_insert(stamp);
            *entry = (*entry).max(stamp);
        }
    }

    pub fn focus_rank_for_window(&self, window: &W::Id) -> Option<usize> {
        let node = self.node_for_window(window)?;
        self.focus_history
            .iter()
            .position(|candidate| *candidate == node)
    }

    pub(crate) fn parent_of_window(&self, window: &W::Id) -> Option<NodeId> {
        self.nodes.get(&self.node_for_window(window)?)?.parent
    }

    pub fn parent_of_node(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(&id)?.parent
    }

    /// Whether `window`'s parent, the workspace root included, is tabbed or
    /// stacked (`container_parent_layout`, sway/tree/container.c).
    pub fn window_parent_is_tabbed_or_stacked(&self, window: &W::Id) -> bool {
        self.parent_of_window(window)
            .and_then(|parent| self.split_layout(parent))
            .is_some_and(|layout| matches!(layout, Layout::Tabbed | Layout::Stacked))
    }

    pub fn non_root_parent_for_window(&self, window: &W::Id) -> Option<NodeId> {
        self.parent_of_window(window)
            .filter(|parent| *parent != self.root && self.split_len(*parent).is_some_and(|n| n > 1))
    }

    /// Whether floating `window` leaves no old parent: it sits at workspace
    /// level, or in a chain of singleton splits that `container_reap_empty`
    /// destroys up to the workspace. The seat-node destroy handler then only
    /// re-raises the current focus (sway/input/seat.c:273-320), so nothing
    /// else on the stack moves.
    pub fn float_leaves_workspace_level(&self, window: &W::Id) -> bool {
        let mut parent = self.parent_of_window(window);
        while let Some(id) = parent {
            if id == self.root {
                return true;
            }
            if self.split_len(id) != Some(1) {
                return false;
            }
            parent = self.nodes.get(&id).and_then(|node| node.parent);
        }
        false
    }

    pub fn restore_focus_rank(&mut self, window: &W::Id, rank: usize) {
        let Some(node) = self.node_for_window(window) else {
            return;
        };
        self.focus_history.retain(|candidate| *candidate != node);
        self.focus_history
            .insert(rank.min(self.focus_history.len()), node);
    }

    #[cfg(test)]
    pub(super) fn window_focus_history(&self) -> Vec<W::Id> {
        self.focus_history
            .iter()
            .filter_map(|node| self.tile(*node).map(|tile| tile.window().id().clone()))
            .collect()
    }

    /// Reinsert leaves at a fixed seat-stack rank. As with removing and
    /// inserting each leaf in reverse order, a leaf removed from above the
    /// rank lets the next surviving entry (possibly another arrival) rise.
    pub(super) fn reinsert_focus_history(&mut self, leaves: &[NodeId], rank: usize) {
        if leaves.is_empty() {
            return;
        }
        let mut old = std::mem::take(&mut self.focus_history).into_iter();
        let mut prefix: Vec<_> = old.by_ref().take(rank).map(|id| (id, false)).collect();
        let mut old_prefix: HashSet<_> = prefix.iter().map(|(id, _)| *id).collect();
        let mut prefix_len = prefix.len();
        let mut restored = HashSet::with_capacity(leaves.len());
        let mut arrivals = Vec::with_capacity(leaves.len());
        for &leaf in leaves.iter().rev() {
            if !restored.insert(leaf) {
                continue;
            }
            if old_prefix.remove(&leaf) {
                prefix_len -= 1;
            }
            if prefix_len < rank {
                if let Some(id) = arrivals.pop() {
                    prefix.push((id, true));
                    prefix_len += 1;
                } else if let Some(id) = old.find(|id| !restored.contains(id)) {
                    old_prefix.insert(id);
                    prefix.push((id, false));
                    prefix_len += 1;
                }
            }
            if prefix_len < rank {
                prefix.push((leaf, true));
                prefix_len += 1;
            } else {
                arrivals.push(leaf);
            }
        }
        self.focus_history.extend(
            prefix
                .into_iter()
                .filter_map(|(id, arrived)| (arrived || !restored.contains(&id)).then_some(id)),
        );
        self.focus_history.extend(arrivals.into_iter().rev());
        self.focus_history
            .extend(old.filter(|id| !restored.contains(id)));
    }

    /// Ranks a window that arrived without being activated by when it last had focus. Sway keeps
    /// one seat-wide focus stack, so a moved view that was focused more recently than the
    /// destination's focus-inactive container becomes the destination's focus-inactive
    /// container, and the next move to that workspace lands beside it
    /// (`seat_get_focus_inactive_tiling`, sway/input/seat.c:1374-1389; sway/commands/move.c:515).
    pub(crate) fn rank_arrived_window_by_focus_timestamp(&mut self, window: &W::Id) {
        if let Some((leaf, _)) = self.leaf_for_window(window) {
            self.rank_arrived_leaf_by_focus_timestamp(leaf);
        }
    }

    pub(super) fn rank_arrived_leaf_by_focus_timestamp(&mut self, leaf: NodeId) {
        let Some(stamp) = self
            .tile(leaf)
            .and_then(|tile| tile.window().focus_timestamp())
        else {
            return;
        };
        self.focus_history.retain(|candidate| *candidate != leaf);
        let rank = self
            .focus_history
            .iter()
            .position(|candidate| {
                self.tile(*candidate)
                    .is_some_and(|tile| tile.window().focus_timestamp() < Some(stamp))
            })
            .unwrap_or(self.focus_history.len());
        self.focus_history.insert(rank, leaf);
        if rank == 0 {
            // The view heads the stack, but its new parent is not raised: the
            // move attaches it without focusing it (`container_add_child`,
            // sway/tree/container.c:1426-1438).
            self.focus = Some(leaf);
            self.ipc_focus_follows_history = false;
        }
    }

    /// Gives every split above `node` its own focus entry at the rank it has
    /// now, so a view swapped in below it does not raise it. Sway's seat stack
    /// holds the split itself, and a swap that keeps focus on the focused node
    /// leaves the stack alone (`seat_set_focus` returns early,
    /// sway/input/seat.c:1146-1150).
    pub(crate) fn pin_ancestor_focus_ranks(&mut self, node: NodeId) {
        let mut parent = self.nodes.get(&node).and_then(|node| node.parent);
        while let Some(ancestor) = parent.filter(|ancestor| *ancestor != self.root) {
            if !self.focus_history.contains(&ancestor) {
                let rank = self
                    .focus_history
                    .iter()
                    .position(|entry| self.contains_node(ancestor, *entry))
                    .unwrap_or(self.focus_history.len());
                self.focus_history.insert(rank, ancestor);
            }
            parent = self.nodes.get(&ancestor).and_then(|node| node.parent);
        }
    }

    pub(crate) fn sort_focus_history_by_timestamp(&mut self) {
        let mut history = self
            .focus_history
            .iter()
            .filter_map(|node| {
                self.tile(*node)
                    .map(|tile| (*node, tile.window().focus_timestamp()))
            })
            .collect::<Vec<_>>();
        history.sort_by_key(|(_, timestamp)| std::cmp::Reverse(*timestamp));
        self.focus_history = history.into_iter().map(|(node, _)| node).collect();
    }

    /// The most recent focus entry strictly inside `node`, like sway's
    /// `seat_get_focus_inactive` (sway/input/seat.c:1357-1372).
    pub fn focus_inactive_in(&self, node: NodeId) -> Option<NodeId> {
        self.focus_inactive_in_matching(node, |_| true)
    }

    /// The workspace's focus-inactive tiling container, sway's
    /// `seat_get_focus_inactive_tiling` (sway/input/seat.c:1374-1389).
    ///
    /// Sway's focus stack is seat-wide, but this tree's history ranks views
    /// that arrived by a move or swap behind its own. A view focused more
    /// recently than the head of the history, and outside it, is therefore
    /// above it on sway's stack.
    pub fn focus_inactive_tiling(&self) -> Option<NodeId> {
        let head = self
            .focus_history
            .iter()
            .copied()
            .find(|candidate| *candidate != self.root && self.nodes.contains_key(candidate))?;
        let newest_in = |node: NodeId| {
            self.leaf_tiles_in(node)
                .filter_map(|(leaf, tile)| Some((leaf, tile.window().focus_timestamp()?)))
                .max_by_key(|(_, stamp)| *stamp)
        };
        let head_stamp = newest_in(head).map(|(_, stamp)| stamp);
        match newest_in(self.root) {
            Some((leaf, stamp)) if Some(stamp) > head_stamp && !self.contains_node(head, leaf) => {
                Some(leaf)
            }
            _ => Some(head),
        }
    }

    /// As `focus_inactive_in`, ignoring `excluded` and everything inside it: sway runs this
    /// after detaching the moved container, so its entries are no longer under `node`.
    pub fn focus_inactive_in_excluding(&self, node: NodeId, excluded: NodeId) -> Option<NodeId> {
        self.focus_inactive_in_matching(node, |candidate| !self.contains_node(excluded, candidate))
    }

    fn focus_inactive_in_matching(
        &self,
        node: NodeId,
        keep: impl Fn(NodeId) -> bool,
    ) -> Option<NodeId> {
        self.focus_history.iter().copied().find(|candidate| {
            *candidate != node
                && self.nodes.contains_key(candidate)
                && self.contains_node(node, *candidate)
                && keep(*candidate)
        })
    }

    /// Picks sway's refocus target for a container leaving `old_parent`: the most recent entry
    /// under the old parent, else under the workspace (sway/commands/move.c:598-608). `moved`
    /// names the container when it is still attached, so its own entries are skipped. Returns
    /// the target with its ancestors so `resolve_transfer_focus` can follow a reaped target.
    pub(super) fn transfer_focus_target(
        &self,
        moved: Option<NodeId>,
        old_parent: Option<NodeId>,
    ) -> Option<(NodeId, Vec<NodeId>)> {
        let search = |node: NodeId| match moved {
            Some(moved) => self.focus_inactive_in_excluding(node, moved),
            None => self.focus_inactive_in(node),
        };
        let target = old_parent
            .filter(|parent| *parent != self.root)
            .and_then(search)
            .or_else(|| search(self.root))?;
        let mut ancestors = Vec::new();
        let mut parent = self.nodes.get(&target).and_then(|node| node.parent);
        while let Some(ancestor) = parent {
            ancestors.push(ancestor);
            parent = self.nodes.get(&ancestor).and_then(|node| node.parent);
        }
        Some((target, ancestors))
    }

    /// Focuses a target from `transfer_focus_target` after the move reaped empty containers.
    /// When the target itself was reaped, sway's destroy handler focuses the most recent view
    /// under its nearest surviving ancestor (sway/input/seat.c:273-286).
    pub(super) fn resolve_transfer_focus(&mut self, target: Option<(NodeId, Vec<NodeId>)>) -> bool {
        let Some((target, ancestors)) = target else {
            return false;
        };
        let focus = if self.nodes.contains_key(&target) {
            Some(target)
        } else {
            ancestors
                .into_iter()
                .find(|ancestor| self.nodes.contains_key(ancestor))
                .and_then(|ancestor| self.focused_leaf_in(ancestor))
        };
        if focus.is_some() {
            self.set_focus_id(focus);
        }
        focus.is_some()
    }

    /// Sway raises a split's new wrapper just below its focused child (`container_split`,
    /// sway/tree/container.c:1554-1560).
    pub(super) fn raise_split_wrapper(&mut self, child: NodeId, wrapper: NodeId) {
        if self.focus != Some(child) {
            return;
        }
        self.focus_history.retain(|candidate| *candidate != wrapper);
        let index = self
            .focus_history
            .iter()
            .position(|candidate| *candidate == child)
            .map_or(0, |index| index + 1);
        self.focus_history.insert(index, wrapper);
    }

    pub fn root_is_focused(&self) -> bool {
        self.focus == Some(self.root)
    }

    pub fn focused_leaf_is_only_child_of_resident_root(&self) -> bool {
        let Some(root) = self.resident_root() else {
            return false;
        };
        self.focus.is_some_and(|focus| {
            self.tile(focus).is_some()
                && self.nodes.get(&focus).and_then(|node| node.parent) == Some(root)
                && self.split_len(root) == Some(1)
        })
    }

    pub fn is_root(&self, id: NodeId) -> bool {
        id == self.root
    }

    /// Focuses the most recent focus entry under the root, if any; returns whether it did.
    pub fn focus_inactive_below_root(&mut self) -> bool {
        let target = self.focus_inactive_in(self.root);
        self.set_focus_id(target.or(self.focus));
        target.is_some()
    }

    /// Points focus at the most recently focused view without reordering the
    /// focus history, as sway's seat stack is left alone when focus stays on
    /// a container that left the tree (`swap_focus`,
    /// sway/tree/container.c:1766-1798).
    pub fn focus_inactive_view_keeping_history(&mut self) {
        if let Some(leaf) = self.focused_leaf_in(self.root) {
            self.focus = Some(leaf);
        }
    }

    /// The most recent view under the focused container, when that is a split
    /// below the root: where sway maps a view while a floating view has focus
    /// (`seat_get_focus_inactive_tiling`, then `seat_get_focus_inactive_view`,
    /// sway/tree/view.c:851-866).
    pub fn focus_inactive_view_under_focused_split(&self) -> Option<NodeId> {
        self.focus
            .filter(|focus| *focus != self.root && self.is_split(*focus))
            .and_then(|focus| self.focused_leaf_in(focus))
    }

    /// Focuses the most recent view, or the first one when none was focused.
    pub fn focus_recent_view(&mut self) {
        let target = self
            .fullscreen_node()
            .and_then(|fullscreen| self.focused_leaf_in(fullscreen))
            .or_else(|| self.focused_leaf_in(self.root));
        if target.is_some() {
            self.set_focus_id(target);
        }
    }

    /// Focuses the root without raising it in the focus history.
    pub fn focus_root_keeping_history(&mut self) {
        self.focus = Some(self.root);
    }

    pub fn focus_root(&mut self) {
        self.set_focus_id(Some(self.root));
    }

    /// Raises the focused `window`'s non-root parent, then the view, as sway's
    /// `seat_set_raw_focus` pair does (sway/tree/container.c:969-973).
    pub fn raise_parent_then_focused(&mut self, window: &W::Id) {
        let Some(id) = self
            .node_for_window(window)
            .filter(|id| self.focus == Some(*id))
        else {
            return;
        };
        let Some(parent) = self
            .nodes
            .get(&id)
            .and_then(|node| node.parent)
            .filter(|parent| *parent != self.root)
        else {
            return;
        };
        self.focus_history
            .retain(|candidate| *candidate != id && *candidate != parent);
        self.focus_history.insert(0, parent);
        self.focus_history.insert(0, id);
        // The view's own focus time ranks the raised parent in the IPC focus list, as when a
        // tiled view floats (`set_focus_raised_by_departed`).
        if let Some(stamp) = self
            .tile(id)
            .and_then(|tile| tile.window().focus_timestamp())
        {
            let entry = self.entered_by_departed.entry(parent).or_insert(stamp);
            *entry = (*entry).max(stamp);
        }
    }

    pub fn set_focus(&mut self, id: NodeId) {
        if self.nodes.contains_key(&id) {
            self.set_focus_id(Some(id));
        }
    }

    /// Re-raise the focused node and its ancestors when an ancestor is a
    /// fresh wrapper. Sway runs a mapped view's criteria before it focuses
    /// the view (`view_map`, sway/tree/view.c:943-956), so a container a
    /// `for_window` command wrapped the view in is raised with it.
    ///
    /// A `for_window [...] split` wraps the still unfocused view, so
    /// `container_split` raises nothing (sway/tree/container.c:1532-1560); the
    /// later focus raises the new split and then each outer ancestor, leaving
    /// the outermost highest (sway/input/seat.c:1179-1191).
    pub fn raise_focus_into_fresh_wrappers(&mut self, window: &W::Id) {
        let Some(focus) = self
            .focus
            .filter(|focus| self.node_for_window(window) == Some(*focus))
        else {
            return;
        };
        if self
            .ipc_stale_nodes
            .iter()
            .any(|wrapper| self.contains_node(*wrapper, focus))
            || !self.ancestors_ranked_outermost_first(focus)
        {
            self.set_focus_id(Some(focus));
        }
    }

    /// Whether `id`'s non-root ancestors rank in the focus history as
    /// `set_focus_id` leaves them: the outermost first.
    fn ancestors_ranked_outermost_first(&self, id: NodeId) -> bool {
        let rank = |node: NodeId| self.focus_history.iter().position(|entry| *entry == node);
        let mut inner = self.nodes.get(&id).and_then(|node| node.parent);
        while let Some(child) = inner.filter(|node| *node != self.root) {
            let outer = self.nodes.get(&child).and_then(|node| node.parent);
            if let Some(parent) = outer.filter(|node| *node != self.root) {
                if let (Some(inner_rank), Some(outer_rank)) = (rank(child), rank(parent)) {
                    if inner_rank < outer_rank {
                        return false;
                    }
                }
            }
            inner = outer;
        }
        true
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    pub fn is_split(&self, id: NodeId) -> bool {
        matches!(
            self.nodes.get(&id).map(|node| &node.value),
            Some(TreeNode::Split { .. })
        )
    }

    pub fn focus_parent(&mut self) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        if self.fullscreen_node() == Some(focus) {
            return false;
        }
        let Some(parent) = self.nodes.get(&focus).and_then(|node| node.parent) else {
            return false;
        };
        self.set_focus_id(Some(parent));
        true
    }

    /// Moves focus from `id` down to its most recently focused leaf, as sway's
    /// `seat_set_focus(seat_get_focus_inactive(node))` focuses a view.
    pub fn focus_inactive_leaf_of(&mut self, id: NodeId) {
        if let Some(leaf) = self.focused_leaf_in(id) {
            self.set_focus_id(Some(leaf));
        }
    }

    /// The view [`Self::focus_inactive_leaf_of`] would focus.
    pub fn focus_inactive_window_of(&self, id: NodeId) -> Option<W::Id> {
        let leaf = self.focused_leaf_in(id)?;
        self.tile(leaf).map(|tile| tile.window().id().clone())
    }

    pub fn focus_child(&mut self) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        let child = self.focused_child_in(focus);
        if let Some(child) = child {
            self.set_focus_id(Some(child));
            true
        } else {
            false
        }
    }

    pub fn focus_from_output_direction(&mut self, dir: Direction) -> bool {
        let target = if let Some(fullscreen) = self.fullscreen_node() {
            self.focused_leaf_in(fullscreen)
        } else {
            let Some(TreeNode::Split {
                layout, children, ..
            }) = self.nodes.get(&self.root).map(|node| &node.value)
            else {
                return false;
            };
            let matching_axis = matches!(
                (dir, layout),
                (
                    Direction::Left | Direction::Right,
                    Layout::SplitH | Layout::Tabbed
                ) | (
                    Direction::Up | Direction::Down,
                    Layout::SplitV | Layout::Stacked
                )
            );
            if matching_axis {
                let branch = if dir.is_backwards() {
                    children.last()
                } else {
                    children.first()
                };
                branch.and_then(|branch| self.focused_leaf_in(*branch))
            } else {
                self.focused_leaf_in(self.root)
            }
        };
        self.set_focus_id(target);
        target.is_some()
    }

    pub fn scroll_tab_indicator(&mut self, window: &W::Id, steps: i32) -> Option<W::Id> {
        let id = self.node_for_window(window)?;
        let mut child = id;
        let (parent, children) = loop {
            let parent = self.nodes.get(&child)?.parent?;
            let TreeNode::Split {
                layout, children, ..
            } = &self.nodes.get(&parent)?.value
            else {
                return None;
            };
            if matches!(layout, Layout::Tabbed | Layout::Stacked) {
                break (parent, children);
            }
            child = parent;
        };
        let active = self.focused_child_in(parent)?;
        let index = children.iter().position(|child| *child == active)?;
        let desired = (index as i32 + steps).clamp(0, children.len() as i32 - 1) as usize;
        let focus = children
            .get(desired)
            .and_then(|child| self.focused_leaf_in(*child));
        self.set_focus_id(focus);
        focus.and_then(|focus| self.tile(focus).map(|tile| tile.window().id().clone()))
    }

    /// `focus next|prev [sibling]`, where `allow_wrap` is false while sway still has another
    /// output to try before its wrap candidate (`node_get_in_direction_tiling`,
    /// sway/commands/focus.c:138-224).
    pub fn focus_next_prev_sibling(&mut self, next: bool, allow_wrap: bool) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        let Some(parent) = self.nodes.get(&focus).and_then(|node| node.parent) else {
            return false;
        };
        let Some(TreeNode::Split { layout, .. }) = self.nodes.get(&parent).map(|node| &node.value)
        else {
            return false;
        };
        let direction_layout = match layout {
            Layout::SplitH | Layout::Tabbed => Layout::SplitH,
            Layout::SplitV | Layout::Stacked => Layout::SplitV,
        };
        let mut current = focus;
        let mut wrap = None;
        while let Some(parent) = self.nodes.get(&current).and_then(|node| node.parent) {
            // A fullscreen container ends the walk: sway leaves for another output or does
            // nothing (`node_get_in_direction_tiling`, sway/commands/focus.c:143-155).
            if self.fullscreen_mode(current).is_some() {
                return false;
            }
            let Some(TreeNode::Split {
                layout, children, ..
            }) = self.nodes.get(&parent).map(|node| &node.value)
            else {
                return false;
            };
            if Self::layouts_parallel(*layout, direction_layout) {
                let Some(index) = children.iter().position(|child| *child == current) else {
                    return false;
                };
                let target = if next {
                    children.get(index + 1).copied()
                } else {
                    index
                        .checked_sub(1)
                        .and_then(|index| children.get(index).copied())
                };
                if target.is_some() {
                    self.set_focus_id(target);
                    return true;
                }
                if allow_wrap
                    && self.options.layout.focus_wrapping != swayward_config::FocusWrapping::No
                    && children.len() > 1
                    && wrap.is_none()
                {
                    wrap = if next {
                        children.first().copied()
                    } else {
                        children.last().copied()
                    };
                    // Even `sibling` descends into a wrap candidate's focus-inactive view
                    // (sway/commands/focus.c:187-191, 216-220).
                    wrap = wrap.and_then(|wrap| self.focused_leaf_in(wrap));
                    if self.options.layout.focus_wrapping == swayward_config::FocusWrapping::Force {
                        break;
                    }
                }
            }
            current = parent;
        }
        // Even `sibling` descends into a wrap candidate (`seat_get_focus_inactive_view`,
        // sway/commands/focus.c:186-189, 217-221).
        let wrap = wrap.and_then(|id| self.focused_leaf_in(id));
        if wrap.is_some() {
            self.set_focus_id(wrap);
        }
        wrap.is_some()
    }

    pub fn focus_next_or_prev(&mut self, next: bool) -> bool {
        self.next_prev_direction(next)
            .is_some_and(|direction| self.focus_direction(direction))
    }

    /// The direction `focus next|prev` takes from the focused container's parent layout, or
    /// `None` with the workspace itself focused (`get_direction_from_next_prev`,
    /// sway/commands/focus.c:17-58).
    pub fn next_prev_direction(&self, next: bool) -> Option<Direction> {
        let parent = self
            .focus
            .and_then(|focus| self.nodes.get(&focus))
            .and_then(|node| node.parent)?;
        let &TreeNode::Split { layout, .. } = self.nodes.get(&parent).map(|node| &node.value)?
        else {
            return None;
        };
        Some(match (next, layout) {
            (false, Layout::SplitH | Layout::Tabbed) => Direction::Left,
            (true, Layout::SplitH | Layout::Tabbed) => Direction::Right,
            (false, Layout::SplitV | Layout::Stacked) => Direction::Up,
            (true, Layout::SplitV | Layout::Stacked) => Direction::Down,
        })
    }

    pub fn focus_direction(&mut self, dir: Direction) -> bool {
        self.focus_direction_inner(dir, true)
    }

    pub fn focus_direction_without_wrap(&mut self, dir: Direction) -> bool {
        self.focus_direction_inner(dir, false)
    }

    fn focus_direction_inner(&mut self, dir: Direction, allow_wrap: bool) -> bool {
        let next = self.directional_focus_target(dir, allow_wrap);
        // From a view beside a workspace fullscreen container (one moved there
        // from another output), `seat_set_workspace_focus` refuses a target the
        // fullscreen container hides, so focus stays put
        // (sway/input/seat.c:1148-1151, sway/tree/container.c:570-590).
        let obstructed = next.is_some_and(|next| {
            self.fullscreen_node().is_some_and(|fullscreen| {
                self.fullscreen_mode(fullscreen) == Some(FullscreenMode::Workspace)
                    && !self.contains_node(fullscreen, next)
            })
        });
        // No target leaves the seat stack alone, so a wrapper never focused stays at its
        // tail (`if (next_focus)`, sway/commands/focus.c:461-468).
        if !obstructed && next.is_some() {
            self.set_focus_id(next);
        }
        next.is_some()
    }

    /// The container `focus <direction>` lands on: the neighbour in the nearest ancestor along
    /// that axis, or with wrapping the far end of that ancestor
    /// (`node_get_in_direction_tiling`, sway/commands/focus.c:138-224).
    fn directional_focus_target(&self, dir: Direction, allow_wrap: bool) -> Option<NodeId> {
        let mut current = self.focus?;
        let barrier = self.fullscreen_node();
        let direction_layout = dir.axis();
        let backwards = dir.is_backwards();
        let mut wrap = None;

        while let Some(parent) = self.nodes.get(&current).and_then(|node| node.parent) {
            // The fullscreen container ends the walk before any non-force wrap candidate is
            // used: sway leaves for another output or returns NULL
            // (`node_get_in_direction_tiling`, sway/commands/focus.c:143-155).
            if Some(current) == barrier {
                return None;
            }
            let Some(TreeNode::Split {
                layout, children, ..
            }) = self.nodes.get(&parent).map(|node| &node.value)
            else {
                return None;
            };
            if Self::layouts_parallel(*layout, direction_layout) {
                let index = children.iter().position(|child| *child == current)?;
                let desired = if backwards {
                    index.checked_sub(1)
                } else {
                    children.get(index + 1).map(|_| index + 1)
                };
                if let Some(desired) = desired {
                    return children
                        .get(desired)
                        .and_then(|child| self.focused_leaf_in(*child));
                }
                if allow_wrap
                    && self.options.layout.focus_wrapping != swayward_config::FocusWrapping::No
                    && children.len() > 1
                {
                    let candidate = if backwards {
                        children.last().copied()
                    } else {
                        children.first().copied()
                    };
                    if self.options.layout.focus_wrapping == swayward_config::FocusWrapping::Force {
                        return candidate.and_then(|id| self.focused_leaf_in(id));
                    }
                    if let Some(candidate) = candidate {
                        wrap.get_or_insert(candidate);
                    }
                }
            }
            if Some(parent) == barrier {
                return None;
            }
            current = parent;
        }

        wrap.and_then(|id| self.focused_leaf_in(id))
    }

    pub fn tiles(&self) -> impl Iterator<Item = &Tile<W>> {
        self.leaf_tiles_in(self.root).map(|(_, tile)| tile)
    }

    pub fn tiles_mut(&mut self) -> impl Iterator<Item = &mut Tile<W>> {
        self.nodes
            .values_mut()
            .filter_map(|node| match &mut node.value {
                TreeNode::Leaf { tile } => Some(tile.as_mut()),
                TreeNode::Split { .. } => None,
            })
    }

    pub fn active_window(&self) -> Option<&W> {
        self.active_window_in(self.focus?)
    }

    /// The view focusing container `id` reaches.
    pub fn active_window_in(&self, id: NodeId) -> Option<&W> {
        self.tile(self.focused_leaf_in(id)?).map(Tile::window)
    }

    pub fn active_window_mut(&mut self) -> Option<&mut W> {
        let id = self.focused_leaf_in(self.focus?)?;
        self.tile_mut(id).map(Tile::window_mut)
    }

    pub fn active_tile(&self) -> Option<&Tile<W>> {
        self.focus.and_then(|id| self.tile(id))
    }

    pub fn active_tile_mut(&mut self) -> Option<&mut Tile<W>> {
        self.focus.and_then(|id| self.tile_mut(id))
    }

    pub fn activate_window(&mut self, window: &W::Id) -> bool {
        let Some(id) = self.node_for_window(window) else {
            return false;
        };
        self.set_focus_id(Some(id));
        true
    }

    pub fn focus_left(&mut self) -> bool {
        self.focus_direction(Direction::Left)
    }

    pub fn focus_right(&mut self) -> bool {
        self.focus_direction(Direction::Right)
    }

    pub fn focus_up(&mut self) -> bool {
        self.focus_direction(Direction::Up)
    }

    pub fn focus_down(&mut self) -> bool {
        self.focus_direction(Direction::Down)
    }

    pub fn focus_first(&mut self) {
        self.set_focus_id(self.first_leaf());
    }

    pub fn focus_last(&mut self) {
        self.set_focus_id(self.last_leaf());
    }

    pub fn focus_window_in_subtree(&mut self, subtree: NodeId, index: usize) {
        let leaf = self.leaf_ids_in(subtree).nth(index);
        if let Some(leaf) = leaf {
            self.set_focus_id(Some(leaf));
        }
    }

    pub fn focus_window_in_parent(&mut self, index: u8) {
        let Some(subtree) = self.focus.and_then(|id| self.nodes.get(&id)?.parent) else {
            return;
        };
        self.focus_window_in_subtree(subtree, usize::from(index));
    }

    pub fn focus_root_child(&mut self, index: usize) {
        let branch = self
            .root_children()
            .and_then(|children| children.get(index))
            .copied();
        if let Some(branch) = branch {
            self.set_focus_id(self.first_leaf_in(branch).or(self.focus));
        }
    }

    pub fn focus_first_root_child(&mut self) {
        self.focus_root_child(0);
    }

    pub fn focus_last_root_child(&mut self) {
        if let Some(last) = self
            .root_children()
            .and_then(|children| children.len().checked_sub(1))
        {
            self.focus_root_child(last);
        }
    }

    pub fn focus_top(&mut self) {
        self.focus_extreme(false);
    }

    pub fn focus_bottom(&mut self) {
        self.focus_extreme(true);
    }

    pub fn focus_up_or_left(&mut self) {
        if !self.focus_up() {
            self.focus_left();
        }
    }

    pub fn focus_up_or_right(&mut self) {
        if !self.focus_up() {
            self.focus_right();
        }
    }

    pub fn focus_down_or_left(&mut self) {
        if !self.focus_down() {
            self.focus_left();
        }
    }

    pub fn focus_down_or_right(&mut self) {
        if !self.focus_down() {
            self.focus_right();
        }
    }

    fn focus_extreme(&mut self, bottom: bool) {
        // Hidden tabs share the shown tab's box, so only visible leaves compete. Ties go to the
        // first in tree order, not to HashMap order.
        let geometries = self.compute_geometry();
        let visible = &geometries.visible_leaves;
        let edge = |rect: &Rectangle<f64, Logical>| {
            if bottom {
                -(rect.loc.y + rect.size.h)
            } else {
                rect.loc.y
            }
        };
        let focus = self
            .iter_depth_first()
            .filter(|(id, _)| visible.contains(id))
            .filter_map(|(id, _)| Some((id, edge(geometries.leaf_boxes.get(&id)?))))
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(id, _)| id)
            .or(self.focus);
        self.set_focus_id(focus);
    }

    pub(super) fn set_focus_id(&mut self, focus: Option<NodeId>) {
        self.focus = focus;
        self.ipc_focus_follows_history = false;
        if let Some(id) = focus {
            // Sway raises every ancestor, outermost last, before the focused node itself, so the
            // node's parents become focus-inactive entries (`seat_set_workspace_focus`,
            // sway/input/seat.c:1178-1190).
            let mut ancestors = Vec::new();
            let mut parent = self.nodes.get(&id).and_then(|node| node.parent);
            while let Some(ancestor) = parent.filter(|ancestor| *ancestor != self.root) {
                ancestors.push(ancestor);
                parent = self.nodes.get(&ancestor).and_then(|node| node.parent);
            }
            self.focus_history
                .retain(|candidate| *candidate != id && !ancestors.contains(candidate));
            for ancestor in ancestors {
                self.capped_entry_stamps.remove(&ancestor);
                self.focus_history.insert(0, ancestor);
                if self.tile(id).is_some() {
                    self.last_entered_by.insert(ancestor, id);
                }
            }
            self.focus_history.insert(0, id);
            let mut stale = std::mem::take(&mut self.ipc_stale_nodes);
            stale.retain(|candidate| !self.contains_node(*candidate, id));
            self.ipc_stale_nodes = stale;
        }
    }

    /// The child a tabbed or stacked `parent` shows: the one holding focus,
    /// else the one its focus last visited. Sway arranges the container's
    /// focused-inactive child (sway/desktop/transaction.c:468-470) and
    /// disables the rest (:316-321).
    pub(super) fn shown_child_in(&self, parent: NodeId) -> Option<NodeId> {
        let TreeNode::Split { children, .. } = &self.nodes.get(&parent)?.value else {
            return None;
        };
        self.focus
            .and_then(|focus| {
                children
                    .iter()
                    .copied()
                    .find(|child| self.contains_node(*child, focus))
            })
            .filter(|child| !self.ipc_stale_nodes.contains(child))
            .or_else(|| self.focused_child_in(parent))
    }

    /// The head of [`Self::children_in_focus_order`] for `parent`'s children.
    /// The newest counted entry under `parent` (other than `parent` itself,
    /// which `focus parent` puts at the head) decides it when it is a direct
    /// child: that child ranks there and no sibling can rank earlier. A deeper
    /// entry falls back to the full ranking, where its ancestor child may rank
    /// by its own, older entry or not at all when stale.
    pub(super) fn focused_child_in(&self, parent: NodeId) -> Option<NodeId> {
        let TreeNode::Split { children, .. } = &self.nodes.get(&parent)?.value else {
            return None;
        };
        let newest = self.focus_history.iter().copied().find(|entry| {
            *entry != parent
                && !self.ipc_stale_nodes.contains(entry)
                && self.contains_node(parent, *entry)
        });
        if let Some(entry) = newest.filter(|entry| self.parent_of_node(*entry) == Some(parent)) {
            return Some(entry);
        }
        self.children_in_focus_order(children, |entry| self.ipc_stale_nodes.contains(&entry))
            .first()
            .copied()
    }

    /// `children` most recent first, the order of sway's `focus` list and
    /// `seat_get_active_tiling_child` (sway/ipc-json.c:786-807,
    /// sway/input/seat.c:1408-1429). Sway ranks a child by its own seat
    /// stack entry. Focusing a view raises its ancestors with it, so that
    /// entry is usually its newest descendant's, but a directional move
    /// raises nothing (sway/commands/move.c:672-745): a view moved into a
    /// split leaves the split's entry where it was. A child with no entry
    /// of its own ranks by its newest descendant, and never-focused children
    /// follow in tree order. `skip` names nodes whose entries do not count:
    /// a wrapper the tree created without focusing it (`ipc_stale_nodes`)
    /// joined the tail of sway's stack (`seat_node_from_node`,
    /// sway/input/seat.c:327-349), so it ranks there even when a moved view
    /// now sits inside it.
    pub(super) fn children_in_focus_order(
        &self,
        children: &[NodeId],
        skip: impl Fn(NodeId) -> bool,
    ) -> Vec<NodeId> {
        if children.len() > 8 {
            return self.indexed_children_in_focus_order(children, skip);
        }

        let entries = self
            .focus_history
            .iter()
            .copied()
            .filter(|entry| !skip(*entry))
            .collect::<Vec<_>>();
        let rank = |child: NodeId| {
            if skip(child) {
                return None;
            }
            entries
                .iter()
                .position(|entry| *entry == child)
                .or_else(|| {
                    entries
                        .iter()
                        .position(|entry| self.contains_node(child, *entry))
                })
        };
        let mut ranked = children
            .iter()
            .copied()
            .enumerate()
            .map(|(index, child)| (rank(child).unwrap_or(usize::MAX), index, child))
            .collect::<Vec<_>>();
        ranked.sort_unstable();
        ranked.into_iter().map(|(_, _, child)| child).collect()
    }

    fn indexed_children_in_focus_order(
        &self,
        children: &[NodeId],
        skip: impl Fn(NodeId) -> bool,
    ) -> Vec<NodeId> {
        let parent = children
            .first()
            .and_then(|&child| self.parent_of_node(child));
        let child_indexes: HashMap<_, _> = children
            .iter()
            .enumerate()
            .map(|(index, &child)| (child, index))
            .collect();
        let mut ranks = vec![(usize::MAX, usize::MAX); children.len()];
        // Raw history indexes keep the same relative order as filtered indexes.
        for (rank, &entry) in self.focus_history.iter().enumerate() {
            if skip(entry) || Some(entry) == parent {
                continue;
            }
            if let Some(&index) = child_indexes.get(&entry) {
                if let Some((direct, _)) = ranks.get_mut(index) {
                    *direct = (*direct).min(rank);
                }
                continue;
            }
            let mut ancestor = self.parent_of_node(entry);
            while let Some(id) = ancestor.filter(|&id| Some(id) != parent) {
                if let Some(&index) = child_indexes.get(&id) {
                    if let Some((direct, descendant)) = ranks.get_mut(index) {
                        if *direct == usize::MAX && *descendant == usize::MAX && !skip(id) {
                            *descendant = rank;
                        }
                    }
                    break;
                }
                // A stale intermediate split's own entry is skipped, but a
                // live descendant still counts for its non-stale ancestor child.
                ancestor = self.parent_of_node(id);
            }
        }
        let mut ranked = ranks
            .into_iter()
            .zip(children.iter().copied())
            .enumerate()
            .map(|(index, ((direct, descendant), child))| {
                // A child's own entry takes precedence even if it is older.
                let rank = if direct == usize::MAX {
                    descendant
                } else {
                    direct
                };
                (rank, index, child)
            })
            .collect::<Vec<_>>();
        ranked.sort_unstable();
        ranked.into_iter().map(|(_, _, child)| child).collect()
    }

    pub(super) fn focused_leaf_in(&self, id: NodeId) -> Option<NodeId> {
        if self.tile(id).is_some() {
            return Some(id);
        }
        self.focus_history
            .iter()
            .copied()
            .find(|candidate| self.tile(*candidate).is_some() && self.contains_node(id, *candidate))
            .or_else(|| self.first_leaf_in(id))
    }
}
