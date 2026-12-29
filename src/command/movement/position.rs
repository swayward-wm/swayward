//! `move [absolute] position <x> <y>|center|pointer`.

use swayward_ipc::legacy::PositionChange;

use super::*;

fn clamp_pointer_position(
    mut position: smithay::utils::Point<f64, smithay::utils::Logical>,
    size: smithay::utils::Size<f64, smithay::utils::Logical>,
    output: Option<smithay::utils::Rectangle<f64, smithay::utils::Logical>>,
) -> smithay::utils::Point<f64, smithay::utils::Logical> {
    let Some(output) = output else {
        return position;
    };
    let right = output.loc.x + output.size.w;
    let bottom = output.loc.y + output.size.h;
    position.x = position.x.max(output.loc.x);
    position.y = position.y.max(output.loc.y);
    if position.x + size.w > right {
        position.x = right - size.w;
    }
    if position.y + size.h > bottom {
        position.y = bottom - size.h;
    }
    position
}

type LogicalSize = smithay::utils::Size<f64, smithay::utils::Logical>;
type LogicalPoint = smithay::utils::Point<f64, smithay::utils::Logical>;

fn move_target_geometry(
    state: &State,
    window: Option<&smithay::desktop::Window>,
) -> Option<(LogicalSize, LogicalPoint)> {
    let id = window.or_else(|| state.swayward.layout.focus().map(|mapped| &mapped.window))?;
    state
        .swayward
        .layout
        .workspaces()
        .find_map(|(monitor, _, workspace)| {
            let size = workspace
                .floating_tree_root_for_window(id)
                .and_then(|root| workspace.floating().tree_rect(root))
                .map(|rect| rect.size)
                .or_else(|| {
                    workspace
                        .tiles_with_ipc_layouts()
                        .find(|(tile, _)| &tile.window().window == id)
                        .map(|(tile, _)| tile.tile_size())
                })?;
            let output_origin = monitor.map_or_else(Default::default, |monitor| {
                monitor.output().current_location().to_f64()
            });
            Some((size, output_origin + workspace.working_area().loc))
        })
}

fn coordinate(amount: ResizeAmount, extent: f64) -> f64 {
    match amount.unit {
        ResizeUnit::Default | ResizeUnit::Pixels => f64::from(amount.amount),
        ResizeUnit::PercentagePoints => extent * f64::from(amount.amount) / 100.,
    }
}

fn move_to_pointer(
    state: &mut State,
    window: Option<&smithay::desktop::Window>,
) -> Result<(), &'static str> {
    let pointer = state
        .swayward
        .seat
        .get_pointer()
        .ok_or("No cursor device")?
        .current_location();
    let id = window.cloned().or_else(|| {
        state
            .swayward
            .layout
            .focus()
            .map(|mapped| mapped.window.clone())
    });
    let Some(id) = id else {
        return Err("Only floating containers can be moved to an absolute position");
    };
    let Some((tile_size, _)) = move_target_geometry(state, window) else {
        return Err("Only floating containers can be moved to an absolute position");
    };
    let cursor_output = state
        .swayward
        .global_space
        .output_under(pointer)
        .next()
        .cloned();
    let output_geometry = cursor_output
        .as_ref()
        .and_then(|output| state.swayward.global_space.output_geometry(output));
    let position = clamp_pointer_position(
        pointer - tile_size.downscale(2.),
        tile_size,
        output_geometry.map(|output| output.to_f64()),
    );
    let window_output = state
        .swayward
        .layout
        .windows()
        .find_map(|(monitor, mapped)| {
            (mapped.window == id)
                .then(|| monitor.map(|monitor| monitor.output().clone()))
                .flatten()
        });
    if let Some(output) = cursor_output
        .as_ref()
        .filter(|output| window_output.as_ref() != Some(*output))
    {
        state.swayward.layout.move_to_output(
            Some(&id),
            output,
            None,
            crate::layout::ActivateWindow::Yes,
        );
    }
    // Floating positions are relative to the working area of the workspace the
    // window is on by now, which bars and gaps offset from the output.
    let Some((_, workspace_origin)) = move_target_geometry(state, Some(&id)) else {
        return Err("Only floating containers can be moved to an absolute position");
    };
    let position = position - workspace_origin;
    state.swayward.layout.move_floating_window(
        Some(&id),
        PositionChange::SetFixed(position.x),
        PositionChange::SetFixed(position.y),
        true,
    );
    Ok(())
}

pub(crate) fn move_position(
    state: &mut State,
    target: MoveTarget,
    position: &MovePosition,
) -> Result<(), &'static str> {
    let (window, floating_root) = resolve_move_target(state, target)?;
    let workspace = state
        .swayward
        .layout
        .workspaces()
        .find_map(|(_, _, workspace)| workspace.has_window(&window).then_some(workspace))
        .ok_or("Only floating containers can be moved to an absolute position")?;
    // A fullscreen floater lives in the tiling layer here but is floating in sway
    // (`container_is_floating`, sway/commands/move.c:785-789).
    if !floating_root
        && !workspace.floating().has_window(&window)
        && workspace.is_floating_for_ipc(&window)
        && !matches!(position, MovePosition::Pointer)
    {
        return move_fullscreen_floater(state, &window, position);
    }
    if !(floating_root || workspace.is_floating(&window)) {
        return Err("Only floating containers can be moved to an absolute position");
    }
    let (x, y) = match *position {
        MovePosition::Coordinates { x, y, absolute } => {
            if absolute
                && (x.unit == ResizeUnit::PercentagePoints
                    || y.unit == ResizeUnit::PercentagePoints)
            {
                return Err("Cannot move to absolute positions by ppt");
            }
            let offset: LogicalPoint = if absolute {
                let Some((_, workspace_origin)) = move_target_geometry(state, Some(&window)) else {
                    return Err("Only floating containers can be moved to an absolute position");
                };
                (-workspace_origin.x, -workspace_origin.y).into()
            } else {
                Default::default()
            };
            (
                PositionChange::SetFixed(coordinate(x, workspace.working_area().size.w) + offset.x),
                PositionChange::SetFixed(coordinate(y, workspace.working_area().size.h) + offset.y),
            )
        }
        MovePosition::Center { absolute: false } => {
            state.swayward.layout.center_window(Some(&window));
            return Ok(());
        }
        MovePosition::Center { absolute: true } => {
            let root = state
                .swayward
                .global_space
                .outputs()
                .filter_map(|output| state.swayward.global_space.output_geometry(output))
                .reduce(|root, output| root.merge(output));
            let Some(root) = root else { return Ok(()) };
            let Some((tile_size, workspace_origin)) = move_target_geometry(state, Some(&window))
            else {
                return Err("Only floating containers can be moved to an absolute position");
            };
            let root_center = crate::utils::center(root).to_f64();
            let position = root_center - tile_size.downscale(2.) - workspace_origin;
            (
                PositionChange::SetFixed(position.x),
                PositionChange::SetFixed(position.y),
            )
        }
        MovePosition::Pointer => return move_to_pointer(state, Some(&window)),
    };
    state
        .swayward
        .layout
        .move_floating_window(Some(&window), x, y, true);
    state.swayward.layout.rehome_floating_window(&window);
    Ok(())
}

/// `move position` on a fullscreen floater: its box is the output's, so only the output under
/// the moved box's centre matters (`cmd_move_to_position`, sway/commands/move.c:810-918).
fn move_fullscreen_floater(
    state: &mut State,
    window: &smithay::desktop::Window,
    position: &MovePosition,
) -> Result<(), &'static str> {
    let Some((size, workspace_origin)) = move_target_geometry(state, Some(window)) else {
        return Err("Only floating containers can be moved to an absolute position");
    };
    let workspace_size = state
        .swayward
        .layout
        .workspaces()
        .find_map(|(_, _, workspace)| {
            workspace
                .has_window(window)
                .then(|| workspace.working_area().size)
        })
        .unwrap_or_default();
    let loc: LogicalPoint = match *position {
        MovePosition::Coordinates { x, y, absolute } => {
            if absolute
                && (x.unit == ResizeUnit::PercentagePoints
                    || y.unit == ResizeUnit::PercentagePoints)
            {
                return Err("Cannot move to absolute positions by ppt");
            }
            let loc = LogicalPoint::from((
                coordinate(x, workspace_size.w),
                coordinate(y, workspace_size.h),
            ));
            if absolute {
                loc
            } else {
                loc + workspace_origin
            }
        }
        MovePosition::Center { absolute: false } => {
            workspace_origin + (workspace_size.to_point() - size.to_point()).downscale(2.)
        }
        MovePosition::Center { absolute: true } => {
            let root = state
                .swayward
                .global_space
                .outputs()
                .filter_map(|output| state.swayward.global_space.output_geometry(output))
                .reduce(|root, output| root.merge(output));
            let Some(root) = root else { return Ok(()) };
            crate::utils::center(root).to_f64() - size.downscale(2.)
        }
        MovePosition::Pointer => return Ok(()),
    };
    state.swayward.layout.rehome_fullscreen_floater(window, loc);
    Ok(())
}

/// The window a `move position` acts on, and whether the command addressed
/// its floating group's root rather than the window itself.
fn resolve_move_target(
    state: &State,
    target: MoveTarget,
) -> Result<(smithay::desktop::Window, bool), &'static str> {
    Ok(match target {
        MoveTarget::Criteria(CommandTarget::Window(target)) => (
            super::mapped_window(state, target).ok_or("No matching node.")?,
            false,
        ),
        MoveTarget::Criteria(CommandTarget::Container(workspace, node)) => {
            let workspace = state
                .swayward
                .layout
                .find_workspace_by_id(workspace)
                .map(|(_, workspace)| workspace)
                .ok_or("No matching node.")?;
            if workspace.floating().tree_root_for_node(node) != Some(node) {
                return Err("command requires a window target");
            }
            let window = workspace
                .floating()
                .tree(node)
                .and_then(crate::layout::tiling_tree::TilingTree::active_window)
                .map(|mapped| mapped.window.clone())
                .ok_or("No matching node.")?;
            (window, true)
        }
        MoveTarget::Focused => {
            let workspace = state
                .swayward
                .layout
                .active_workspace()
                .ok_or("Only floating containers can be moved to an absolute position")?;
            let floating_root = workspace
                .focused_floating_tree_root()
                .is_some_and(|root| workspace.focused_container_node() == Some(root));
            let window = workspace
                .active_window()
                .map(|mapped| mapped.window.clone())
                .ok_or("Only floating containers can be moved to an absolute position")?;
            (window, floating_root)
        }
    })
}

pub(crate) fn position_focused(state: &mut State, position: MovePosition) -> super::HandlerResult {
    move_position(state, MoveTarget::Focused, &position).map_err(failure)?;
    state.swayward.queue_redraw_all();
    Ok(None)
}

#[cfg(test)]
mod tests {
    use smithay::utils::{Point, Rectangle, Size};

    use super::clamp_pointer_position;

    #[test]
    fn pointer_position_clamps_to_cursor_output_but_not_outside_outputs() {
        let output = Rectangle::new(Point::from((1000., 50.)), Size::from((800., 600.)));
        let size = Size::from((300., 200.));
        assert_eq!(
            clamp_pointer_position(Point::from((900., -50.)), size, Some(output)),
            Point::from((1000., 50.))
        );
        assert_eq!(
            clamp_pointer_position(Point::from((1700., 550.)), size, Some(output)),
            Point::from((1500., 450.))
        );
        assert_eq!(
            clamp_pointer_position(Point::from((850., 300.)), size, None),
            Point::from((850., 300.))
        );
    }
}
