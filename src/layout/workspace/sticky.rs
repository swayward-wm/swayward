//! Sticky floating windows and trees, which follow the visible workspace.

use super::*;

/// Whether a sticky carry rescales the stored floating positions into the receiving
/// workspace's working area.
///
/// Only a carry that crosses outputs needs it: within one output both workspaces share a
/// working area, and rescaling would move floaters that sway leaves alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StickyRemap {
    /// Keep the stored positions as they are.
    Keep,
    /// Rescale them into the receiving workspace's working area.
    ToWorkingArea,
}

impl StickyRemap {
    fn remaps(self) -> bool {
        self == StickyRemap::ToWorkingArea
    }
}

/// The sticky floaters one workspace hands to another.
///
/// A sticky container is a child of whichever workspace is visible on its output, so every
/// path that changes which workspace that is re-parents them: a workspace switch
/// (`seat_set_workspace_focus`, sway/sway/input/seat.c:1209-1221), an output losing its
/// workspaces (`output_evacuate`, sway/sway/tree/output.c:206-249) and `sticky enable`
/// itself (sway/sway/commands/sticky.c:28-36). Collecting both halves of the transfer here
/// keeps the three paths from drifting apart: the floating groups and the lone views come
/// off the source in one order, and the receiving side differs only in the ways named by
/// [`StickyRemap`] and the activation it passes.
pub struct StickyCarry<W: LayoutElement> {
    trees: Vec<RemovedFloatingTree<W>>,
    tiles: Vec<RemovedTile<W>>,
    orphaned_global: Option<W::Id>,
}

impl<W: LayoutElement> StickyCarry<W> {
    /// Takes every sticky floater off `source`.
    ///
    /// The groups go first: a sticky group can itself hold the orphaned `fullscreen global`
    /// view, and taking the lone views would drop the view the orphan names.
    ///
    /// Taking both kinds before handing either over is not the interleaving the open-coded
    /// callers had, which added the groups to the target between the two takes. The two are
    /// the same because the take only touches `source` and the hand-over only touches the
    /// target, and the two are always distinct workspaces: a hand-over to the workspace a
    /// floater already sits on would re-add it, so every caller rules that out first. In
    /// particular nothing the take reads — `floating`, `tiling`, the fullscreen window and
    /// the hidden-under-fullscreen set — can be reached from the target, and no output
    /// event crosses between them either: `output_leave` names `source`'s output and
    /// `output_enter` the target's, so each window still sees its own events in order.
    /// `remove_output_carries_a_sticky_group_and_a_sticky_tile_together` covers the one
    /// caller that hands over both kinds at once.
    pub fn take_from(source: &mut Workspace<W>) -> Self {
        let trees = source.take_sticky_trees();
        let orphaned_global = source
            .global_fullscreen_orphaned()
            .then(|| source.fullscreen_window().cloned())
            .flatten();
        let tiles = source.take_sticky_tiles();
        Self {
            trees,
            tiles,
            orphaned_global,
        }
    }

    /// A `fullscreen global` view the source workspace left orphaned; see
    /// [`crate::layout::tiling_tree::TilingTree::arrive_orphaned_global_fullscreen`].
    pub fn orphaned_global(&self) -> Option<&W::Id> {
        self.orphaned_global.as_ref()
    }

    /// Hands the carried floaters to `target`, with `activate` as the activation each
    /// carried view is added with.
    pub fn give_to(self, target: &mut Workspace<W>, remap: StickyRemap, activate: ActivateWindow) {
        for removed in self.trees {
            target.add_floating_tree(removed, remap.remaps());
        }
        for mut removed in self.tiles {
            if remap.remaps() {
                target.remap_floating_position(&mut removed.tile, removed.floating_working_area);
            }
            target.add_tile(
                removed.tile,
                WorkspaceAddWindowTarget::Auto,
                AddTileOptions {
                    activate,
                    is_floating: true,
                },
            );
        }
    }
}

impl<W: LayoutElement> Workspace<W> {
    pub fn has_non_sticky_windows(&self) -> bool {
        // A sticky fullscreen floating view sits in the tiling tree but is a sticky floater
        // to `workspace_is_empty` (sway/sway/tree/workspace.c:752-764).
        let only_sticky_fullscreen_floating = self.tiling.tiles().next().is_some()
            && self
                .tiling
                .tiles()
                .all(|tile| tile.is_sticky && self.is_floating_for_ipc(tile.window().id()));
        (!self.tiling.is_empty() && !only_sticky_fullscreen_floating)
            || self.has_non_sticky_floating()
    }

    /// Whether a floater that does not follow the visible workspace lives
    /// here (`workspace_is_empty`, sway/sway/tree/workspace.c:752-764).
    pub fn has_non_sticky_floating(&self) -> bool {
        self.floating.tiles().any(|tile| !tile.is_sticky)
            || self
                .floating
                .tree_roots()
                .any(|root| !self.floating.tree_is_sticky(root))
    }

    pub fn is_window_sticky(&self, window: &W::Id) -> bool {
        self.floating.window_is_sticky(window)
            || self
                .tiles()
                .find(|tile| tile.window().id() == window)
                .is_some_and(|tile| tile.is_sticky)
    }

    /// Sets sticky on a split container that is not a floating root; sway stores the flag on
    /// every container, and it only takes effect once the container becomes floating.
    pub fn set_split_sticky(&mut self, id: NodeId, value: &str) -> bool {
        let tree = if self.tiling.is_split(id) {
            &mut self.tiling
        } else {
            match self
                .floating
                .tree_root_for_node(id)
                .filter(|root| *root != id)
            {
                Some(root) => match self.floating.tree_mut(root) {
                    Some(tree) => tree,
                    None => return false,
                },
                None => return false,
            }
        };
        let sticky = swayward_ipc::command::parse_boolean(value, tree.is_split_sticky(id));
        tree.set_split_sticky(id, sticky)
    }

    pub fn set_window_sticky(&mut self, window: &W::Id, sticky: bool) -> bool {
        if self.floating.tree_root_for_window(window).is_some() {
            return self.floating.set_window_sticky(window, sticky);
        }
        let Some(tile) = self.tiles_mut().find(|tile| tile.window().id() == window) else {
            return false;
        };
        tile.is_sticky = sticky;
        true
    }

    pub fn set_floating_tree_sticky(&mut self, root: NodeId, sticky: bool) -> bool {
        self.floating.set_tree_sticky(root, sticky)
    }

    pub fn take_sticky_trees(&mut self) -> Vec<RemovedFloatingTree<W>> {
        let removed = self.floating.take_sticky_trees();
        if self.floating.is_empty() {
            self.layer_focus.select_tiling();
        }
        removed
    }

    /// Removes the sticky floating views, including a fullscreen floating view, which
    /// lives in the tiling tree but is in sway's `workspace->floating` list and so is
    /// carried by `container_is_sticky` (`sway/sway/input/seat.c:1209-1221`).
    pub fn take_sticky_tiles(&mut self) -> Vec<RemovedTile<W>> {
        let floating = self.floating.tiles().filter(|tile| {
            tile.is_sticky && self.floating.window_is_floating_root(tile.window().id())
        });
        let fullscreen_floating = self
            .tiling
            .tiles()
            .filter(|tile| tile.is_sticky && self.is_floating_for_ipc(tile.window().id()));
        let ids = floating
            .chain(fullscreen_floating)
            .map(|tile| tile.window().id().clone())
            .collect::<Vec<_>>();
        let carries_fullscreen = self
            .tiling
            .fullscreen_window()
            .is_some_and(|window| ids.contains(window));
        let hidden = carries_fullscreen.then(|| self.tiling.hidden_under_fullscreen());
        let removed = ids
            .iter()
            .map(|id| self.remove_tile(id, Transaction::new()))
            .collect();
        if let Some(hidden) = hidden {
            self.tiling.keep_unarranged_after_sticky_carry(hidden);
        }
        removed
    }
}
