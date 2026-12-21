//! `swap container with id|con_id|mark`.

use super::destination::marked_target;
use super::*;

fn swap_kind_value(target: &SwapTarget) -> (&'static str, &str) {
    match target {
        SwapTarget::Id(value) => ("id", value),
        SwapTarget::ConId(value) => ("con_id", value),
        SwapTarget::Mark(value) => ("mark", value),
    }
}

pub(crate) fn swap_destination(
    state: &State,
    target: &SwapTarget,
) -> Result<CommandTarget, CommandOutcome> {
    let (kind, value, destination) = match target {
        SwapTarget::Id(_) => {
            return Err(failure(
                "swap container with id is unsupported because X11 window IDs are unavailable",
            ));
        }
        SwapTarget::ConId(value) => (
            "con_id",
            value,
            value.parse::<i64>().ok().and_then(|id| {
                state
                    .swayward
                    .layout
                    .workspaces()
                    .find_map(|(_, _, workspace)| {
                        workspace
                            .ipc_tiling_tree()
                            .nodes()
                            .into_iter()
                            .find_map(|(node, _)| {
                                (crate::ipc::tree::container_id(node) == id)
                                    .then_some(CommandTarget::Container(workspace.id(), node))
                            })
                    })
                    .or_else(|| {
                        state.swayward.layout.windows().find_map(|(_, mapped)| {
                            (crate::ipc::tree::window_id(mapped.id()) == id)
                                .then_some(CommandTarget::Window(mapped.id()))
                        })
                    })
            }),
        ),
        SwapTarget::Mark(value) => ("mark", value, marked_target(state, value)),
    };
    destination.ok_or_else(|| failure(format!("Failed to find {kind} '{value}'")))
}

fn resolve_swap_endpoint(
    state: &State,
    target: CommandTarget,
    source: bool,
    missing: impl FnOnce() -> CommandOutcome,
) -> Result<TilingEndpoint, CommandOutcome> {
    match target {
        CommandTarget::Container(workspace, node)
            if if source {
                state
                    .swayward
                    .layout
                    .active_workspace()
                    .is_some_and(|active| {
                        active.id() == workspace && active.contains_swap_node(node)
                    })
            } else {
                state.swayward.layout.workspaces().any(|(_, _, candidate)| {
                    candidate.id() == workspace && candidate.contains_swap_node(node)
                })
            } =>
        {
            Ok((workspace, node))
        }
        CommandTarget::Container(_, _) => Err(missing()),
        CommandTarget::Window(window) => {
            let Some(mapped) = super::mapped_window(state, window) else {
                return Err(missing());
            };
            state
                .swayward
                .layout
                .swap_target_for_window(&mapped)
                .ok_or_else(|| failure("Can only swap with containers and views"))
        }
    }
}

pub(crate) fn swap_target(
    state: &mut State,
    source: CommandTarget,
    target: &SwapTarget,
) -> CommandOutcome {
    // `swap_places` re-parents both containers without
    // `container_set_floating`, so a CSD view keeps its stored border: a
    // floating one stays `csd` in a tiled slot and a tiled one keeps its
    // style while floating (sway/tree/container.c:1718-1764).
    state.swayward.layout.pin_sway_csd(true);
    let outcome = swap_target_unpinned(state, source, target);
    state.swayward.layout.pin_sway_csd(false);
    outcome
}

fn swap_target_unpinned(
    state: &mut State,
    source: CommandTarget,
    target: &SwapTarget,
) -> CommandOutcome {
    let destination = match swap_destination(state, target) {
        Ok(destination) => destination,
        Err(error) => return error,
    };
    if source == destination {
        return failure("Cannot swap a container with itself");
    }
    if let Handled::Outcome(outcome) = swap_with_floating_window(state, source, destination, target)
    {
        return outcome;
    }
    let (source_workspace, source_node) = match resolve_swap_endpoint(state, source, true, || {
        failure("Can only swap with containers and views")
    }) {
        Ok(endpoint) => endpoint,
        Err(error) => return error,
    };
    let (destination_workspace, destination_node) =
        match resolve_swap_endpoint(state, destination, false, || {
            let (kind, value) = swap_kind_value(target);
            failure(format!("Failed to find {kind} '{value}'"))
        }) {
            Ok(endpoint) => endpoint,
            Err(error) => return error,
        };
    if state
        .swayward
        .layout
        .is_tiling_root(source_workspace, source_node)
        || state
            .swayward
            .layout
            .is_tiling_root(destination_workspace, destination_node)
    {
        return failure("Can only swap with containers and views");
    }
    let swapped = if source_workspace == destination_workspace {
        state
            .swayward
            .layout
            .swap_tiling_nodes(source_workspace, source_node, destination_node)
            .map_err(failure)
    } else {
        swap_across_workspaces(
            state,
            (source_workspace, source_node),
            (destination_workspace, destination_node),
        )
    };
    if let Err(error) = swapped {
        return error;
    }
    state.swayward.queue_redraw_all();
    success()
}

/// A standalone floating view and the workspace it floats on.
fn floating_root_window(
    state: &State,
    target: CommandTarget,
) -> Option<(
    smithay::desktop::Window,
    crate::layout::workspace::WorkspaceId,
)> {
    let CommandTarget::Window(id) = target else {
        return None;
    };
    let window = super::mapped_window(state, id)?;
    let workspace = state
        .swayward
        .layout
        .workspaces()
        .find(|(_, _, workspace)| workspace.floating().window_is_floating_root(&window))?
        .2
        .id();
    Some((window, workspace))
}

/// Sway swaps a floating container with a tiled one, each taking the other's
/// place (`swap_places`, sway/tree/container.c:1718-1764). Falls through
/// when neither endpoint is a standalone floating view.
fn swap_with_floating_window(
    state: &mut State,
    source: CommandTarget,
    destination: CommandTarget,
    target: &SwapTarget,
) -> Handled {
    let (floater, other, other_is_source) = match (
        floating_root_window(state, source),
        floating_root_window(state, destination),
    ) {
        (Some(floater), None) => (floater, destination, false),
        (None, Some(floater)) => (floater, source, true),
        _ => return Handled::Fallthrough,
    };
    let (workspace, node) = match resolve_swap_endpoint(state, other, other_is_source, || {
        let (kind, value) = swap_kind_value(target);
        failure(format!("Failed to find {kind} '{value}'"))
    }) {
        Ok(endpoint) => endpoint,
        Err(error) => return Handled::Outcome(error),
    };
    if !state
        .swayward
        .layout
        .workspace_contains_tiling_node(workspace, node)
    {
        return Handled::Outcome(failure("Can only swap with containers and views"));
    }
    let layout = &mut state.swayward.layout;
    let swapped = if workspace == floater.1 {
        layout.swap_floating_window_with_tiling_node(&floater.0, workspace, node)
    } else {
        layout.swap_floating_window_with_tiling_node_across_workspaces(
            &floater.0, floater.1, workspace, node,
        )
    };
    let remapped = match swapped {
        Ok(remapped) => remapped,
        Err(error) => return Handled::Outcome(failure(error)),
    };
    state.swayward.remap_container_marks(remapped);
    state.swayward.queue_redraw_all();
    Handled::Outcome(success())
}

/// Swap two tiled containers on different workspaces, carrying container
/// marks to the nodes that replace them.
fn swap_across_workspaces(
    state: &mut State,
    (source_workspace, source_node): (
        crate::layout::workspace::WorkspaceId,
        crate::layout::tiling_tree::NodeId,
    ),
    (destination_workspace, destination_node): (
        crate::layout::workspace::WorkspaceId,
        crate::layout::tiling_tree::NodeId,
    ),
) -> Result<(), CommandOutcome> {
    let layout = &state.swayward.layout;
    if !layout.workspace_contains_tiling_node(source_workspace, source_node)
        || !layout.workspace_contains_tiling_node(destination_workspace, destination_node)
    {
        return Err(failure("Can only swap with containers and views"));
    }
    let mut remapped = state
        .swayward
        .layout
        .swap_tiling_nodes_between_workspaces(
            source_workspace,
            source_node,
            destination_workspace,
            destination_node,
        )
        .map_err(failure)?;
    remapped.first.extend(remapped.second);
    state.swayward.remap_container_marks(remapped.first);
    Ok(())
}

pub(crate) fn swap_focused(state: &mut State, target: SwapTarget) -> super::HandlerResult {
    let Some(source) = super::targeted::focused_target(state) else {
        // Sway looks the target up before it checks for a focused container
        // (`sway/sway/commands/swap.c:54-74`).
        return Err(swap_destination(state, &target)
            .err()
            .unwrap_or_else(|| failure("Can only swap with containers and views")));
    };
    super::handled_outcome(swap_target(state, source, &target))
}
