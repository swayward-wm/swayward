//! The sway scratchpad: hiding windows and floating trees and showing them again.

use super::floating_tree::StackSlot;
use super::*;

/// Sway's synthetic scratchpad workspace: the containers hidden on it, and the order
/// `root->scratchpad` keeps every scratchpad container in.
///
/// The three collections are one state. `order` names every scratchpad window, shown or
/// hidden, while `tiles` and `trees` hold only the hidden ones, so a window in `tiles` or
/// `trees` must also be in `order`. As three fields on `Layout` nothing but care stopped a
/// path from updating one and not the others; here `Scratchpad::verify_invariants` (test
/// builds only) checks the correspondence, and the mutators that have to touch two of them
/// at once are the only way in.
#[derive(Debug)]
pub struct Scratchpad<W: LayoutElement> {
    /// Hidden lone views, oldest first.
    tiles: VecDeque<RemovedTile<W>>,
    /// Hidden floating container roots, oldest first.
    trees: VecDeque<floating_tree::RemovedFloatingTree<W>>,
    /// Every scratchpad window, shown or hidden, in `root->scratchpad` order.
    order: Vec<W::Id>,
}

impl<W: LayoutElement> Default for Scratchpad<W> {
    fn default() -> Self {
        Self {
            tiles: VecDeque::new(),
            trees: VecDeque::new(),
            order: Vec::new(),
        }
    }
}

impl<W: LayoutElement> Scratchpad<W> {
    /// Every scratchpad window, shown or hidden, in `root->scratchpad` order.
    pub fn order(&self) -> &[W::Id] {
        &self.order
    }

    /// Whether `window` is a scratchpad container at all, shown or hidden.
    pub fn contains(&self, window: &W::Id) -> bool {
        self.order.contains(window)
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Whether `window` is hidden right now, as a lone view or inside a hidden group.
    pub fn hides(&self, window: &W::Id) -> bool {
        self.tile_index(window).is_some() || self.tree_index(window).is_some()
    }

    fn all_hidden(&self) -> bool {
        // Order contains every hidden view, including each member of a group.
        let group_members: usize = self.trees.iter().map(|tree| tree.window_ids().len()).sum();
        self.tiles.len() + group_members == self.order.len()
    }

    pub fn hidden_tiles(&self) -> impl Iterator<Item = &RemovedTile<W>> {
        self.tiles.iter()
    }

    pub fn hidden_tiles_mut(&mut self) -> impl Iterator<Item = &mut RemovedTile<W>> {
        self.tiles.iter_mut()
    }

    pub fn hidden_trees(&self) -> impl Iterator<Item = &floating_tree::RemovedFloatingTree<W>> {
        self.trees.iter()
    }

    pub fn hidden_trees_mut(
        &mut self,
    ) -> impl Iterator<Item = &mut floating_tree::RemovedFloatingTree<W>> {
        self.trees.iter_mut()
    }

    /// Every hidden window: the lone views, then the views of each hidden group.
    pub fn hidden_windows(&self) -> impl Iterator<Item = &W> {
        self.tiles
            .iter()
            .map(|removed| removed.tile.window())
            .chain(self.trees.iter().flat_map(|removed| removed.windows()))
    }

    /// See [`Self::hidden_windows`].
    pub fn hidden_windows_mut(&mut self) -> impl Iterator<Item = &mut W> {
        self.tiles
            .iter_mut()
            .map(|removed| removed.tile.window_mut())
            .chain(
                self.trees
                    .iter_mut()
                    .flat_map(|removed| removed.tree.tiles_mut().map(|tile| tile.window_mut())),
            )
    }

    /// The hidden lone view at `index`.
    pub fn hidden_tile(&self, index: usize) -> Option<&RemovedTile<W>> {
        self.tiles.get(index)
    }

    /// The index of the hidden lone view `window`.
    pub fn tile_index(&self, window: &W::Id) -> Option<usize> {
        self.tiles
            .iter()
            .position(|removed| removed.tile.window().id() == window)
    }

    /// The index of the hidden group holding `window`.
    pub fn tree_index(&self, window: &W::Id) -> Option<usize> {
        self.trees
            .iter()
            .position(|removed| removed.contains_window(window))
    }

    /// Appends `window` to the scratchpad order, or moves it to the end if it is already
    /// there. Sway appends a new scratchpad container and moves a hidden one to the end
    /// (`root_scratchpad_add_container`, `root_scratchpad_hide`, sway/tree/root.c:123,230).
    pub fn remember(&mut self, window: W::Id) {
        self.order.retain(|id| *id != window);
        self.order.push(window);
    }

    /// Drops `window` from the scratchpad, shown or hidden.
    pub fn forget(&mut self, window: &W::Id) {
        self.order.retain(|id| id != window);
    }

    /// Gives `heir` the place `window` held in the scratchpad order.
    pub fn pass_place(&mut self, window: &W::Id, heir: &W::Id) {
        for id in &mut self.order {
            if id == window {
                *id = heir.clone();
            }
        }
    }

    /// Replaces the order wholesale, for a show that must leave it untouched.
    pub fn restore_order(&mut self, order: Vec<W::Id>) {
        self.order = order;
    }

    /// Hides `removed`, which must already be in the order.
    pub fn hide_tile(&mut self, removed: RemovedTile<W>) {
        debug_assert!(self.contains(removed.tile.window().id()));
        self.tiles.push_back(removed);
    }

    /// Hides `removed`, whose views must *all* already be in the order. A hidden group is a
    /// single scratchpad container, but `root->scratchpad` names every view below it, so
    /// [`Self::take_hidden`] can forget exactly the one it takes out of the group.
    pub fn hide_tree(&mut self, removed: floating_tree::RemovedFloatingTree<W>) {
        debug_assert!(
            removed.window_ids().iter().all(|id| self.contains(id)),
            "every view of a hidden group must already be in the scratchpad order"
        );
        self.trees.push_back(removed);
    }

    /// Takes the hidden lone view at `index` out, leaving the order alone: a shown
    /// scratchpad container keeps its place (`root_scratchpad_show`, sway/tree/root.c:157).
    pub fn show_tile(&mut self, index: usize) -> Option<RemovedTile<W>> {
        self.tiles.remove(index)
    }

    /// [`Self::show_tile`] for a hidden group.
    pub fn show_tree(&mut self, index: usize) -> Option<floating_tree::RemovedFloatingTree<W>> {
        self.trees.remove(index)
    }

    /// Takes `window` out of the scratchpad, whether it is hidden on its own or inside a
    /// hidden group. `None` when it is not hidden, or when the group refused to give it up;
    /// either way the caller must not look for it in a workspace, since a hidden container
    /// is in none.
    pub fn take_hidden(
        &mut self,
        window: &W::Id,
        transaction: Transaction,
    ) -> Option<RemovedTile<W>> {
        if self.tile_index(window).is_some() {
            return self.take_tile(window);
        }
        self.take_from_tree(window, transaction)
    }

    /// Takes the hidden lone view `window` out of the scratchpad entirely: it is closing or
    /// leaving, so it loses its place in the order too.
    fn take_tile(&mut self, window: &W::Id) -> Option<RemovedTile<W>> {
        let index = self.tile_index(window)?;
        self.forget(window);
        self.tiles.remove(index)
    }

    /// Takes `window` out of the hidden group holding it, dropping the group once its last
    /// window is gone (`container_reap_empty`, sway/tree/container.c:495-497).
    fn take_from_tree(
        &mut self,
        window: &W::Id,
        transaction: Transaction,
    ) -> Option<RemovedTile<W>> {
        let index = self.tree_index(window)?;
        let removed = self.trees[index].remove_window(window, transaction)?;
        self.forget(window);
        if self.trees[index].window_ids().is_empty() {
            self.trees.remove(index);
        }
        Some(removed)
    }

    #[cfg(test)]
    pub(super) fn verify_invariants(&self) {
        for (index, window) in self.order.iter().enumerate() {
            assert!(
                !self.order[..index].contains(window),
                "scratchpad order must not repeat a window"
            );
        }
        for removed in &self.tiles {
            let window = removed.tile.window().id();
            assert!(
                self.order.contains(window),
                "a hidden scratchpad view must have a place in the scratchpad order"
            );
            assert!(
                self.tree_index(window).is_none(),
                "a window cannot be hidden both on its own and inside a group"
            );
        }
        for removed in &self.trees {
            let windows = removed.window_ids();
            assert!(
                !windows.is_empty(),
                "an emptied hidden scratchpad group must be reaped"
            );
            assert!(
                windows.iter().all(|id| self.order.contains(id)),
                "every view of a hidden scratchpad group must have a place in the scratchpad order"
            );
        }
    }
}

/// A container's standing relative to the hidden scratchpad. Sway marks only
/// the toplevel container it hides as a scratchpad container
/// (sway/tree/root.c:98-123), so the descendants of a hidden group are not
/// themselves hidden (`container_is_scratchpad_hidden`,
/// sway/tree/container.c:1639-1641).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScratchpadPlace {
    /// A hidden scratchpad container: a hidden view or a hidden group's root.
    Hidden,
    /// A split or view below the root of a hidden scratchpad group.
    InHiddenGroup,
    /// Not in the hidden scratchpad.
    NotHidden,
}

impl<W: LayoutElement> Layout<W> {
    /// Check the hidden groups' arenas without building IPC trees.
    pub(crate) fn contains_hidden_scratchpad_node(&self, node: NodeId) -> bool {
        self.scratchpad
            .hidden_trees()
            .any(|removed| removed.tree.contains(node))
    }

    pub fn move_to_scratchpad(&mut self, window: Option<&W::Id>) {
        let window = window
            .cloned()
            .or_else(|| self.focus().map(|window| window.id().clone()));
        let Some(window) = window else {
            return;
        };
        self.finish_starting_interactive_move(&window);
        if self.scratchpad.hides(&window) {
            return;
        }
        let floating_tree = self.workspaces().find_map(|(_, _, workspace)| {
            workspace
                .floating_tree_root_for_window(&window)
                .map(|root| (workspace.id(), root))
        });
        if let Some((source_workspace, root)) = floating_tree {
            let removed = {
                let Some(workspace) = self.workspace_mut(source_workspace) else {
                    return;
                };
                workspace.clear_floating_tree_fullscreen(root);
                let Some(removed) = workspace.remove_floating_tree(root) else {
                    warn!("move_to_scratchpad: floating tree root reported for the window is gone");
                    return;
                };
                removed
            };
            for id in removed.window_ids() {
                self.scratchpad.remember(id.clone());
            }
            self.scratchpad.hide_tree(removed);
            self.clean_up_removed_window_workspace(source_workspace);
            return;
        }
        let automatic_maximum = self.output_layout_size();
        let mut floating_working_area = None;
        let mut empty_parent = None;
        if let Some(workspace) = self.workspace_with_window_mut(&window) {
            empty_parent = workspace.tiling().fullscreen_view_pending_wrapper(&window);
            workspace.prepare_tiled_window_for_scratchpad(&window, automatic_maximum);
            if workspace.fullscreen_contains_window(&window) {
                workspace.set_fullscreen(&window, false);
            }
            floating_working_area = Some(workspace.working_area());
        }
        let Some((mut removed, source_workspace)) =
            self.detach_window_inner(&window, Transaction::new(), true)
        else {
            return;
        };
        // Sway floats a tiled view before hiding it, which stores B_CSD for a
        // CSD view (root_scratchpad_add_container, sway/tree/root.c:114-118).
        removed.tile.set_sway_csd_floating(true);
        removed.floating_working_area = floating_working_area;
        // Sway then arranges the old parent (sway/tree/root.c:128-140); a
        // wrapper the fullscreen view left was never arranged, so its box is
        // still empty.
        if let Some((workspace, wrapper)) = source_workspace
            .and_then(|id| self.workspace_mut(id))
            .zip(empty_parent)
        {
            workspace.tiling_mut().arrange_wrapper_at_empty_box(wrapper);
        }
        self.scratchpad.remember(window);
        self.scratchpad.hide_tile(removed);
        if let Some(source_workspace) = source_workspace {
            self.clean_up_removed_window_workspace(source_workspace);
        }
    }

    /// Moves scratchpad tree `index` onto `workspace` and returns the window
    /// it shows. The tree stays hidden if the workspace or its first window is
    /// missing, instead of being dropped.
    fn show_scratchpad_tree(&mut self, index: usize, workspace: WorkspaceId) -> Option<W::Id> {
        let shown = self
            .scratchpad
            .hidden_trees()
            .nth(index)?
            .window_ids()
            .first()?
            .clone();
        if !self
            .workspaces()
            .any(|(_, _, candidate)| candidate.id() == workspace)
        {
            return None;
        }
        let removed = self.scratchpad.show_tree(index)?;
        let workspace = self.workspace_mut(workspace)?;
        let root = workspace.add_floating_tree(removed, true);
        // root_scratchpad_show focuses seat_get_focus_inactive(seat, con)
        // (sway/tree/root.c:198), so focus descends into the group even when
        // the group itself was focused when hidden; swayward selects a leaf.
        workspace.focus_floating_tree_view(root);
        Some(shown)
    }

    pub fn show_scratchpad(&mut self, window: Option<&W::Id>) -> Option<W::Id> {
        // Focus inside a floating split acts on the split
        // (sway/commands/scratchpad.c:21-27), so a split holding a
        // scratchpad view is the focused scratchpad container.
        let focused = self
            .focus()
            .map(|window| window.id().clone())
            .and_then(|id| self.scratchpad_representative(&id));
        if window.is_none() && focused.is_none() {
            if let Some(floater) = self.unfocused_scratchpad_floater() {
                self.focus_scratchpad_floater(floater);
                return None;
            }
        }
        let shown = if window.is_some() {
            None
        } else {
            focused
                .clone()
                .filter(|id| !self.is_scratchpad_hidden(id))
                .or_else(|| {
                    if self.scratchpad.all_hidden() {
                        debug_assert!(self
                            .scratchpad
                            .order()
                            .iter()
                            .all(|id| self.is_scratchpad_hidden(id)));
                        return None;
                    }
                    // Sway looks for a container with a parent
                    // (sway/commands/scratchpad.c:51-61): a window must still be
                    // in the layout to count as shown.
                    self.scratchpad
                        .order()
                        .iter()
                        .find(|id| !self.is_scratchpad_hidden(id) && self.has_window(id))
                        .cloned()
                })
        };
        let target_tree = window
            .and_then(|window| self.scratchpad.tree_index(window))
            .or_else(|| {
                // With nothing shown, sway takes the bottom of the scratchpad
                // list (`root->scratchpad->items[0]`,
                // sway/commands/scratchpad.c:64-71).
                if window.is_some() || shown.is_some() {
                    return None;
                }
                let first = self.scratchpad.order().first()?.clone();
                self.scratchpad.tree_index(&first)
            });
        if let Some(index) = target_tree {
            let active_workspace = self.prepare_active_workspace_for_scratchpad_show()?;
            return self.show_scratchpad_tree(index, active_workspace);
        }
        let mut target_index = window.and_then(|window| self.scratchpad.tile_index(window));
        if let Some(window) = window {
            if target_index.is_none() {
                let on_active_workspace = self
                    .active_workspace()
                    .is_some_and(|workspace| workspace.has_window(window));
                if on_active_workspace {
                    self.move_to_scratchpad(Some(window));
                    return None;
                }
                self.hide_scratchpad_keeping_order(window);
                if let Some(index) = self.scratchpad.tree_index(window) {
                    let active_workspace = self.prepare_active_workspace_for_scratchpad_show()?;
                    return self.show_scratchpad_tree(index, active_workspace);
                }
                target_index = self.scratchpad.tile_index(window);
            }
        } else if let Some(shown) = shown {
            if focused.as_ref() == Some(&shown) {
                self.move_to_scratchpad(Some(&shown));
                return None;
            }
            self.hide_scratchpad_keeping_order(&shown);
            if let Some(index) = self.scratchpad.tree_index(&shown) {
                let active_workspace = self.prepare_active_workspace_for_scratchpad_show()?;
                return self.show_scratchpad_tree(index, active_workspace);
            }
            target_index = self.scratchpad.tile_index(&shown);
        }

        let index = target_index.unwrap_or_else(|| {
            self.scratchpad
                .order()
                .first()
                .and_then(|first| self.scratchpad.tile_index(first))
                .unwrap_or(0)
        });
        self.scratchpad.hidden_tile(index)?;
        let active_workspace = self.prepare_active_workspace_for_scratchpad_show()?;
        self.show_scratchpad_tile(index, active_workspace)
    }

    /// The first scratchpad container in the active workspace's floating list, which runs
    /// bottom to top.
    fn unfocused_scratchpad_floater(&self) -> Option<StackSlot<W::Id>> {
        let floating = self.active_workspace()?.floating();
        floating
            .stacking()
            .into_iter()
            .rev()
            .find(|slot| match slot {
                StackSlot::Window(window) => self.scratchpad.contains(window),
                StackSlot::Tree(root) => floating
                    .tree_window_ids(*root)
                    .is_some_and(|ids| ids.iter().any(|id| self.scratchpad.contains(id))),
            })
    }

    /// Exits the active workspace's fullscreen and any global fullscreen, then focuses and
    /// raises `floater` on the active workspace (`root_scratchpad_show`,
    /// sway/tree/root.c:157-204). For a group, focus goes to its focus-inactive view.
    fn focus_scratchpad_floater(&mut self, floater: StackSlot<W::Id>) {
        let Some(workspace) = self.active_workspace() else {
            return;
        };
        let view = match floater {
            StackSlot::Window(window) => Some(window),
            StackSlot::Tree(root) => workspace
                .floating()
                .tree(root)
                .and_then(|tree| tree.focus_inactive_window_of(root)),
        };
        let Some(view) = view else {
            return;
        };
        self.prepare_active_workspace_for_scratchpad_show();
        self.activate_window(&view);
    }

    /// The scratchpad window standing for the container that holds `window`:
    /// `window` itself, or the scratchpad view of the floating split it is
    /// in. Nothing when neither is a scratchpad container.
    pub fn scratchpad_representative(&self, window: &W::Id) -> Option<W::Id> {
        if self.scratchpad.contains(window) {
            return Some(window.clone());
        }
        self.workspaces().find_map(|(_, _, workspace)| {
            let floating = workspace.floating();
            let tree = floating.tree(floating.tree_root_for_window(window)?)?;
            tree.windows()
                .map(|(_, view)| view.id())
                .find(|id| self.scratchpad.contains(id))
                .cloned()
        })
    }

    /// Hides a visible scratchpad window on the way to showing it elsewhere.
    /// Sway's `root_scratchpad_show` moves it directly and leaves the
    /// scratchpad order alone (sway/tree/root.c:157-204), unlike a hide.
    fn hide_scratchpad_keeping_order(&mut self, window: &W::Id) {
        let order = self.scratchpad.order().to_vec();
        self.move_to_scratchpad(Some(window));
        let mut restored = order.clone();
        restored.extend(
            self.scratchpad
                .order()
                .iter()
                .filter(|id| !order.contains(id))
                .cloned(),
        );
        self.scratchpad.restore_order(restored);
    }

    /// Clears fullscreen on the active workspace and any global fullscreen
    /// before a scratchpad window appears, as sway's `root_scratchpad_show`
    /// does (sway/sway/tree/root.c:157-173). Returns the active workspace.
    fn prepare_active_workspace_for_scratchpad_show(&mut self) -> Option<WorkspaceId> {
        let active_workspace = self.active_workspace()?.id();
        for workspace in self.workspaces_mut() {
            let disables_fullscreen = workspace.id() == active_workspace
                || workspace.fullscreen_mode() == Some(tiling_tree::FullscreenMode::Global);
            if disables_fullscreen {
                workspace.disable_fullscreen();
            }
        }
        Some(active_workspace)
    }

    /// Shows the hidden scratchpad window at `index` floating on
    /// `active_workspace`, focused.
    fn show_scratchpad_tile(
        &mut self,
        index: usize,
        active_workspace: WorkspaceId,
    ) -> Option<W::Id> {
        // Find the destination before taking the window out of the scratchpad,
        // so a missing workspace leaves it hidden rather than dropping it.
        if !self
            .workspaces()
            .any(|(_, _, workspace)| workspace.id() == active_workspace)
        {
            return None;
        }
        let mut removed = self.scratchpad.show_tile(index)?;
        removed.is_floating = true;
        let shown = removed.tile.window().id().clone();
        let workspace = self.workspace_mut(active_workspace)?;
        workspace.remap_floating_position(&mut removed.tile, removed.floating_working_area);
        workspace.add_tile(
            removed.tile,
            WorkspaceAddWindowTarget::Auto,
            workspace::AddTileOptions {
                activate: ActivateWindow::Yes,
                is_floating: true,
            },
        );
        Some(shown)
    }

    /// Gives a view that a map-time rule hid in the scratchpad its committed
    /// size. Sway runs the criteria inside `view_map`, then the map commit's
    /// `handle_commit` finds the geometry new and resizes the floating view to
    /// it, keeping the content origin (sway/desktop/xdg_shell.c:319-326,
    /// `view_update_size`, sway/tree/view.c:1026-1031). The tile's stored
    /// position is its decorated origin, which the unchanged decorations keep.
    pub fn keep_committed_size_of_mapped_scratchpad_window(&mut self, window: &W::Id) {
        let Some(removed) = self
            .scratchpad
            .hidden_tiles_mut()
            .find(|removed| removed.tile.window().id() == window)
        else {
            return;
        };
        let size = removed.tile.window().size();
        if size.w > 0 && size.h > 0 {
            removed.tile.layers.floating_window_size = Some(size);
        }
    }

    pub fn scratchpad_tiles(&self) -> impl Iterator<Item = (&W, bool)> {
        self.scratchpad
            .hidden_tiles()
            .map(|removed| (removed.tile.window(), removed.tile.is_sticky))
    }

    /// Hidden scratchpad windows with their sticky flag and border style and
    /// stored thickness. Sway reports the thickness as `current_border_width`
    /// even under `border none` (`c->current.border_thickness`,
    /// sway/ipc-json.c:760-761).
    pub(crate) fn scratchpad_tiles_with_borders(
        &self,
    ) -> impl Iterator<Item = (&W, bool, (swayward_ipc::command::BorderStyle, u16))> {
        self.scratchpad.hidden_tiles().map(|removed| {
            let tile = &removed.tile;
            (tile.window(), tile.is_sticky, tile.sway_border_thickness())
        })
    }

    pub fn scratchpad_windows(&self) -> impl Iterator<Item = &W> {
        self.scratchpad.hidden_windows()
    }

    pub fn scratchpad_trees(
        &self,
    ) -> impl Iterator<Item = (tiling_tree::IpcNode<W::Id>, bool)> + '_ {
        self.scratchpad
            .hidden_trees()
            .map(|removed| (removed.ipc_tree(), removed.is_sticky()))
    }

    /// The splits of the first hidden scratchpad group whose tree, as
    /// [`Self::scratchpad_trees`] reports it, holds view `window`, in that
    /// tree's pre-order. Each group is walked once and none is serialized.
    pub fn hidden_scratchpad_group_splits(&self, window: &W::Id) -> Option<Vec<NodeId>> {
        self.scratchpad.hidden_trees().find_map(|removed| {
            let nodes = removed.tree.ipc_nodes();
            nodes
                .iter()
                .any(|(_, leaf)| *leaf == Some(window))
                .then(|| {
                    nodes
                        .iter()
                        .filter(|(_, leaf)| leaf.is_none())
                        .map(|(node, _)| *node)
                        .collect()
                })
        })
    }

    /// Whether view `window` is a hidden scratchpad group's representative
    /// in [`Self::scratchpad_tree_nodes`].
    pub fn represents_hidden_scratchpad_group(&self, window: &W::Id) -> bool {
        self.scratchpad
            .hidden_trees()
            .any(|removed| removed.window_ids().first() == Some(window))
    }

    /// Every window below a node in a hidden scratchpad group.
    pub fn hidden_scratchpad_node_windows(&self, node: NodeId) -> Option<Vec<W::Id>> {
        let tree = &self
            .scratchpad
            .hidden_trees()
            .find(|group| group.tree.contains(node))?
            .tree;
        Some(
            tree.windows()
                .filter(|(leaf, _)| tree.contains_node(node, *leaf))
                .map(|(_, window)| window.id().clone())
                .collect(),
        )
    }

    /// Each hidden scratchpad group with its representative window.
    /// Commands such as `scratchpad show` act on the whole group through it.
    pub(crate) fn scratchpad_tree_groups(
        &self,
    ) -> impl Iterator<Item = (&W::Id, &floating_tree::RemovedFloatingTree<W>)> + '_ {
        self.scratchpad
            .hidden_trees()
            .filter_map(|group| Some((group.window_ids().first()?, group)))
    }

    /// Every node of each hidden scratchpad group, with its representative window.
    ///
    /// Sway's criteria and GET_MARKS walk hidden scratchpad containers too
    /// (`sway/sway/tree/root.c:250-257`), so a mark on a hidden group still
    /// finds it.
    pub fn scratchpad_tree_nodes(&self) -> impl Iterator<Item = (NodeId, &W::Id)> + '_ {
        self.scratchpad_tree_groups().flat_map(|(window, group)| {
            group
                .ipc_tree()
                .nodes()
                .into_iter()
                .map(move |(node, _)| (node, window))
        })
    }

    /// Every scratchpad window, shown or hidden, in sway's `root->scratchpad`
    /// order.
    pub fn scratchpad_order(&self) -> &[W::Id] {
        self.scratchpad.order()
    }

    pub fn scratchpad_is_empty(&self) -> bool {
        self.scratchpad.is_empty()
    }

    pub fn is_scratchpad_window(&self, window: &W::Id) -> bool {
        self.scratchpad.contains(window)
    }

    pub fn window_is_on_visible_workspace(&self, window: &W::Id) -> bool {
        self.workspaces().any(|(monitor, index, workspace)| {
            workspace.has_window(window)
                && monitor.is_some_and(|monitor| monitor.active_workspace_idx() == index)
        })
    }

    pub fn is_scratchpad_hidden(&self, window: &W::Id) -> bool {
        self.scratchpad.hides(window)
    }

    /// Where view `window` stands relative to the hidden scratchpad, read
    /// from the live tree.
    pub fn window_scratchpad_place(&self, window: &W::Id) -> ScratchpadPlace {
        if self.scratchpad.tile_index(window).is_some() {
            return ScratchpadPlace::Hidden;
        }
        for removed in self.scratchpad.hidden_trees() {
            if let Some(root) = removed.tree.resident_root() {
                if removed
                    .tree
                    .window_for_node(root)
                    .is_some_and(|w| w.id() == window)
                {
                    return ScratchpadPlace::Hidden;
                }
                if removed.contains_window(window) {
                    return ScratchpadPlace::InHiddenGroup;
                }
                continue;
            }

            // Without a resident root, IPC reports the synthetic root instead.
            if !removed.contains_window(window) {
                continue;
            }
            let tree = removed.ipc_tree();
            let root_is_window = matches!(
                tree.nodes().first(),
                Some((node, tiling_tree::IpcNodeKind::Leaf))
                    if tree.window_for_node(*node) == Some(window)
            );
            return if root_is_window {
                ScratchpadPlace::Hidden
            } else {
                ScratchpadPlace::InHiddenGroup
            };
        }
        ScratchpadPlace::NotHidden
    }

    /// Where container `node` stands relative to the hidden scratchpad, read
    /// from the live tree.
    pub fn container_scratchpad_place(&self, node: NodeId) -> ScratchpadPlace {
        for removed in self.scratchpad.hidden_trees() {
            if let Some(root) = removed.tree.resident_root() {
                if node == root {
                    return ScratchpadPlace::Hidden;
                }
                if removed.tree.contains_node(root, node) {
                    return ScratchpadPlace::InHiddenGroup;
                }
                continue;
            }

            // Without a resident root, IPC reports the synthetic root instead.
            let nodes = removed.ipc_tree().nodes();
            match nodes.iter().position(|(id, _)| *id == node) {
                Some(0) => return ScratchpadPlace::Hidden,
                Some(_) => return ScratchpadPlace::InHiddenGroup,
                None => {}
            }
        }
        ScratchpadPlace::NotHidden
    }

    /// The other views in the floating split that holds scratchpad view
    /// `window`, or nothing when `window` is not a scratchpad view in a split.
    pub(super) fn scratchpad_split_siblings(&self, window: &W::Id) -> Vec<W::Id> {
        if !self.scratchpad.contains(window) {
            return Vec::new();
        }
        self.workspaces()
            .find_map(|(_, _, workspace)| {
                let floating = workspace.floating();
                let tree = floating.tree(floating.tree_root_for_window(window)?)?;
                Some(
                    tree.windows()
                        .map(|(_, view)| view.id().clone())
                        .filter(|id| id != window)
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    /// A view leaving a shown scratchpad split for a tiled slot is no
    /// scratchpad container. The split stays one while it keeps children;
    /// only a split the move empties is reaped and destroyed, which drops it
    /// from the scratchpad (`container_reap_empty`, `container_begin_destroy`,
    /// sway/tree/container.c:495-497, 508-524). `siblings` are the split's
    /// other views before the move: the first still floating takes over the
    /// split's place in the scratchpad order.
    pub(super) fn leave_scratchpad_split(&mut self, window: &W::Id, siblings: &[W::Id]) {
        let tiled = self
            .workspaces()
            .any(|(_, _, ws)| ws.has_window(window) && !ws.is_floating_for_ipc(window));
        if tiled {
            self.pass_scratchpad_place_to_sibling(window, siblings);
        }
    }

    /// Scratchpad view `window` left its floating split, by closing or by
    /// moving to a tiled slot. The split is the scratchpad container and
    /// stays one while it keeps children, so the first sibling still floating
    /// takes over the view's place in the scratchpad order. With no such
    /// sibling the container is gone and leaves the scratchpad
    /// (`container_begin_destroy`, sway/tree/container.c:495-497).
    pub(super) fn pass_scratchpad_place_to_sibling(&mut self, window: &W::Id, siblings: &[W::Id]) {
        let heir = siblings.iter().find(|sibling| {
            self.workspaces()
                .any(|(_, _, ws)| ws.floating_tree_root_for_window(sibling).is_some())
        });
        match heir {
            Some(heir) if !self.scratchpad.contains(heir) => {
                self.scratchpad.pass_place(window, heir);
            }
            _ => self.scratchpad.forget(window),
        }
    }

    /// Returning a container to tiling removes it from the scratchpad
    /// (sway/tree/container.c:990-994). A view inside a floating split is
    /// still floating: `floating enable` on it is a no-op on the split
    /// (sway/commands/floating.c:40-51), which keeps its scratchpad place.
    pub(super) fn forget_scratchpad_window_if_tiled(&mut self, window: &W::Id) {
        if !self.scratchpad.contains(window) {
            return;
        }
        let tiled = self
            .workspaces()
            .any(|(_, _, ws)| ws.has_window(window) && !ws.is_floating_for_ipc(window));
        if tiled {
            self.scratchpad.forget(window);
        }
    }
}
