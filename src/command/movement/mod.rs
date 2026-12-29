//! The `move` and `swap` command family, split by the destination each
//! command names: a [`direction`], an absolute [`position`], another
//! container to [`swap`] with, or a workspace, output or mark
//! ([`destination`]).

use swayward_ipc::CommandOutcome;

// Re-exported for the submodules, which reach the rest of `command` through
// this module.
use super::{
    failure, handled_outcome, mapped_window, mapped_window_on_output, success, targeted,
    CommandTarget, Direction, HandlerResult, MovePosition, OutputTarget, ResizeAmount, ResizeUnit,
    SwapTarget, WorkspaceTarget,
};
use crate::swayward::State;

mod destination;
mod direction;
mod position;
mod swap;

pub(super) use destination::{
    move_target_to_mark, move_target_to_workspace, move_workspace_to_output, to_mark_focused,
    to_output_focused, to_output_targeted, to_workspace_focused, workspace_to_output_focused,
};
pub(super) use direction::{direction_focused, move_direction};
pub(super) use position::{move_position, position_focused};
pub(super) use swap::{swap_destination, swap_focused, swap_target};

/// Which container a `move` or `swap` acts on.
///
/// Sway's handler reads `handler_context.container`, which a criteria block
/// sets to the match and a bare command leaves at the seat's focused
/// container (`sway/sway/commands.c:181-200`, `236-262`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MoveTarget {
    /// No criteria block: whatever holds the seat focus.
    Focused,
    /// The container a criteria block matched.
    Criteria(CommandTarget),
}

/// Whether a special case answered the command, or the general path runs.
///
/// Sway reaches these cases through `container_is_floating` and
/// `container_move_to_container` checks inside one handler, so each returns
/// the handler's whole answer when it applies.
enum Handled {
    /// The command is answered; this is its outcome.
    Outcome(CommandOutcome),
    /// Not this case: carry on with the general path.
    Fallthrough,
}

/// A tiled container, as the workspace and node that name it.
type TilingEndpoint = (
    crate::layout::workspace::WorkspaceId,
    crate::layout::tiling_tree::NodeId,
);

/// The layout engine's direction for a parsed one.
pub(super) fn layout_direction(direction: Direction) -> crate::layout::tiling_tree::Direction {
    match direction {
        Direction::Left => crate::layout::tiling_tree::Direction::Left,
        Direction::Right => crate::layout::tiling_tree::Direction::Right,
        Direction::Up => crate::layout::tiling_tree::Direction::Up,
        Direction::Down => crate::layout::tiling_tree::Direction::Down,
    }
}

fn parse_output_direction(value: &str) -> Option<Direction> {
    match value.to_ascii_lowercase().as_str() {
        "left" => Some(Direction::Left),
        "right" => Some(Direction::Right),
        "up" => Some(Direction::Up),
        "down" => Some(Direction::Down),
        _ => None,
    }
}

pub(super) fn output_target_by_name_or_direction(
    state: &State,
    identifier: &str,
) -> Result<Option<smithay::output::Output>, CommandOutcome> {
    if let Some(output) = state.swayward.output_by_name_match(identifier) {
        return Ok(Some(output.clone()));
    }
    let Some(direction) = parse_output_direction(identifier) else {
        return Err(swayward_ipc::command::parse_error(
            "There is no output with that name.",
        ));
    };
    let Some(reference) = state.swayward.layout.active_output() else {
        return Err(failure("No focused workspace to base directions off of."));
    };
    Ok(match direction {
        Direction::Left => state.swayward.output_left_of(reference),
        Direction::Right => state.swayward.output_right_of(reference),
        Direction::Up => state.swayward.output_up_of(reference),
        Direction::Down => state.swayward.output_down_of(reference),
    })
}

pub(super) fn output_target(
    state: &State,
    target: &OutputTarget,
    reference: Option<&smithay::output::Output>,
    reference_point: Option<smithay::utils::Point<i32, smithay::utils::Logical>>,
) -> Result<smithay::output::Output, String> {
    let output = match target {
        OutputTarget::Name(name) if name.eq_ignore_ascii_case("current") => {
            state.swayward.layout.active_output().cloned()
        }
        OutputTarget::Name(name) => state.swayward.output_by_name_match(name).cloned(),
        OutputTarget::Direction(direction) => match (direction, reference) {
            (direction, Some(output)) => {
                let reference = match reference_point {
                    Some(point) => point,
                    None => state
                        .swayward
                        .global_space
                        .output_geometry(output)
                        .map(crate::utils::center)
                        .ok_or("Reference output has no geometry")?,
                };
                state
                    .swayward
                    .output_in_direction_wrapping(output, reference, *direction)
            }
            (Direction::Left, None) => state.swayward.output_left(),
            (Direction::Right, None) => state.swayward.output_right(),
            (Direction::Up, None) => state.swayward.output_up(),
            (Direction::Down, None) => state.swayward.output_down(),
        },
    };
    output.ok_or_else(|| {
        format!(
            "Can't find output with name/direction '{}'",
            output_target_name(target)
        )
    })
}

fn output_target_name(target: &OutputTarget) -> &str {
    match target {
        OutputTarget::Name(name) => name,
        OutputTarget::Direction(Direction::Left) => "left",
        OutputTarget::Direction(Direction::Right) => "right",
        OutputTarget::Direction(Direction::Up) => "up",
        OutputTarget::Direction(Direction::Down) => "down",
    }
}

pub(super) fn select_resize_amount(
    first: ResizeAmount,
    second: Option<ResizeAmount>,
    floating: bool,
) -> ResizeAmount {
    let preferred = if floating {
        ResizeUnit::Pixels
    } else {
        ResizeUnit::PercentagePoints
    };
    [Some(first), second]
        .into_iter()
        .flatten()
        .find(|amount| amount.unit == preferred)
        .or_else(|| {
            [Some(first), second]
                .into_iter()
                .flatten()
                .find(|amount| amount.unit == ResizeUnit::Default)
        })
        .unwrap_or(first)
}

pub(super) fn refuse_global_fullscreen_move(
    state: &State,
    target: CommandTarget,
) -> Result<(), CommandOutcome> {
    let layout = &state.swayward.layout;
    let mode = match target {
        CommandTarget::Container(workspace, node) => {
            layout.node_own_fullscreen_mode(workspace, node)
        }
        CommandTarget::Window(window) => super::mapped_window(state, window)
            .and_then(|window| layout.window_own_fullscreen_mode(&window)),
    };
    if mode == Some(crate::layout::tiling_tree::FullscreenMode::Global) {
        return Err(failure("Can't move fullscreen global container"));
    }
    Ok(())
}
