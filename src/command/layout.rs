use swayward_ipc::CommandOutcome;

use super::{failure, tiling_target, CommandTarget, Layout, LayoutToggle, Toggle};
use crate::layout::tiling_tree::{FullscreenMode, NodeId};
use crate::layout::workspace::WorkspaceId;
use crate::layout::NodeRemap;
use crate::swayward::State;

fn remap_marks(state: &mut State, remapped: Option<(WorkspaceId, NodeRemap)>) {
    if let Some((_, remapped)) = remapped {
        state.swayward.remap_container_marks(remapped);
    }
}

const LAYOUT_SYNTAX: &str = "Expected 'layout default|tabbed|stacking|splitv|splith' or 'layout toggle [split|all]' or 'layout toggle [split|tabbed|stacking|splitv|splith] [split|tabbed|stacking|splitv|splith]...'";

fn reject_floating(state: &State) -> Result<(), CommandOutcome> {
    if state
        .swayward
        .layout
        .active_workspace()
        .is_some_and(|workspace| {
            workspace.floating_is_active() && !workspace.focused_floating_tree_child()
                || workspace.active_floating_is_fullscreen()
        })
    {
        Err(failure("Unable to change layout of floating windows"))
    } else {
        Ok(())
    }
}

pub(super) fn default(state: &mut State) -> Result<(), CommandOutcome> {
    reject_floating(state)?;
    let Some(remapped) = state.swayward.layout.restore_focused_split_layout() else {
        return Err(swayward_ipc::command::parse_error(LAYOUT_SYNTAX));
    };
    remap_marks(state, Some(remapped));
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn toggle(state: &mut State, cycle: &LayoutToggle) -> Result<(), CommandOutcome> {
    reject_floating(state)?;
    let remapped = state.swayward.layout.toggle_focused_layout(cycle);
    remap_marks(state, remapped);
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn set(state: &mut State, layout: Layout) -> Result<(), CommandOutcome> {
    reject_floating(state)?;
    let remapped = match layout {
        Layout::SplitH => state
            .swayward
            .layout
            .set_focused_layout(crate::layout::tiling_tree::Layout::SplitH),
        Layout::SplitV => state
            .swayward
            .layout
            .set_focused_layout(crate::layout::tiling_tree::Layout::SplitV),
        Layout::Tabbed => state
            .swayward
            .layout
            .set_focused_layout(crate::layout::tiling_tree::Layout::Tabbed),
        Layout::Stacked => state
            .swayward
            .layout
            .set_focused_layout(crate::layout::tiling_tree::Layout::Stacked),
        Layout::ToggleSplit => state.swayward.layout.toggle_focused_layout_split(),
    };
    remap_marks(state, remapped);
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn split(state: &mut State, layout: Option<Layout>) -> Result<(), CommandOutcome> {
    match layout {
        Some(Layout::SplitH) => state
            .swayward
            .layout
            .split_focused(crate::layout::tiling_tree::Layout::SplitH),
        Some(Layout::SplitV) => state
            .swayward
            .layout
            .split_focused(crate::layout::tiling_tree::Layout::SplitV),
        Some(Layout::ToggleSplit) => state.swayward.layout.toggle_focused_split(),
        None => {
            let remapped = state.swayward.layout.flatten_focused_parent();
            if remapped.is_none() {
                return Err(failure(
                    "Can only flatten a child container with no siblings",
                ));
            }
            remap_marks(state, remapped);
        }
        Some(Layout::Tabbed | Layout::Stacked) => return Err(failure("invalid split layout")),
    }
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn split_targeted(
    state: &mut State,
    target: CommandTarget,
    layout: Option<Layout>,
) -> Result<(), CommandOutcome> {
    if let Some(result) = split_floating_targeted(state, target, layout) {
        return result;
    }
    let (workspace, node) = tiling_target(state, target, "Unable to split floating windows")?;
    let changed = match layout {
        Some(Layout::SplitH) => state.swayward.layout.split_tiling_node(
            workspace,
            node,
            crate::layout::tiling_tree::Layout::SplitH,
        ),
        Some(Layout::SplitV) => state.swayward.layout.split_tiling_node(
            workspace,
            node,
            crate::layout::tiling_tree::Layout::SplitV,
        ),
        Some(Layout::ToggleSplit) => state
            .swayward
            .layout
            .toggle_tiling_node_split(workspace, node),
        None => {
            let remapped = state
                .swayward
                .layout
                .flatten_tiling_node_parent(workspace, node);
            if remapped.is_none() {
                return Err(failure(
                    "Can only flatten a child container with no siblings",
                ));
            }
            remap_marks(state, remapped);
            true
        }
        Some(Layout::Tabbed | Layout::Stacked) => return Err(failure("invalid split layout")),
    };
    if !changed {
        return Err(failure("No matching node."));
    }
    state.swayward.queue_redraw_all();
    Ok(())
}

/// A criteria `split` naming a container in the floating layer, which sway splits like any
/// other (`do_split`, sway/commands/split.c:12-33). `None` when the target is not floating.
fn split_floating_targeted(
    state: &mut State,
    target: CommandTarget,
    layout: Option<Layout>,
) -> Option<Result<(), CommandOutcome>> {
    let layout = match layout {
        Some(Layout::SplitH) => Some(crate::layout::tiling_tree::Layout::SplitH),
        Some(Layout::SplitV) => Some(crate::layout::tiling_tree::Layout::SplitV),
        Some(Layout::ToggleSplit) => None,
        None => return flatten_floating_targeted(state, target),
        // The rest are parse errors and take the tiling path.
        _ => return None,
    };
    let layout_state = &mut state.swayward.layout;
    let changed = match target {
        CommandTarget::Container(workspace, node) => {
            let in_group = layout_state
                .workspace(workspace)
                .is_some_and(|ws| ws.floating().tree_root_for_node(node).is_some());
            if !in_group {
                return None;
            }
            layout_state.split_floating_target(workspace, None, Some(node), layout)
        }
        CommandTarget::Window(window) => {
            let window = super::mapped_window(state, window)?;
            let layout_state = &mut state.swayward.layout;
            let workspace = layout_state.floating_workspace_for_window(&window)?;
            layout_state.split_floating_target(workspace, Some(&window), None, layout)
        }
    };
    if !changed {
        return Some(Err(failure("No matching node.")));
    }
    state.swayward.queue_redraw_all();
    Some(Ok(()))
}

/// A criteria `split none` naming a container in a floating group, which sway flattens like
/// any other (`do_unsplit`, sway/commands/split.c:35-50). `None` when the target is not in a
/// group.
fn flatten_floating_targeted(
    state: &mut State,
    target: CommandTarget,
) -> Option<Result<(), CommandOutcome>> {
    let layout_state = &mut state.swayward.layout;
    let remapped = match target {
        CommandTarget::Container(workspace, node) => {
            let in_group = layout_state
                .workspace(workspace)
                .is_some_and(|ws| ws.floating().tree_root_for_node(node).is_some());
            if !in_group {
                return None;
            }
            layout_state.flatten_floating_target(workspace, None, Some(node))
        }
        CommandTarget::Window(window) => {
            let window = super::mapped_window(state, window)?;
            let layout_state = &mut state.swayward.layout;
            let workspace = layout_state.floating_workspace_for_window(&window)?;
            layout_state.flatten_floating_target(workspace, Some(&window), None)
        }
    };
    if remapped.is_none() {
        return Some(Err(failure(
            "Can only flatten a child container with no siblings",
        )));
    }
    remap_marks(state, remapped);
    state.swayward.queue_redraw_all();
    Some(Ok(()))
}

pub(super) fn fullscreen(state: &mut State, mode: Toggle, global: bool) {
    let floating_root = state
        .swayward
        .layout
        .active_workspace()
        .and_then(crate::layout::workspace::Workspace::focused_floating_tree_root);
    let current = state.swayward.layout.focused_container_fullscreen_mode();
    let fullscreen = requested_fullscreen(current, mode, global);
    state
        .swayward
        .layout
        .set_focused_fullscreen_mode(fullscreen);
    if let Some(root) = floating_root {
        state.ipc_refresh_layout();
        state.ipc_emit_window_change(
            "fullscreen_mode",
            crate::ipc::tree::container_id(root),
            |_| {},
        );
    }
    state.swayward.queue_redraw_all();
}

const FLOATING_LAYOUT: &str = "Unable to change layout of floating windows";

/// The tiled container a criteria `layout` names. Sway refuses a floating one, which includes
/// a fullscreen floater swayward parks in the tiling tree (`container_is_floating`,
/// sway/commands/layout.c:134-137).
fn layout_target(
    state: &State,
    target: CommandTarget,
) -> Result<(WorkspaceId, NodeId), CommandOutcome> {
    let (workspace, node) = tiling_target(state, target, FLOATING_LAYOUT)?;
    if let CommandTarget::Window(window) = target {
        let parked = super::mapped_window(state, window).is_some_and(|window| {
            state
                .swayward
                .layout
                .workspace(workspace)
                .is_some_and(|workspace| workspace.window_is_fullscreen_floating(&window))
        });
        if parked {
            return Err(failure(FLOATING_LAYOUT));
        }
    }
    Ok((workspace, node))
}

/// A criteria `layout` on a container inside a floating group. Only the group's root is
/// floating, so sway runs the command on the parent of any other like on a tiled container
/// (sway/commands/layout.c:134-157). `None` when the target is not in a group.
fn floating_group_targeted(
    state: &mut State,
    target: CommandTarget,
    f: impl FnOnce(
        &mut crate::layout::tiling_tree::TilingTree<crate::window::Mapped>,
        NodeId,
    ) -> Option<NodeRemap>,
) -> Option<Result<(), CommandOutcome>> {
    let (workspace, node) = floating_group_node(state, target)?;
    let Some(remapped) = state
        .swayward
        .layout
        .in_floating_group_below_root(workspace, node, f)
    else {
        return Some(Err(failure(FLOATING_LAYOUT)));
    };
    let Some(remapped) = remapped else {
        return Some(Err(swayward_ipc::command::parse_error(LAYOUT_SYNTAX)));
    };
    remap_marks(state, Some((workspace, remapped)));
    state.swayward.queue_redraw_all();
    Some(Ok(()))
}

pub(super) fn targeted(
    state: &mut State,
    target: CommandTarget,
    layout: Layout,
) -> Result<(), CommandOutcome> {
    let layout = match layout {
        Layout::SplitH => crate::layout::tiling_tree::Layout::SplitH,
        Layout::SplitV => crate::layout::tiling_tree::Layout::SplitV,
        Layout::Tabbed => crate::layout::tiling_tree::Layout::Tabbed,
        Layout::Stacked => crate::layout::tiling_tree::Layout::Stacked,
        Layout::ToggleSplit => return Err(failure("targeted toggle split is not implemented yet")),
    };
    if let Some(result) = floating_group_targeted(state, target, |tree, node| {
        tree.set_target_layout(node, layout)
    }) {
        return result;
    }
    let (workspace, node) = layout_target(state, target)?;
    let remapped = state
        .swayward
        .layout
        .set_tiling_target_layout(workspace, node, layout);
    if remapped.is_none() {
        return Err(failure("No matching node."));
    }
    remap_marks(state, remapped);
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn toggle_targeted(
    state: &mut State,
    target: CommandTarget,
    toggle: &LayoutToggle,
) -> Result<(), CommandOutcome> {
    if let Some(result) = floating_group_targeted(state, target, |tree, node| {
        tree.toggle_target_layout(node, toggle)
    }) {
        return result;
    }
    let (workspace, node) = layout_target(state, target)?;
    let remapped = state
        .swayward
        .layout
        .toggle_tiling_target_layout(workspace, node, toggle);
    if remapped.is_none() {
        return Err(failure("No matching node."));
    }
    remap_marks(state, remapped);
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn default_targeted(
    state: &mut State,
    target: CommandTarget,
) -> Result<(), CommandOutcome> {
    // `remap_marks` must run even when nothing was restored, so the parse error is
    // reported after the flatten like on the tiling path.
    let mut restored = true;
    if let Some(result) = floating_group_targeted(state, target, |tree, node| {
        let (ok, remapped) = tree.restore_target_layout(node)?;
        restored = ok;
        Some(remapped)
    }) {
        return result.and_then(|()| {
            if restored {
                Ok(())
            } else {
                Err(swayward_ipc::command::parse_error(LAYOUT_SYNTAX))
            }
        });
    }
    let (workspace, node) = layout_target(state, target)?;
    let Some((restored, remapped)) = state
        .swayward
        .layout
        .restore_tiling_target_layout(workspace, node)
    else {
        return Err(failure("No matching node."));
    };
    remap_marks(state, Some(remapped));
    if !restored {
        return Err(swayward_ipc::command::parse_error(LAYOUT_SYNTAX));
    }
    state.swayward.queue_redraw_all();
    Ok(())
}

/// The mode `fullscreen` asks of a container whose own mode is `current`
/// (sway/commands/fullscreen.c:33-52).
fn requested_fullscreen(
    current: Option<FullscreenMode>,
    mode: Toggle,
    global: bool,
) -> Option<FullscreenMode> {
    let enabled = match mode {
        Toggle::Enable => true,
        Toggle::Disable => false,
        Toggle::Toggle => current.is_none(),
    };
    enabled.then_some(if global {
        FullscreenMode::Global
    } else {
        FullscreenMode::Workspace
    })
}

/// The container `target` names in a floating group, its root included.
fn floating_group_node(state: &State, target: CommandTarget) -> Option<(WorkspaceId, NodeId)> {
    let layout = &state.swayward.layout;
    match target {
        CommandTarget::Container(workspace, node) => layout
            .workspace(workspace)?
            .floating()
            .tree_root_for_node(node)
            .map(|_| (workspace, node)),
        CommandTarget::Window(window) => {
            let window = super::mapped_window(state, window)?;
            layout.workspaces().find_map(|(_, _, workspace)| {
                let floating = workspace.floating();
                let root = floating.tree_root_for_window(&window)?;
                let node = floating.tree(root)?.node_for_window(&window)?;
                Some((workspace.id(), node))
            })
        }
    }
}

/// A criteria `fullscreen` naming a container in the floating layer: a view standing alone,
/// one already fullscreen, or any container of a floating group. `None` when the target is
/// not floating.
fn fullscreen_floating_targeted(
    state: &mut State,
    target: CommandTarget,
    mode: Toggle,
    global: bool,
) -> Option<Result<(), CommandOutcome>> {
    if let Some((workspace, node)) = floating_group_node(state, target) {
        let layout = &mut state.swayward.layout;
        let current = layout.node_own_fullscreen_mode(workspace, node);
        let requested = requested_fullscreen(current, mode, global);
        if requested != current {
            layout.set_floating_node_fullscreen_mode(workspace, node, requested);
            // The event diff covers views only.
            if let CommandTarget::Container(..) = target {
                state.ipc_refresh_layout();
                state.ipc_emit_window_change(
                    "fullscreen_mode",
                    crate::ipc::tree::container_id(node),
                    |_| {},
                );
            }
            state.swayward.queue_redraw_all();
        }
        return Some(Ok(()));
    }
    let CommandTarget::Window(window) = target else {
        return None;
    };
    let window = super::mapped_window(state, window)?;
    let layout = &mut state.swayward.layout;
    let floating = layout.workspaces().any(|(_, _, workspace)| {
        workspace.floating().has_window(&window) || workspace.window_is_fullscreen_floating(&window)
    });
    if !floating {
        return None;
    }
    let current = layout.window_own_fullscreen_mode(&window);
    let requested = requested_fullscreen(current, mode, global);
    // Sway returns before it touches focus when the mode is the one the container has
    // (`container_set_fullscreen`, sway/tree/container.c:1313-1317).
    if requested != current {
        if requested.is_some() {
            layout.set_fullscreen_mode(&window, requested);
        } else {
            // Leaving fullscreen moves no focus (`container_fullscreen_disable`,
            // sway/tree/container.c:1261-1311).
            layout.disable_floating_window_fullscreen(&window);
        }
        state.swayward.queue_redraw_all();
    }
    Some(Ok(()))
}

pub(super) fn fullscreen_targeted(
    state: &mut State,
    target: CommandTarget,
    mode: Toggle,
    global: bool,
) -> Result<(), CommandOutcome> {
    if let Some(result) = fullscreen_floating_targeted(state, target, mode, global) {
        return result;
    }
    let (workspace, node) = tiling_target(state, target, "command requires a tiling target")?;
    let current = state
        .swayward
        .layout
        .tiling_node_fullscreen_mode(workspace, node)
        .ok_or_else(|| failure("No matching node."))?;
    let mode = requested_fullscreen(current, mode, global);
    state
        .swayward
        .layout
        .set_tiling_node_fullscreen_mode(workspace, node, mode);
    state.swayward.queue_redraw_all();
    Ok(())
}
