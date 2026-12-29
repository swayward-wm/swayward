//! `move [container|window|workspace] to workspace|output|mark|scratchpad`:
//! the moves that name where the container lands.

use super::*;

fn workspace_to_move(
    state: &State,
    target: MoveTarget,
) -> Result<Option<crate::layout::workspace::WorkspaceId>, CommandOutcome> {
    Ok(match target {
        MoveTarget::Criteria(CommandTarget::Window(target)) => {
            let Some((window, workspace)) = state
                .swayward
                .layout
                .windows()
                .find_map(|(_, mapped)| {
                    (mapped.id() == target).then(|| {
                        (
                            mapped.window.clone(),
                            state.swayward.layout.window_workspace_id(&mapped.window),
                        )
                    })
                })
                .or_else(|| {
                    state
                        .swayward
                        .layout
                        .scratchpad_windows()
                        .find(|mapped| mapped.id() == target)
                        .map(|mapped| (mapped.window.clone(), None))
                })
            else {
                return Err(failure("No matching node."));
            };
            if state.swayward.layout.is_scratchpad_hidden(&window) {
                return Ok(None);
            }
            workspace
        }
        MoveTarget::Criteria(CommandTarget::Container(workspace, _)) => Some(workspace),
        MoveTarget::Focused => state
            .swayward
            .layout
            .active_workspace()
            .map(|workspace| workspace.id()),
    })
}

pub(crate) fn move_workspace_to_output(
    state: &mut State,
    target: MoveTarget,
    output_target_name: &OutputTarget,
) -> CommandOutcome {
    // `workspace_move_to_output` names the emptied output's replacement with
    // workspace_next_name (sway/sway/tree/workspace.c:1146-1154); a workspace
    // a switch already destroyed in sway must not hold its number here.
    state.swayward.layout.finish_all_sway_workspace_switches();
    let workspace_id = match workspace_to_move(state, target) {
        Ok(Some(workspace)) => workspace,
        Ok(None) => return success(),
        Err(error) => return error,
    };
    let Some(reference) = state
        .swayward
        .layout
        .workspaces()
        .find(|(_, _, workspace)| workspace.id() == workspace_id)
        .and_then(|(monitor, _, _)| monitor.map(|monitor| monitor.output().clone()))
    else {
        return failure("No workspace to move");
    };
    let reference_point = state
        .swayward
        .global_space
        .output_geometry(&reference)
        .map(crate::utils::center);
    let output = match output_target(state, output_target_name, Some(&reference), reference_point) {
        Ok(output) => output,
        Err(error) => return failure(error),
    };
    let layout = &mut state.swayward.layout;
    let focus = !layout.global_fullscreen_active();
    let switched = layout.active_workspace().map(|workspace| workspace.id()) != Some(workspace_id);
    // The switch takes sticky floaters from the target output's active workspace, which sway
    // reads only once the moved workspace is there: the most recently focused of the two
    // (sway/desktop/output.c:76-86; sway/input/seat.c:1159-1164,1209-1221). If that is the
    // moved workspace, nothing is carried.
    let carry_sticky = reference == output
        || layout.monitor_for_output(&output).is_some_and(|monitor| {
            let moved = layout.find_workspace_by_id(workspace_id);
            moved.is_some_and(|(_, moved)| {
                monitor.active_workspace_ref().focus_seq() > moved.focus_seq()
            })
        });
    if focus {
        // Settle the focus-inactive node before the switch carries the sticky floaters over,
        // as `seat_get_focus_inactive` runs before `seat_set_focus` does that
        // (sway/input/seat.c:1209-1221).
        if let Some(workspace) = layout.workspace_mut(workspace_id) {
            if switched {
                workspace.raise_tiling_focus_on_switch();
            }
            workspace.focus_inactive_below_workspace();
        }
    }
    layout.move_workspace_to_output_by_id(workspace_id, Some(reference), &output);
    // `cmd_move_workspace` ends by focusing the moved workspace's focus-inactive node, even
    // when the workspace was not focused or was already on that output
    // (sway/commands/move.c:664-666). Global fullscreen denies that focus
    // (sway/input/seat.c:1148-1156).
    if focus && switched {
        let index = layout
            .workspaces()
            .find(|(_, _, workspace)| workspace.id() == workspace_id)
            .map(|(_, index, _)| index);
        if let Some(index) = index {
            layout.activate_moved_workspace(&output, index, carry_sticky);
            // With several criteria matches each one is a seat focus change of its own, so
            // the next match's `back_and_forth` record is this workspace.
            layout.sync_seat_workspace();
        }
    }
    state.swayward.queue_redraw_all();
    success()
}

pub(crate) fn move_tiling_subtree_to_output(
    state: &mut State,
    source_workspace: crate::layout::workspace::WorkspaceId,
    node: crate::layout::tiling_tree::NodeId,
    output: &smithay::output::Output,
) -> CommandOutcome {
    let Some(target_workspace) = state.swayward.layout.active_workspace_id_for_output(output)
    else {
        return failure("target output has no workspace");
    };
    let target = WorkspaceTarget::Name(
        state
            .swayward
            .layout
            .find_workspace_by_id(target_workspace)
            .and_then(|(_, workspace)| workspace.sway_name())
            .unwrap_or_else(|| target_workspace.get().to_string()),
    );
    move_target_to_workspace(
        state,
        CommandTarget::Container(source_workspace, node),
        target,
        false,
        false,
    )
}

pub(crate) fn move_target_to_workspace(
    state: &mut State,
    target: CommandTarget,
    workspace_target: WorkspaceTarget,
    preserve_empty_workspace: bool,
    auto_back_and_forth: bool,
) -> CommandOutcome {
    if let Err(refused) = refuse_global_fullscreen_move(state, target) {
        return refused;
    }
    let focused_before = focused_view(state);
    let result = match target {
        CommandTarget::Window(target) => {
            let Some(window) = super::mapped_window(state, target) else {
                return failure("No matching node.");
            };
            if let Err(error) = state.swayward.layout.refuse_sticky_move_on_same_output(
                &window,
                &workspace_target,
                auto_back_and_forth,
            ) {
                return failure(error);
            }
            // A floating child moved to its own workspace while that workspace has no tiling
            // children stays put: sway's destination is the workspace itself, and
            // `container_move_to_workspace` returns early (sway/commands/move.c:198-202).
            if state
                .swayward
                .layout
                .move_targets_own_workspace_without_tiling(
                    &window,
                    &workspace_target,
                    auto_back_and_forth,
                )
            {
                raise_refocused_view(state, focused_before);
                state.swayward.queue_redraw_all();
                return success();
            }
            let old_group = state.swayward.layout.floating_group_of_child(&window);
            state.swayward.layout.detach_floating_group_child(&window);
            let moved = state
                .swayward
                .layout
                .move_window_to_sway_workspace(&window, workspace_target, auto_back_and_forth)
                .map(|_| ());
            if moved.is_ok() && focused_before.as_ref() == Some(&target) {
                raise_destination_fullscreen(state, &window);
            }
            // A focused child hands focus to its old parent's focus-inactive view
            // (sway/commands/move.c:589-597), which stays in the floating group even when the
            // child tiled on its own workspace.
            if let Some((workspace, root, parent)) =
                old_group.filter(|_| moved.is_ok() && focused_before.as_ref() == Some(&target))
            {
                state
                    .swayward
                    .layout
                    .focus_floating_group_after_child_left(workspace, root, parent, &window);
            }
            moved
        }
        CommandTarget::Container(workspace, node) => {
            let (_, remapped) = match state.swayward.layout.move_tiling_subtree_to_sway_workspace(
                workspace,
                node,
                workspace_target,
                preserve_empty_workspace,
                auto_back_and_forth,
            ) {
                Ok(moved) => moved,
                Err(error) => return failure(error),
            };
            state.swayward.remap_container_marks(remapped);
            Ok(())
        }
    };
    if let Err(error) = result {
        return failure(error);
    }
    raise_refocused_view(state, focused_before);
    state.swayward.queue_redraw_all();
    success()
}

/// Sway's `seat_set_focus` puts the view that takes over focus after a move
/// at the head of the seat-wide focus stack straight away
/// (sway/commands/move.c:598-608), so a later match in the same criteria run
/// that moves it lands it ahead of the others on the destination
/// (`seat_get_focus_inactive_tiling`, sway/input/seat.c:1374-1389).
fn raise_refocused_view(
    state: &mut State,
    focused_before: Option<crate::window::mapped::MappedId>,
) {
    let Some(focused) = focused_view(state).filter(|focused| Some(*focused) != focused_before)
    else {
        return;
    };
    let stamp = crate::utils::get_monotonic_time();
    state.swayward.layout.with_windows_mut(|mapped, _| {
        if mapped.id() == focused {
            mapped.set_focus_timestamp(stamp);
        }
    });
}

/// The focused view's move made its destination the seat's focused workspace, so
/// `workspace_focus_fullscreen` raises that workspace's fullscreen view above it on the
/// seat stack (sway/commands/move.c:96-110, 230-232).
fn raise_destination_fullscreen(state: &mut State, window: &smithay::desktop::Window) {
    let Some(fullscreen) = state
        .swayward
        .layout
        .workspaces()
        .find(|(_, _, workspace)| workspace.has_window(window))
        .and_then(|(_, _, workspace)| {
            workspace
                .fullscreen_window()
                .filter(|_| !workspace.fullscreen_contains_window(window))
                .cloned()
        })
    else {
        return;
    };
    let stamp = crate::utils::get_monotonic_time();
    state.swayward.layout.with_windows_mut(|mapped, _| {
        if mapped.window == fullscreen {
            mapped.set_focus_timestamp(stamp);
        }
    });
}

/// The view holding seat focus; none while a split or the workspace does.
fn focused_view(state: &State) -> Option<crate::window::mapped::MappedId> {
    (super::targeted::focused_node(state) == swayward_ipc::command::FocusedNode::View)
        .then(|| state.swayward.layout.focus().map(|mapped| mapped.id()))
        .flatten()
}

pub(crate) fn marked_target(state: &State, mark: &str) -> Option<CommandTarget> {
    state
        .swayward
        .marks_by_window
        .iter()
        .find_map(|(window, marks)| {
            marks
                .iter()
                .any(|existing| existing == mark)
                .then_some(*window)
        })
        .map(CommandTarget::Window)
        .or_else(|| {
            state
                .swayward
                .marks_by_container
                .iter()
                .find_map(|(&node, marks)| {
                    marks
                        .iter()
                        .any(|existing| existing == mark)
                        .then_some(node)
                })
                .and_then(|node| {
                    let workspace = state.swayward.layout.workspace_containing_node(node)?;
                    Some(CommandTarget::Container(workspace, node))
                })
        })
}

enum MarkDestination {
    Scratchpad,
    Floating(crate::layout::workspace::WorkspaceId),
    Tiling(TilingEndpoint),
}

fn resolve_mark_destination(
    state: &State,
    destination: CommandTarget,
) -> Result<MarkDestination, CommandOutcome> {
    let CommandTarget::Window(window) = destination else {
        let CommandTarget::Container(workspace, node) = destination else {
            unreachable!()
        };
        return Ok(MarkDestination::Tiling((workspace, node)));
    };
    let mapped = super::mapped_window(state, window).or_else(|| {
        state
            .swayward
            .layout
            .scratchpad_windows()
            .find_map(|mapped| (mapped.id() == window).then(|| mapped.window.clone()))
    });
    let Some(mapped) = mapped else {
        return Err(failure("No matching node."));
    };
    if state.swayward.layout.is_scratchpad_hidden(&mapped) {
        return Ok(MarkDestination::Scratchpad);
    }
    if let Some(target) = state.swayward.layout.tiling_target_for_window(&mapped) {
        return Ok(MarkDestination::Tiling(target));
    }
    state
        .swayward
        .layout
        .window_workspace_id(&mapped)
        .map(MarkDestination::Floating)
        .ok_or_else(|| failure("No matching node."))
}

fn move_window_to_mark_workspace(
    state: &mut State,
    source: CommandTarget,
    workspace: Option<crate::layout::workspace::WorkspaceId>,
) -> CommandOutcome {
    let CommandTarget::Window(source) = source else {
        return failure(if workspace.is_some() {
            "moving container subtrees to floating marks is not implemented yet"
        } else {
            "moving container subtrees to scratchpad is not implemented yet"
        });
    };
    let Some(source) = super::mapped_window(state, source) else {
        return failure("No matching node.");
    };
    let result = match workspace {
        Some(workspace) => state
            .swayward
            .layout
            .move_window_to_workspace_id(&source, workspace),
        None => {
            state.swayward.layout.move_to_scratchpad(Some(&source));
            Ok(())
        }
    };
    if let Err(error) = result {
        return failure(error);
    }
    state.swayward.queue_redraw_all();
    success()
}

/// The wrapper a move leaves when its destination lookup fails; see
/// [`crate::layout::Layout::wrap_moved_workspace_root`].
fn wrap_moved_workspace_root(state: &mut State, source: CommandTarget) {
    if let CommandTarget::Container(workspace, node) = source {
        state
            .swayward
            .layout
            .wrap_moved_workspace_root(workspace, node, true);
        state.swayward.queue_redraw_all();
    }
}

/// A tiled container moved onto a floating view's mark becomes floating
/// beside it (`container_move_to_container`, sway/commands/move.c:243-261).
/// Falls through for the cases this does not cover: a floating source, or a
/// mark on a floating group's child.
fn move_tiling_to_floating_mark(
    state: &mut State,
    source: CommandTarget,
    destination: CommandTarget,
) -> Handled {
    let CommandTarget::Window(anchor) = destination else {
        return Handled::Fallthrough;
    };
    let Some(anchor) = super::mapped_window(state, anchor) else {
        return Handled::Fallthrough;
    };
    let layout = &state.swayward.layout;
    if !layout
        .workspaces()
        .any(|(_, _, workspace)| workspace.is_floating(&anchor))
    {
        return Handled::Fallthrough;
    }
    let target = match source {
        CommandTarget::Container(workspace, node) => Some((workspace, node)),
        CommandTarget::Window(window) => super::mapped_window(state, window)
            .and_then(|window| layout.tiling_target_for_window(&window)),
    };
    let Some((workspace, node)) = target else {
        return Handled::Fallthrough;
    };
    if !layout.workspace_contains_tiling_node(workspace, node)
        || layout.is_tiling_root(workspace, node)
    {
        return Handled::Fallthrough;
    }
    if let Err(error) = state
        .swayward
        .layout
        .move_tiling_node_to_floating_window(workspace, node, &anchor)
    {
        return Handled::Outcome(failure(error));
    }
    state.swayward.queue_redraw_all();
    Handled::Outcome(success())
}

/// Whether the marked view lies inside the moved container.
fn mark_is_inside_source(state: &State, source: CommandTarget, destination: CommandTarget) -> bool {
    let (CommandTarget::Container(workspace, node), CommandTarget::Window(window)) =
        (source, destination)
    else {
        return false;
    };
    let Some(window) = super::mapped_window(state, window) else {
        return false;
    };
    state
        .swayward
        .layout
        .container_windows(workspace, node)
        .is_some_and(|windows| windows.contains(&window))
}

/// `move container to output` targets the output's focus-inactive node
/// (`seat_get_focus_inactive`, sway/commands/move.c:519-525). When that is a
/// floating view, `container_move_to_container` makes a tiled source its
/// floating sibling, exactly as a move onto a floating view's mark
/// (move.c:241-261). Falls through when the output's focus-inactive node is
/// tiled.
fn move_tiling_to_output_floating_focus(
    state: &mut State,
    source: CommandTarget,
    output: &smithay::output::Output,
) -> Handled {
    let layout = &state.swayward.layout;
    let anchor = layout
        .active_workspace_id_for_output(output)
        .and_then(|id| layout.workspace(id))
        .filter(|workspace| workspace.floating_is_active())
        .and_then(|workspace| {
            let anchor = workspace.floating().active_window()?;
            workspace.is_floating(&anchor.window).then(|| anchor.id())
        });
    let Some(anchor) = anchor else {
        return Handled::Fallthrough;
    };
    move_tiling_to_floating_mark(state, source, CommandTarget::Window(anchor))
}

pub(crate) fn move_target_to_mark(
    state: &mut State,
    source: CommandTarget,
    mark: &str,
) -> CommandOutcome {
    let Some(destination) = marked_target(state, mark) else {
        wrap_moved_workspace_root(state, source);
        return failure(format!("Mark '{mark}' not found"));
    };
    if destination == source {
        // A container moved to its own mark stays put
        // (`container_move_to_container`, sway/commands/move.c:243-246).
        return success();
    }
    let destination = match resolve_mark_destination(state, destination) {
        Ok(MarkDestination::Scratchpad) => {
            return move_window_to_mark_workspace(state, source, None)
        }
        Ok(MarkDestination::Floating(workspace)) => {
            if mark_is_inside_source(state, source, destination) {
                // A floating split moved to a mark on one of its own views
                // stays put (`container_has_ancestor`,
                // sway/commands/move.c:243-246).
                return success();
            }
            if let Handled::Outcome(outcome) =
                move_tiling_to_floating_mark(state, source, destination)
            {
                return outcome;
            }
            return move_window_to_mark_workspace(state, source, Some(workspace));
        }
        Ok(MarkDestination::Tiling(destination)) => destination,
        Err(error) => return error,
    };
    let source = match source {
        CommandTarget::Container(workspace, node) => (workspace, node),
        CommandTarget::Window(window) => {
            let Some(mapped) = super::mapped_window(state, window) else {
                return failure("No matching node.");
            };
            if state
                .swayward
                .layout
                .workspaces()
                .any(|(_, _, ws)| ws.is_floating(&mapped))
            {
                if let Err(error) = state
                    .swayward
                    .layout
                    .move_window_to_workspace_id(&mapped, destination.0)
                {
                    return failure(error);
                }
                state.swayward.queue_redraw_all();
                return success();
            }
            let Some(source) = state.swayward.layout.tiling_target_for_window(&mapped) else {
                return failure("No matching node.");
            };
            source
        }
    };
    if source.0 == destination.0 && state.swayward.layout.is_tiling_root(source.0, source.1) {
        // Sway wraps the workspace's children first, then the move is a no-op
        // because the mark is inside the wrapper; the old workspace is still
        // arranged (sway/commands/move.c:430-436, 243-246 and 628-635).
        state
            .swayward
            .layout
            .wrap_moved_workspace_root(source.0, source.1, false);
        state.swayward.queue_redraw_all();
        return success();
    }
    let remapped = match state.swayward.layout.move_tiling_subtree_to_node(
        source.0,
        source.1,
        destination.0,
        destination.1,
    ) {
        Ok(remapped) => remapped,
        Err(error) => return failure(error),
    };
    state.swayward.remap_container_marks(remapped);
    state.swayward.queue_redraw_all();
    success()
}

pub(crate) fn to_workspace_focused(
    state: &mut State,
    target: WorkspaceTarget,
    auto_back_and_forth: bool,
) -> super::HandlerResult {
    let Some(focused) = super::targeted::focused_target(state) else {
        return Err(super::failure("Can't move an empty workspace"));
    };
    let auto_back_and_forth = auto_back_and_forth
        && state
            .swayward
            .config
            .borrow()
            .input
            .workspace_auto_back_and_forth;
    super::handled_outcome(move_target_to_workspace(
        state,
        focused,
        target,
        false,
        auto_back_and_forth,
    ))
}

/// `move container|window to workspace|output|mark` refuses a container that
/// is itself global fullscreen before it resolves the destination
/// (sway/commands/move.c:438-441). A child of a global fullscreen split holds
/// no mode of its own and moves.
pub(crate) fn to_mark_focused(state: &mut State, mark: &str) -> super::HandlerResult {
    // Sway rejects an empty focused workspace before it resolves the mark
    // (sway/commands/move.c:430-434).
    let Some(source) = super::targeted::focused_target(state) else {
        return Err(failure("Can't move an empty workspace"));
    };
    refuse_global_fullscreen_move(state, source)?;
    super::handled_outcome(move_target_to_mark(state, source, mark))
}

pub(crate) fn to_output_focused(state: &mut State, target: &OutputTarget) -> super::HandlerResult {
    // Sway rejects an empty focused workspace before it resolves the output
    // (sway/commands/move.c:430-434).
    let Some(focused_target) = super::targeted::focused_target(state) else {
        return Err(failure("Can't move an empty workspace"));
    };
    refuse_global_fullscreen_move(state, focused_target)?;
    let focused = state
        .swayward
        .layout
        .focus_with_output()
        .map(|(window, output)| (window.window.clone(), output.clone()));
    let reference = focused
        .as_ref()
        .and_then(|(window, _)| state.swayward.layout.window_center(window));
    let reference_output = focused.as_ref().map(|(_, output)| output);
    let output = output_target(state, target, reference_output, reference).map_err(|error| {
        wrap_moved_workspace_root(state, focused_target);
        failure(error)
    })?;
    if let Handled::Outcome(outcome) =
        move_tiling_to_output_floating_focus(state, focused_target, &output)
    {
        return super::handled_outcome(outcome);
    }
    if let CommandTarget::Container(workspace, node) = focused_target {
        super::handled_outcome(move_tiling_subtree_to_output(
            state, workspace, node, &output,
        ))?;
    } else {
        // A focused floating-group child moves alone, as a tiled container (sway's
        // `container_is_floating` is root-only, sway/tree/container.c:1041-1049).
        if let Some((window, _)) = &focused {
            state.swayward.layout.detach_floating_group_child(window);
        }
        state.swayward.layout.move_to_output(
            focused.as_ref().map(|(window, _)| window),
            &output,
            None,
            crate::layout::ActivateWindow::No,
        );
    }
    state.swayward.queue_redraw_all();
    Ok(None)
}

pub(crate) fn workspace_to_output_focused(
    state: &mut State,
    target: &OutputTarget,
) -> super::HandlerResult {
    super::handled_outcome(move_workspace_to_output(state, MoveTarget::Focused, target))
}

pub(crate) fn to_output_targeted(
    state: &mut State,
    target: CommandTarget,
    output_target_name: &OutputTarget,
) -> super::HandlerResult {
    refuse_global_fullscreen_move(state, target)?;
    let CommandTarget::Window(target) = target else {
        return Err(failure("command requires a window target"));
    };
    let Some((reference, window)) = super::mapped_window_on_output(state, target) else {
        return Err(failure("No matching node."));
    };
    let reference_point = state.swayward.layout.window_center(&window);
    let output =
        output_target(state, output_target_name, reference, reference_point).map_err(failure)?;
    if let Handled::Outcome(outcome) =
        move_tiling_to_output_floating_focus(state, CommandTarget::Window(target), &output)
    {
        return super::handled_outcome(outcome);
    }
    state.swayward.layout.move_to_output(
        Some(&window),
        &output,
        None,
        crate::layout::ActivateWindow::No,
    );
    state.swayward.queue_redraw_all();
    Ok(None)
}
