//! Workspace state as sway's IPC reports it.

use std::collections::HashSet;
use std::hash::Hash;

use super::*;
use crate::layout::tiling_tree::{FullscreenMode, IpcNode};

impl<W: LayoutElement> Workspace<W> {
    pub fn window_border(
        &self,
        window: &W::Id,
    ) -> Option<(swayward_ipc::command::BorderStyle, u16)> {
        self.tiles()
            .find(|tile| tile.window().id() == window)
            .map(|tile| tile.sway_border())
    }

    /// See [`FloatingLayout::use_client_decorations_from_map`].
    pub fn use_floating_client_decorations_from_map(&mut self, window: &W::Id) {
        self.floating.use_client_decorations_from_map(window);
    }

    pub fn set_window_border(
        &mut self,
        window: &W::Id,
        style: swayward_ipc::command::BorderStyle,
        width: Option<u16>,
    ) -> Result<(), &'static str> {
        let changed = if self.floating.has_window(window) {
            self.floating.set_window_border(window, style, width)
                || self.floating.set_tree_window_border(window, style, width)
        } else {
            self.tiling.set_window_border(window, style, width)
        };
        changed
            .then_some(())
            .ok_or("This window doesn't support client side decorations")
    }

    pub fn is_floating_for_ipc(&self, id: &W::Id) -> bool {
        self.floating.has_window(id)
            || self
                .tiling
                .tiles()
                .any(|tile| tile.window().id() == id && restores_floating_for_ipc(tile))
    }

    pub fn ipc_tiling_tree(&self) -> IpcNode<W::Id>
    where
        W::Id: Eq + Hash,
    {
        self.ipc_tiling_snapshot().0
    }

    pub(crate) fn ipc_tiling_snapshot(&self) -> (IpcNode<W::Id>, HashSet<&W::Id>)
    where
        W::Id: Eq + Hash,
    {
        let restored = self.ipc_restored_floating_windows();
        let mut tree = self.tiling.ipc_tree();
        // Tiling and floating own disjoint leaves. Only the fullscreen tiles
        // that will return to floating belong on the IPC floating list.
        tree.retain_leaves(&|window| !restored.contains(window));
        (tree, restored)
    }

    pub(crate) fn ipc_restored_floating_windows(&self) -> HashSet<&W::Id>
    where
        W::Id: Eq + Hash,
    {
        self.tiling
            .tiles()
            .filter(|tile| restores_floating_for_ipc(tile))
            .map(|tile| tile.window().id())
            .collect()
    }

    /// Standalone floating views, followed by tiled fullscreen views that
    /// sway leaves on its floating list. Group children are not roots.
    pub(crate) fn ipc_floating_windows<'a>(
        &'a self,
        restored: &'a HashSet<&W::Id>,
    ) -> impl Iterator<
        Item = (
            &'a Tile<W>,
            swayward_ipc::WindowLayout,
            bool,
            Option<FullscreenMode>,
        ),
    > + 'a
    where
        W::Id: Eq + Hash,
    {
        let fullscreen = (!restored.is_empty())
            .then(|| self.tiling.fullscreen_node())
            .flatten();
        let mode = fullscreen.and_then(|id| self.tiling.fullscreen_mode(id));
        let fullscreen_windows = fullscreen
            .into_iter()
            .flat_map(|id| self.tiling.leaf_tiles_in(id))
            .map(|(_, tile)| tile.window().id())
            .collect::<HashSet<_>>();
        self.floating
            .tiles_with_ipc_layouts()
            .map(|(tile, layout)| (tile, layout, tile.is_sticky, None))
            .chain(
                (!restored.is_empty())
                    .then(|| self.tiling.tiles_with_ipc_layouts())
                    .into_iter()
                    .flatten()
                    .filter(move |(tile, _)| restored.contains(tile.window().id()))
                    .map(move |(tile, layout)| {
                        let mode = mode.filter(|_| fullscreen_windows.contains(tile.window().id()));
                        (tile, layout, tile.is_sticky, mode)
                    }),
            )
    }

    pub fn ipc_floating_trees(
        &self,
    ) -> impl Iterator<Item = (NodeId, crate::layout::tiling_tree::IpcNode<W::Id>, bool)> + '_ {
        self.floating.ipc_trees()
    }

    /// The offset GET_TREE applies to a floating root's descendants while
    /// sway would not have re-arranged them, because the workspace holds a
    /// fullscreen container (sway/sway/tree/arrange.c:310-321).
    pub(crate) fn floating_tree_ipc_shifts(
        &self,
    ) -> impl Iterator<Item = (NodeId, Point<f64, Logical>)> + '_ {
        let origin = self.fullscreen_window().and_then(|_| {
            self.output
                .as_ref()
                .map(|output| output.current_location().to_f64())
        });
        origin
            .into_iter()
            .flat_map(|origin| self.floating.tree_ipc_shifts(origin))
    }
}

fn restores_floating_for_ipc<W: LayoutElement>(tile: &Tile<W>) -> bool {
    tile.restore_to_floating && tile.window().pending_sizing_mode().is_fullscreen()
}
