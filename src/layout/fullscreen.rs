//! Sway fullscreen modes on windows and tiling containers.

use super::*;

impl<W: LayoutElement> Layout<W> {
    pub fn focused_fullscreen_mode(&self) -> Option<tiling_tree::FullscreenMode> {
        self.active_workspace().and_then(Workspace::fullscreen_mode)
    }

    pub fn focused_container_fullscreen_mode(&self) -> Option<tiling_tree::FullscreenMode> {
        self.active_workspace()
            .and_then(Workspace::focused_container_fullscreen_mode)
    }

    /// Sway's `root->fullscreen_global` is set. A global fullscreen view a
    /// `layout` wrap detached keeps mode 2 but no longer counts
    /// (sway/tree/workspace.c:898-910, sway/tree/container.c:1440-1446).
    pub fn global_fullscreen_active(&self) -> bool {
        self.workspaces().any(|(_, _, workspace)| {
            workspace.fullscreen_mode() == Some(tiling_tree::FullscreenMode::Global)
                && !workspace.global_fullscreen_orphaned()
        })
    }

    /// The fullscreen mode a window's own container holds, sway's
    /// `container->pending.fullscreen_mode`. A child of a fullscreen split
    /// holds none (`container_replace`, sway/tree/container.c:1471-1503).
    pub fn window_own_fullscreen_mode(&self, id: &W::Id) -> Option<tiling_tree::FullscreenMode> {
        self.workspaces().find_map(|(_, _, workspace)| {
            match workspace.tiling().node_for_window(id) {
                Some(node) => workspace.tiling().fullscreen_mode(node),
                None => workspace.floating().window_own_fullscreen_mode(id),
            }
        })
    }

    /// [`Self::window_own_fullscreen_mode`] for a split container.
    pub fn node_own_fullscreen_mode(
        &self,
        workspace_id: WorkspaceId,
        node: NodeId,
    ) -> Option<tiling_tree::FullscreenMode> {
        let workspace = self.workspace(workspace_id)?;
        if workspace.tiling().contains(node) {
            workspace.tiling().fullscreen_mode(node)
        } else {
            workspace.floating().node_own_fullscreen_mode(node)
        }
    }

    pub fn set_focused_fullscreen_mode(&mut self, mode: Option<tiling_tree::FullscreenMode>) {
        if mode.is_some() {
            for workspace in self.workspaces_mut() {
                if workspace.fullscreen_mode() == Some(tiling_tree::FullscreenMode::Global) {
                    workspace.disable_fullscreen();
                    break;
                }
            }
        }
        if let Some(workspace) = self.active_workspace_mut() {
            workspace.set_focused_fullscreen(mode);
        }
    }

    pub fn tiling_node_fullscreen_mode(
        &self,
        workspace_id: WorkspaceId,
        node: NodeId,
    ) -> Option<Option<tiling_tree::FullscreenMode>> {
        let workspace = self.workspace(workspace_id)?;
        workspace
            .tiling()
            .contains(node)
            .then(|| workspace.tiling().fullscreen_mode(node))
    }

    pub fn set_tiling_node_fullscreen_mode(
        &mut self,
        workspace_id: WorkspaceId,
        node: NodeId,
        mode: Option<tiling_tree::FullscreenMode>,
    ) {
        if mode.is_some() {
            for workspace in self.workspaces_mut() {
                if workspace.fullscreen_mode() == Some(tiling_tree::FullscreenMode::Global) {
                    workspace.disable_fullscreen();
                    break;
                }
            }
        }
        if let Some(workspace) = self.workspace_mut(workspace_id) {
            if mode == Some(tiling_tree::FullscreenMode::Workspace) {
                workspace.end_floating_fullscreen_for_tiling();
            }
            workspace.tiling_mut().set_node_fullscreen(node, mode);
        }
        if mode == Some(tiling_tree::FullscreenMode::Global) {
            let target = self
                .workspace(workspace_id)
                .and_then(|workspace| workspace.fullscreen_window().cloned());
            if let Some(window) = target {
                self.activate_window(&window);
            }
        }
    }

    /// [`Self::set_fullscreen_mode`] for a container of a floating group.
    pub fn set_floating_node_fullscreen_mode(
        &mut self,
        workspace_id: WorkspaceId,
        node: NodeId,
        mode: Option<tiling_tree::FullscreenMode>,
    ) {
        if mode.is_some() {
            for workspace in self.workspaces_mut() {
                if workspace.fullscreen_mode() == Some(tiling_tree::FullscreenMode::Global) {
                    workspace.disable_fullscreen();
                    break;
                }
            }
        }
        if mode == Some(tiling_tree::FullscreenMode::Global) {
            let window = self
                .workspace(workspace_id)
                .and_then(|workspace| workspace.floating_node_active_window(node).cloned());
            if let Some(window) = window {
                self.activate_window(&window);
            }
        }
        if let Some(workspace) = self.workspace_mut(workspace_id) {
            workspace.set_floating_node_fullscreen(node, mode);
        }
    }

    /// `fullscreen disable` on a floating view, which moves no focus.
    pub fn disable_floating_window_fullscreen(&mut self, id: &W::Id) {
        if let Some(workspace) = self.workspace_with_window_mut(id) {
            workspace.set_fullscreen(id, false);
        }
    }

    pub fn fullscreen_mode(&self, id: &W::Id) -> Option<tiling_tree::FullscreenMode> {
        self.workspaces()
            .find_map(|(_, _, workspace)| workspace.fullscreen_mode_for_window(id))
    }

    pub fn set_fullscreen_mode(&mut self, id: &W::Id, mode: Option<tiling_tree::FullscreenMode>) {
        if mode.is_some() {
            for workspace in self.workspaces_mut() {
                if workspace.fullscreen_mode() == Some(tiling_tree::FullscreenMode::Global) {
                    workspace.disable_fullscreen();
                    break;
                }
            }
        }
        if mode == Some(tiling_tree::FullscreenMode::Global) {
            self.activate_window(id);
        }
        if let Some(workspace) = self.workspace_with_window_mut(id) {
            workspace.activate_window(id);
            if workspace.is_floating(id) {
                workspace.set_window_fullscreen(id, mode);
                workspace.activate_window(id);
                if mode == Some(tiling_tree::FullscreenMode::Global) {
                    workspace.set_focused_fullscreen(mode);
                }
            } else {
                workspace.set_focused_fullscreen(mode);
            }
        }
    }
}
