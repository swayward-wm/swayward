//! `move left|right|up|down [<px> px]`.

use swayward_ipc::legacy::PositionChange;

use super::*;

/// Whether the target crossed to another output.
fn move_target_to_adjacent_output(
    state: &mut State,
    target: CommandTarget,
    direction: Direction,
    activate: crate::layout::ActivateWindow,
) -> bool {
    let (reference, window) = match target {
        CommandTarget::Window(target) => {
            let Some(found) = super::mapped_window_on_output(state, target) else {
                return false;
            };
            found
        }
        CommandTarget::Container(workspace, _) => {
            let Some((_, workspace)) = state.swayward.layout.find_workspace_by_id(workspace) else {
                return false;
            };
            let Some(window) = workspace
                .active_window()
                .map(|mapped| mapped.window.clone())
            else {
                return false;
            };
            let reference = state
                .swayward
                .layout
                .windows()
                .find_map(|(monitor, mapped)| {
                    (mapped.window == window)
                        .then(|| monitor.map(|monitor| monitor.output()))
                        .flatten()
                });
            (reference, window)
        }
    };
    // Sway's `container_move_to_next_output` asks `output_get_in_direction`
    // for the output adjacent to the reference output's centre and stops at
    // the layout edge (sway/commands/move.c:277-298, sway/tree/output.c:316-331).
    let Some(reference) = reference else {
        return false;
    };
    let Some(reference_point) = state
        .swayward
        .global_space
        .output_geometry(reference)
        .map(crate::utils::center)
    else {
        return false;
    };
    let Some(output) = state
        .swayward
        .adjacent_output(reference, reference_point, direction)
    else {
        return false;
    };
    let layout_direction = layout_direction(direction);
    match target {
        CommandTarget::Window(_) => {
            state.swayward.layout.move_window_to_output_from_direction(
                &window,
                &output,
                layout_direction,
                activate,
            );
            true
        }
        CommandTarget::Container(workspace, node) => {
            // `container_move_in_direction` leaves the seat focus alone
            // (sway/commands/move.c:168-196, 277-298, 715-744), so a focused
            // container keeps focus on its new output.
            let focused = state
                .swayward
                .layout
                .active_workspace()
                .is_some_and(|active| {
                    active.id() == workspace && active.focused_container_node() == Some(node)
                });
            let layout = &mut state.swayward.layout;
            let Some(moved) = layout.move_tiling_subtree_to_output_from_direction(
                workspace,
                node,
                &output,
                layout_direction,
            ) else {
                return false;
            };
            if focused {
                layout.focus_tiling_node(moved.workspace, moved.node);
            }
            state.swayward.remap_container_marks(moved.remapped);
            true
        }
    }
}

pub(crate) fn move_direction(
    state: &mut State,
    target: CommandTarget,
    direction: Direction,
    pixels: Option<i32>,
    activate: crate::layout::ActivateWindow,
    focused: bool,
) -> CommandOutcome {
    if matches!(
        target,
        CommandTarget::Window(target)
            if state.swayward.layout.windows().any(|(_, mapped)| {
                mapped.id() == target
                    && state.swayward.layout.fullscreen_mode(&mapped.window)
                        == Some(crate::layout::tiling_tree::FullscreenMode::Global)
            })
    ) {
        return success();
    }
    let layout_direction = layout_direction(direction);
    let moved = if focused {
        move_focused_direction(state, target, direction, layout_direction, activate)
    } else {
        match move_targeted_direction(state, target, direction, layout_direction, pixels, activate)
        {
            Ok(moved) => moved,
            Err(outcome) => return outcome,
        }
    };
    state.swayward.queue_redraw_all();
    // What the arrange epilogue arranges on (`crate::command::arrange`).
    state.swayward.command_moved_container = moved.moved();
    let moved_within_workspace = moved.within_workspace;
    if moved_within_workspace && focused {
        if let CommandTarget::Window(window) = target {
            state.ipc_refresh_layout();
            if let Some(server) = &state.swayward.ipc_server {
                server.send_event(swayward_ipc::legacy::Event::WindowMoved {
                    id: crate::ipc::tree::window_id(window),
                });
            }
        }
    }
    success()
}

/// What one `move <direction>` moved.
#[derive(Clone, Copy)]
struct Moved {
    /// The container changed place inside its own workspace.
    within_workspace: bool,
    /// The container crossed to another output.
    across_outputs: bool,
}

impl Moved {
    fn within_workspace(within_workspace: bool) -> Self {
        Self {
            within_workspace,
            across_outputs: false,
        }
    }

    fn across_outputs(across_outputs: bool) -> Self {
        Self {
            within_workspace: false,
            across_outputs,
        }
    }

    /// Whether the move moved anything at all.
    fn moved(self) -> bool {
        self.within_workspace || self.across_outputs
    }
}

/// `move <direction>` on the focused container: tiled moves follow the
/// focus, and a move that leaves the workspace edge crosses outputs.
fn move_focused_direction(
    state: &mut State,
    target: CommandTarget,
    direction: Direction,
    layout_direction: crate::layout::tiling_tree::Direction,
    activate: crate::layout::ActivateWindow,
) -> Moved {
    let moved = match target {
        CommandTarget::Container(workspace, node) => state
            .swayward
            .layout
            .move_tiling_node_in_direction(workspace, node, layout_direction),
        CommandTarget::Window(_) => match direction {
            Direction::Left => state.swayward.layout.move_left(),
            Direction::Right => state.swayward.layout.move_right(),
            Direction::Up => state.swayward.layout.move_up(),
            Direction::Down => state.swayward.layout.move_down(),
        },
    };
    // A workspace-fullscreen container only considers outputs; anything
    // inside a fullscreen ancestor stays put (sway/commands/move.c:303-312,
    // 326-330).
    let layout = &state.swayward.layout;
    if !moved
        && (layout.focused_fullscreen_mode().is_none()
            || layout.focused_container_fullscreen_mode()
                == Some(crate::layout::tiling_tree::FullscreenMode::Workspace))
    {
        return Moved::across_outputs(move_target_to_adjacent_output(
            state, target, direction, activate,
        ));
    }
    Moved::within_workspace(moved)
}

/// `move <direction>` on a criteria target.
fn move_targeted_direction(
    state: &mut State,
    target: CommandTarget,
    direction: Direction,
    layout_direction: crate::layout::tiling_tree::Direction,
    pixels: Option<i32>,
    activate: crate::layout::ActivateWindow,
) -> Result<Moved, CommandOutcome> {
    let target = match target {
        CommandTarget::Window(target) => target,
        CommandTarget::Container(workspace, node) => {
            return Ok(Moved::within_workspace(
                state.swayward.layout.move_tiling_node_in_direction(
                    workspace,
                    node,
                    layout_direction,
                ),
            ));
        }
    };
    let Some(window) = super::mapped_window(state, target) else {
        return Err(failure("No matching node."));
    };
    let moved = state.swayward.layout.move_window_in_direction(
        &window,
        layout_direction,
        f64::from(pixels.unwrap_or(10)),
    );
    if !moved {
        return Ok(Moved::across_outputs(move_target_to_adjacent_output(
            state,
            CommandTarget::Window(target),
            direction,
            activate,
        )));
    }
    state.swayward.layout.rehome_floating_window(&window);
    Ok(Moved::within_workspace(true))
}

pub(crate) fn direction_focused(
    state: &mut State,
    direction: Direction,
    pixels: Option<i32>,
) -> super::HandlerResult {
    let Some(workspace) = state.swayward.layout.active_workspace() else {
        return Err(failure("Cannot move workspaces in a direction"));
    };
    let Some(target) = super::targeted::focused_target(state) else {
        return Err(super::failure("Cannot move workspaces in a direction"));
    };
    if matches!(target, CommandTarget::Container(workspace, node)
        if state.swayward.layout.is_tiling_root(workspace, node))
    {
        return Err(super::failure("Cannot move workspaces in a direction"));
    }
    // A fullscreen floating group root is a fullscreen floating container
    // too (`cmd_move_in_direction`, sway/commands/move.c:688-692).
    let fullscreen_floating = workspace.active_floating_is_fullscreen()
        || workspace.focused_floating_tree_root_is_fullscreen();
    if workspace.floating_is_active() || fullscreen_floating {
        if fullscreen_floating {
            return Err(failure("Cannot move fullscreen floating container"));
        }
        if state
            .swayward
            .layout
            .focused_leaf_is_only_child_of_floating_tree_root()
        {
            return Err(success());
        }
        // A floating group's child is not floating, so it moves inside the
        // group like a tiled child; only the floating root moves by pixels
        // (`container_is_floating`, sway/commands/move.c:326-330,
        // 722-728).
        if workspace.focused_floating_tree_child() {
            state
                .swayward
                .layout
                .move_focused_floating_tree_child(layout_direction(direction));
            state.swayward.queue_redraw_all();
            return Ok(None);
        }
        let pixels = f64::from(pixels.unwrap_or(10));
        let (x, y) = match direction {
            Direction::Left => (-pixels, 0.),
            Direction::Right => (pixels, 0.),
            Direction::Up => (0., -pixels),
            Direction::Down => (0., pixels),
        };
        let moved = state
            .swayward
            .layout
            .focus()
            .map(|mapped| mapped.window.clone());
        state.swayward.layout.move_floating_window(
            None,
            PositionChange::AdjustFixed(x),
            PositionChange::AdjustFixed(y),
            true,
        );
        if let Some(moved) = moved {
            state.swayward.layout.rehome_floating_window(&moved);
        }
        state.swayward.queue_redraw_all();
        Ok(None)
    } else {
        super::handled_outcome(move_direction(
            state,
            target,
            direction,
            pixels,
            crate::layout::ActivateWindow::Smart,
            true,
        ))
    }
}
