use swayward_config::Action;
use swayward_ipc::command::{Border, FocusedNode};
use swayward_ipc::legacy::SizeChange;
use swayward_ipc::CommandOutcome;

use super::{failure, parse_boolean, CommandTarget, ResizeAmount, ResizeAxis, ResizeUnit, Toggle};
use crate::swayward::State;

fn target_window(
    state: &State,
    target: CommandTarget,
    container_error: &str,
) -> Result<smithay::desktop::Window, CommandOutcome> {
    let CommandTarget::Window(target) = target else {
        return Err(failure(container_error));
    };
    super::mapped_window(state, target).ok_or_else(|| failure("No matching node."))
}

fn apply_sticky(
    state: &mut State,
    target: Option<CommandTarget>,
    window: &smithay::desktop::Window,
    value: &str,
) -> Result<(), CommandOutcome> {
    if state.swayward.layout.is_scratchpad_hidden(window) {
        return Ok(());
    }
    let applied = match target {
        Some(CommandTarget::Container(workspace, node)) => state
            .swayward
            .layout
            .set_floating_group_sticky(workspace, node, value),
        Some(CommandTarget::Window(_)) | None => None,
    };
    if !applied.unwrap_or_else(|| state.swayward.layout.set_window_sticky(window, value)) {
        return Err(failure("Expected output to have a workspace"));
    }
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn sticky(
    state: &mut State,
    target: CommandTarget,
    value: &str,
) -> Result<(), CommandOutcome> {
    let window = match target {
        CommandTarget::Container(workspace, node) => {
            if state
                .swayward
                .layout
                .set_split_sticky(workspace, node, value)
            {
                return Ok(());
            }
            state
                .swayward
                .layout
                .window_in_node(workspace, node)
                .ok_or_else(|| failure("No matching node."))?
        }
        CommandTarget::Window(_) => target_window(state, target, "No matching node.")?,
    };
    apply_sticky(state, Some(target), &window, value)
}

pub(super) fn urgent(
    state: &mut State,
    target: CommandTarget,
    value: &str,
) -> Result<(), CommandOutcome> {
    let CommandTarget::Window(target) = target else {
        // CMD_INVALID (`sway/sway/commands/urgent.c:18-20`).
        return Err(swayward_ipc::command::parse_error(
            "Only views can be urgent",
        ));
    };
    let urgent = state
        .swayward
        .layout
        .windows()
        .find_map(|(_, window)| (window.id() == target).then(|| window.is_urgent()))
        .ok_or_else(|| failure("No matching node."))?;
    let urgent = parse_boolean(value, urgent);
    // Sway refuses only when the view's container is the seat's focused
    // container; a focused parent split leaves the view open to urgency
    // (`view_set_urgent`, sway/sway/tree/view.c:1209-1213).
    if urgent
        && matches!(super::targeted::focused_node(state), FocusedNode::View)
        && super::targeted::focused_target(state) == Some(CommandTarget::Window(target))
    {
        return Ok(());
    }
    state.swayward.set_window_urgent(target, urgent);
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn opacity(
    state: &mut State,
    target: CommandTarget,
    value: f32,
    relative: bool,
) -> Result<(), CommandOutcome> {
    let windows = match target {
        CommandTarget::Window(target) => {
            state.swayward.layout.windows().find_map(|(_, mapped)| {
                (mapped.id() == target).then(|| vec![mapped.window.clone()])
            })
        }
        // Sway sets the container's alpha, which the scene applies to every
        // view below it, a floating group included (`cmd_opacity`,
        // sway/commands/opacity.c:15-44); set it on each window instead.
        CommandTarget::Container(workspace, node) => {
            state.swayward.layout.container_windows(workspace, node)
        }
    }
    .ok_or_else(|| failure("No matching node."))?;

    let mut result = Ok(());
    state.swayward.layout.with_windows_mut(|mapped, _| {
        if windows.contains(&mapped.window) {
            let opacity = if relative {
                mapped.command_opacity() + value
            } else {
                value
            };
            if (0. ..=1.).contains(&opacity) {
                mapped.set_command_opacity(opacity);
            } else {
                result = Err(failure("opacity value out of bounds"));
            }
        }
    });
    if result.is_ok() {
        state.swayward.queue_redraw_all();
    }
    result
}

pub(super) fn title_format(
    state: &mut State,
    target: CommandTarget,
    format: &str,
) -> Result<(), CommandOutcome> {
    let CommandTarget::Window(target) = target else {
        let CommandTarget::Container(workspace, node) = target else {
            unreachable!()
        };
        if !state
            .swayward
            .layout
            .set_tiling_node_title_format(workspace, node, format.to_owned())
        {
            return Err(failure("No matching node."));
        }
        state.swayward.queue_redraw_all();
        return Ok(());
    };
    let mut window = None;
    state.swayward.layout.with_windows_mut(|mapped, _| {
        if mapped.id() == target {
            mapped.set_title_format(format.to_owned());
            window = Some(mapped.window.clone());
        }
    });
    let Some(window) = window else {
        return Err(failure("No matching node."));
    };
    state.swayward.layout.update_window(&window, None);
    state.swayward.queue_redraw_all();
    Ok(())
}

pub(super) fn border(
    state: &mut State,
    target: CommandTarget,
    border: &Border,
) -> Result<(), CommandOutcome> {
    let window = target_window(state, target, "Only views can have borders")?;
    state
        .swayward
        .layout
        .set_window_border(&window, border.style, border.width)
        .map_err(failure)?;
    state.swayward.queue_redraw_all();
    Ok(())
}

/// What a targeted command acts on, by stable id. The handler resolves the
/// live container from it when it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Subject {
    View(crate::window::mapped::MappedId),
    Container(crate::layout::tiling_tree::NodeId),
}

impl From<CommandTarget> for Subject {
    fn from(target: CommandTarget) -> Self {
        match target {
            CommandTarget::Window(id) => Subject::View(id),
            CommandTarget::Container(_, node) => Subject::Container(node),
        }
    }
}

/// `floating` on a container whose toplevel ancestor is the floating group
/// rooted at `node` or contains it, or is `node` tiled on `workspace`.
fn set_container_floating(
    state: &mut State,
    workspace: crate::layout::workspace::WorkspaceId,
    node: crate::layout::tiling_tree::NodeId,
    mode: Toggle,
) -> Result<(), CommandOutcome> {
    let layout = &state.swayward.layout;
    let Some(is_floating) = layout
        .workspace(workspace)
        .filter(|ws| ws.contains_swap_node(node))
        .map(|ws| ws.floating().tree_root_for_node(node).is_some())
    else {
        return Err(failure("No matching node."));
    };
    let floating = match mode {
        Toggle::Enable => true,
        Toggle::Disable => false,
        Toggle::Toggle => !is_floating,
    };
    // `container_set_floating` returns before its window event when nothing
    // changes (sway/tree/container.c:941-944).
    if floating == is_floating {
        return Ok(());
    }
    let Some(root) = state
        .swayward
        .layout
        .set_container_floating(workspace, node, floating)
    else {
        return Err(failure("No matching node."));
    };
    state.ipc_refresh_layout();
    state.ipc_emit_window_change(
        "floating",
        crate::ipc::tree::container_id(root),
        |container| {
            if floating {
                container["type"] = "floating_con".into();
                container["floating"] = "user_on".into();
            }
        },
    );
    state.swayward.queue_redraw_all();
    Ok(())
}

/// Sway's `floating` on a matched container (`cmd_floating`,
/// sway/commands/floating.c:17-60), branch for branch. `subject` is resolved
/// against the live tree here, so an earlier command of a comma list (`move
/// scratchpad`, `scratchpad show`, a move) decides what this one sees.
pub(super) fn floating(
    state: &mut State,
    subject: Subject,
    mode: Toggle,
) -> Result<(), CommandOutcome> {
    use crate::layout::ScratchpadPlace;

    let layout = &state.swayward.layout;
    let (place, live) = match subject {
        Subject::View(id) => {
            let window =
                super::mapped_window(state, id).ok_or_else(|| failure("No matching node."))?;
            (layout.window_scratchpad_place(&window), Err(window))
        }
        Subject::Container(node) => (layout.container_scratchpad_place(node), Ok(node)),
    };
    match place {
        // `container_is_scratchpad_hidden` (floating.c:35-38): a hidden view
        // or the root of a hidden group.
        ScratchpadPlace::Hidden => return Err(hidden_scratchpad_floating_error()),
        // A split or view below a hidden group's root walks up to that root
        // (floating.c:40-46), a scratchpad container and so floating
        // (sway/tree/container.c:1055-1064). `enable` changes nothing
        // (container.c:941-944). `disable` and `toggle` tile a root with no
        // workspace, which crashes sway 1.12, so swayward refuses them with
        // the hidden-container error: there is no sway reply to match.
        ScratchpadPlace::InHiddenGroup => {
            return match mode {
                Toggle::Enable => Ok(()),
                Toggle::Disable | Toggle::Toggle => Err(hidden_scratchpad_floating_error()),
            };
        }
        ScratchpadPlace::NotHidden => {}
    }
    match live {
        // A split: its toplevel ancestor is the floating group holding it,
        // or itself when tiled (floating.c:40-46).
        Ok(node) => {
            let workspace = state
                .swayward
                .layout
                .workspace_containing_node(node)
                .ok_or_else(|| failure("No matching node."))?;
            set_container_floating(state, workspace, node, mode)
        }
        // A view: the layout floats or tiles its toplevel ancestor, the
        // floating group holding it or the view itself.
        Err(window) => {
            set_window_floating(state, &window, mode);
            state.swayward.queue_redraw_all();
            Ok(())
        }
    }
}

/// Sway's CMD_INVALID for `floating` on a hidden scratchpad container, so the
/// reply sets `parse_error: true` (sway/commands/floating.c:35-38).
fn hidden_scratchpad_floating_error() -> CommandOutcome {
    swayward_ipc::command::parse_error("Can't change floating on hidden scratchpad container")
}

/// Sway's `floating` on one view. A fullscreen view keeps its fullscreen
/// across the change (`container_set_floating`, sway/tree/container.c:941-1011).
fn set_window_floating(state: &mut State, window: &smithay::desktop::Window, mode: Toggle) {
    let floating = match mode {
        Toggle::Enable => Some(true),
        Toggle::Disable => Some(false),
        Toggle::Toggle => None,
    };
    let layout = &mut state.swayward.layout;
    if !layout.set_fullscreen_window_floating(window, floating) {
        match floating {
            Some(floating) => layout.set_window_floating(Some(window), floating),
            None => layout.toggle_window_floating(Some(window)),
        }
    }
    // `cmd_floating` ends by arranging the view's workspace
    // (sway/commands/floating.c:53-56).
    layout.arrange_sway_workspace_of(window);
}

pub(super) fn kill(state: &mut State, subject: Subject) -> Result<(), CommandOutcome> {
    let targets = match subject {
        Subject::View(target) => vec![target.get()],
        // Sway closes every view below the matched container, including
        // splits in the hidden scratchpad (`cmd_kill`, sway/commands/kill.c:15-31).
        Subject::Container(node) => {
            let layout = &state.swayward.layout;
            let windows = layout
                .workspace_containing_node(node)
                .and_then(|workspace| layout.container_windows(workspace, node))
                .or_else(|| layout.hidden_scratchpad_node_windows(node))
                .ok_or_else(|| failure("No matching node."))?;
            state
                .swayward
                .layout
                .windows()
                .filter(|(_, mapped)| windows.contains(&mapped.window))
                .map(|(_, mapped)| mapped.id().get())
                .collect()
        }
    };
    for target in targets {
        state.do_action(Action::CloseWindowById(target), false);
    }
    Ok(())
}

fn set_size_change(amount: ResizeAmount, floating: bool) -> Option<SizeChange> {
    (amount.amount > 0).then(|| match amount.unit {
        ResizeUnit::Pixels | ResizeUnit::Default if floating => SizeChange::SetFixed(amount.amount),
        ResizeUnit::Pixels => SizeChange::SetFixed(amount.amount),
        ResizeUnit::Default | ResizeUnit::PercentagePoints => {
            SizeChange::SetProportion(f64::from(amount.amount))
        }
    })
}

pub(super) fn resize_set(
    state: &mut State,
    target: CommandTarget,
    width: Option<ResizeAmount>,
    height: Option<ResizeAmount>,
) -> Result<(), CommandOutcome> {
    // The same resolution as `resize grow|shrink`: the mapped window's own
    // flag lags a `floating enable` earlier in the same command.
    let target = ResolvedResizeTarget::resolve(state, target)?;
    let floating = target.is_floating();
    let width = width.and_then(|amount| set_size_change(amount, floating));
    let height = height.and_then(|amount| set_size_change(amount, floating));
    match target {
        ResolvedResizeTarget::Window { window, .. } => {
            state
                .swayward
                .layout
                .set_window_size_sway(&window, width, height);
        }
        ResolvedResizeTarget::FloatingRoot { workspace, root } => {
            set_floating_tree_size(state, workspace, root, width, height);
        }
        ResolvedResizeTarget::FloatingChild {
            workspace,
            root,
            node,
        } => {
            state
                .swayward
                .layout
                .set_floating_tree_node_size_sway(workspace, root, node, width, height);
        }
        ResolvedResizeTarget::Container { workspace, node } => {
            state
                .swayward
                .layout
                .set_tiling_node_size_sway(workspace, node, width, height);
        }
    }
    Ok(())
}

/// `resize set` on a floating group root: px and the unitless default are
/// outer pixels, ppt is a share of the workspace (resize_set_floating,
/// sway/commands/resize.c:341-401).
fn set_floating_tree_size(
    state: &mut State,
    workspace: crate::layout::workspace::WorkspaceId,
    root: crate::layout::tiling_tree::NodeId,
    width: Option<SizeChange>,
    height: Option<SizeChange>,
) {
    let area = state
        .swayward
        .layout
        .workspaces()
        .find(|(_, _, ws)| ws.id() == workspace)
        .map(|(_, _, ws)| ws.working_area().size)
        .unwrap_or_default();
    let pixels = |change: Option<SizeChange>, available: f64| match change? {
        SizeChange::SetFixed(px) => Some(f64::from(px)),
        SizeChange::SetProportion(ppt) => Some((available * ppt / 100.).trunc()),
        SizeChange::AdjustFixed(_) | SizeChange::AdjustProportion(_) => None,
    };
    let width = pixels(width, area.w);
    let height = pixels(height, area.h);
    state
        .swayward
        .layout
        .set_floating_tree_size(workspace, root, width, height);
}

enum ResolvedResizeTarget {
    Window {
        window: smithay::desktop::Window,
        floating: bool,
    },
    Container {
        workspace: crate::layout::workspace::WorkspaceId,
        node: crate::layout::tiling_tree::NodeId,
    },
    /// A floated container: sway's `container_is_floating` is true for it, so
    /// it resizes as one floating container, in px.
    FloatingRoot {
        workspace: crate::layout::workspace::WorkspaceId,
        root: crate::layout::tiling_tree::NodeId,
    },
    /// A split nested inside a floating group: `container_is_floating` is
    /// false for it (sway/commands/resize.c:523), so it resizes like a tiled
    /// container, but against its own tree rather than the workspace's.
    FloatingChild {
        workspace: crate::layout::workspace::WorkspaceId,
        root: crate::layout::tiling_tree::NodeId,
        node: crate::layout::tiling_tree::NodeId,
    },
}

impl ResolvedResizeTarget {
    fn resolve(state: &State, target: CommandTarget) -> Result<Self, CommandOutcome> {
        match target {
            CommandTarget::Window(target) => {
                let Some(mapped) = state
                    .swayward
                    .layout
                    .windows()
                    .find_map(|(_, mapped)| (mapped.id() == target).then_some(mapped))
                else {
                    return Err(failure("No matching node."));
                };
                let window = mapped.window.clone();
                // A floating group's child is a tiled child of the group, as
                // `container_is_floating` is true only for the root
                // (sway/commands/resize.c:523). Ask the layout: the mapped
                // window's own flag lags a `floating enable` in the same batch.
                // A fullscreen floating view counts too: sway keeps it in
                // `ws->floating`. Differential seeds 30971, 32275, 32541.
                let floating = state.swayward.layout.workspaces().any(|(_, _, ws)| {
                    ws.window_is_floating_root(&window) || ws.window_is_fullscreen_floating(&window)
                });
                if state.swayward.layout.is_scratchpad_hidden(&window) {
                    return Err(failure("Cannot resize a hidden scratchpad container"));
                }
                Ok(Self::Window { window, floating })
            }
            CommandTarget::Container(workspace, node) => Ok(
                match state
                    .swayward
                    .layout
                    .floating_tree_root_for_node(workspace, node)
                {
                    Some(root) if root == node => Self::FloatingRoot { workspace, root },
                    Some(root) => Self::FloatingChild {
                        workspace,
                        root,
                        node,
                    },
                    None => Self::Container { workspace, node },
                },
            ),
        }
    }

    fn is_floating(&self) -> bool {
        matches!(
            self,
            Self::Window { floating: true, .. } | Self::FloatingRoot { .. }
        )
    }
}

fn resize_change(
    grow: bool,
    first: ResizeAmount,
    second: Option<ResizeAmount>,
    floating: bool,
) -> SizeChange {
    let selected = super::movement::select_resize_amount(first, second, floating);
    let sign = if grow { 1 } else { -1 };
    let amount = selected.amount.saturating_mul(sign);
    match selected.unit {
        ResizeUnit::Default if floating => SizeChange::AdjustFixed(amount),
        ResizeUnit::Pixels => SizeChange::AdjustFixed(amount),
        ResizeUnit::Default | ResizeUnit::PercentagePoints => {
            SizeChange::AdjustProportion(f64::from(amount))
        }
    }
}

fn resize_edge(axis: ResizeAxis) -> crate::utils::ResizeEdge {
    match axis {
        ResizeAxis::Up => crate::utils::ResizeEdge::TOP,
        ResizeAxis::Down => crate::utils::ResizeEdge::BOTTOM,
        ResizeAxis::Left => crate::utils::ResizeEdge::LEFT,
        ResizeAxis::Right => crate::utils::ResizeEdge::RIGHT,
        ResizeAxis::Width | ResizeAxis::Height => unreachable!(),
    }
}

fn apply_resize(
    state: &mut State,
    target: ResolvedResizeTarget,
    axis: ResizeAxis,
    change: SizeChange,
) -> Option<bool> {
    let edge_and_axis = |axis| match axis {
        ResizeAxis::Width => (None, true),
        ResizeAxis::Height => (None, false),
        direction => {
            let edge = resize_edge(direction);
            (
                Some(edge),
                edge.intersects(crate::utils::ResizeEdge::LEFT_RIGHT),
            )
        }
    };
    if let (
        ResolvedResizeTarget::Window {
            window,
            floating: true,
        },
        SizeChange::AdjustFixed(amount),
    ) = (&target, change)
    {
        // A fullscreen floating view is still in `ws->floating`, so sway resizes its
        // pending box (sway/commands/resize.c:180-230). Oracle rows
        // fullscreen_floating_view_px_resize, fullscreen_floating_view_px_grow_two_outputs.
        let (edge, horizontal) = edge_and_axis(axis);
        if let Some(changed) = state
            .swayward
            .layout
            .adjust_fullscreen_floating_view(window, edge, horizontal, amount)
        {
            return Some(changed);
        }
    }
    match (target, axis) {
        (ResolvedResizeTarget::Window { window, .. }, ResizeAxis::Width) => state
            .swayward
            .layout
            .set_window_width(Some(&window), change),
        (ResolvedResizeTarget::Window { window, .. }, ResizeAxis::Height) => state
            .swayward
            .layout
            .set_window_height(Some(&window), change),
        (ResolvedResizeTarget::Container { workspace, node }, ResizeAxis::Width) => state
            .swayward
            .layout
            .resize_tiling_node(workspace, node, true, change),
        (ResolvedResizeTarget::Container { workspace, node }, ResizeAxis::Height) => state
            .swayward
            .layout
            .resize_tiling_node(workspace, node, false, change),
        (ResolvedResizeTarget::Window { window, .. }, direction) => state
            .swayward
            .layout
            .resize_window_edge(Some(&window), resize_edge(direction), change),
        (ResolvedResizeTarget::Container { workspace, node }, direction) => state
            .swayward
            .layout
            .resize_tiling_node_edge(workspace, node, resize_edge(direction), change),
        (
            ResolvedResizeTarget::FloatingChild {
                workspace,
                root,
                node,
            },
            ResizeAxis::Width,
        ) => state
            .swayward
            .layout
            .resize_floating_tree_node(workspace, root, node, true, change),
        (
            ResolvedResizeTarget::FloatingChild {
                workspace,
                root,
                node,
            },
            ResizeAxis::Height,
        ) => state
            .swayward
            .layout
            .resize_floating_tree_node(workspace, root, node, false, change),
        (
            ResolvedResizeTarget::FloatingChild {
                workspace,
                root,
                node,
            },
            direction,
        ) => state.swayward.layout.resize_floating_tree_node_edge(
            workspace,
            root,
            node,
            resize_edge(direction),
            change,
        ),
        (ResolvedResizeTarget::FloatingRoot { workspace, root }, axis) => {
            // resize_change picked px or the unitless default for a floating
            // target; a ppt-only request never reaches here.
            let (SizeChange::AdjustFixed(amount) | SizeChange::SetFixed(amount)) = change else {
                return Some(false);
            };
            let (edge, horizontal) = edge_and_axis(axis);
            state
                .swayward
                .layout
                .adjust_floating_tree_size(workspace, root, edge, horizontal, amount)
        }
    }
}

pub(super) fn resize(
    state: &mut State,
    target: CommandTarget,
    grow: bool,
    axis: ResizeAxis,
    first: ResizeAmount,
    second: Option<ResizeAmount>,
) -> Result<(), CommandOutcome> {
    let target = ResolvedResizeTarget::resolve(state, target)?;
    if target.is_floating()
        && [Some(first), second]
            .into_iter()
            .flatten()
            .all(|amount| amount.unit == ResizeUnit::PercentagePoints)
    {
        // sway/commands/resize.c:521-537
        return Err(swayward_ipc::command::parse_error(
            "Floating containers cannot use ppt measurements",
        ));
    }
    let change = resize_change(grow, first, second, target.is_floating());
    if apply_resize(state, target, axis, change) == Some(false) {
        return Err(swayward_ipc::command::parse_error(
            "Cannot resize any further",
        ));
    }
    Ok(())
}

pub(super) fn opacity_focused(
    state: &mut State,
    value: f32,
    relative: bool,
) -> super::HandlerResult {
    // `sway/sway/commands/opacity.c:15-18`: a focused workspace is no
    // container.
    let target = super::targeted::focused_target(state)
        .filter(|_| super::targeted::focused_node(state) != FocusedNode::Nothing);
    let Some(target) = target else {
        return Err(failure("No current container"));
    };
    super::handled(opacity(state, target, value, relative))
}

pub(super) fn title_format_focused(state: &mut State, format: &str) -> super::HandlerResult {
    // `sway/sway/commands/title_format.c:14-18`: a focused workspace is no
    // container.
    let target = super::targeted::focused_target(state)
        .filter(|_| super::targeted::focused_node(state) != FocusedNode::Nothing);
    let Some(target) = target else {
        return Err(swayward_ipc::command::parse_error(
            "Only valid containers can have a title_format",
        ));
    };
    super::handled(title_format(state, target, format))
}

pub(super) fn inhibit_idle_focused(
    state: &mut State,
    mode: swayward_ipc::command::InhibitIdleMode,
) -> super::HandlerResult {
    // `sway/sway/commands/inhibit_idle.c:13-17`.
    if super::targeted::focused_node(state) != FocusedNode::View {
        return Err(swayward_ipc::command::parse_error(
            "Only views can have idle inhibitors",
        ));
    }
    let Some(target) = super::targeted::focused_target(state) else {
        return Err(failure("No matching node."));
    };
    super::handled(super::targeted::set_inhibit_idle(state, target, mode))
}

pub(super) fn allow_tearing_focused(state: &mut State, allow: bool) -> super::HandlerResult {
    // `sway/sway/commands/allow_tearing.c:12-15`.
    let target = view_target(state, "Tearing can only be allowed on views")?;
    super::handled(super::targeted::set_allow_tearing(state, target, allow))
}

pub(super) fn max_render_time_focused(state: &mut State, msec: i32) -> super::HandlerResult {
    // `sway/sway/commands/max_render_time.c:23-27`.
    let target = view_target(state, "Only views can have a max_render_time")?;
    super::handled(super::targeted::set_max_render_time(state, target, msec))
}

/// The focused view, or sway's CMD_INVALID `error` when none is focused.
fn view_target(state: &State, error: &str) -> Result<CommandTarget, CommandOutcome> {
    if super::targeted::focused_node(state) != FocusedNode::View {
        return Err(swayward_ipc::command::parse_error(error));
    }
    super::targeted::focused_target(state).ok_or_else(|| failure("No matching node."))
}

pub(super) fn shortcuts_inhibitor_focused(state: &mut State, enable: bool) -> super::HandlerResult {
    // `sway/sway/commands/shortcuts_inhibitor.c:14-18`.
    if super::targeted::focused_node(state) != FocusedNode::View {
        return Err(swayward_ipc::command::parse_error(
            "Only views can have shortcuts inhibitors",
        ));
    }
    let Some(target) = super::targeted::focused_target(state) else {
        return Err(failure("No matching node."));
    };
    super::handled(super::targeted::set_shortcuts_inhibitor(
        state, target, enable,
    ))
}

pub(super) fn sticky_focused(state: &mut State, value: &str) -> super::HandlerResult {
    if state
        .swayward
        .layout
        .active_workspace()
        .is_some_and(|workspace| workspace.is_workspace_focused())
    {
        return Err(super::failure("No current container"));
    }
    let target = super::targeted::focused_target(state);
    let container_window = match target {
        Some(CommandTarget::Container(workspace, node)) => {
            if state
                .swayward
                .layout
                .set_split_sticky(workspace, node, value)
            {
                return Err(super::success());
            }
            state.swayward.layout.window_in_node(workspace, node)
        }
        _ => None,
    };
    let window = container_window.or_else(|| {
        state
            .swayward
            .layout
            .focus()
            .map(|mapped| mapped.window.clone())
    });
    let Some(window) = window else {
        return Err(super::failure("No current container"));
    };
    if state.swayward.layout.is_scratchpad_hidden(&window) {
        return Err(super::success());
    }
    super::handled(apply_sticky(state, target, &window, value))
}

pub(super) fn border_focused(state: &mut State, border: &Border) -> super::HandlerResult {
    // `border` checks for a view before anything else, so a well-formed
    // border command without one is refused as CMD_INVALID
    // (`sway/sway/commands/border.c:61-67`). With criteria the command runs
    // through the targeted path on each match instead, and no match is
    // `No matching node.` (`sway/sway/commands.c:301-303`).
    let target = super::targeted::focused_target(state)
        .filter(|_| super::targeted::focused_node(state) == FocusedNode::View);
    let Some(target) = target else {
        return Err(swayward_ipc::command::parse_error(
            "Only views can have borders",
        ));
    };
    super::handled(self::border(state, target, border))
}

pub(super) fn floating_focused(state: &mut State, mode: Toggle) -> super::HandlerResult {
    // Disabling floating on the wrapper leaves it tiled; enabling floats the whole tree, which
    // `set_container_floating` already does for a focused root.
    if mode == Toggle::Disable {
        if let Some(workspace) = state.swayward.layout.active_workspace_mut() {
            if workspace.wrap_and_focus_workspace_children().is_some() {
                state.swayward.queue_redraw_all();
                return Ok(None);
            }
        }
    }
    if let Some(CommandTarget::Container(workspace, node)) = super::targeted::focused_target(state)
    {
        set_container_floating(state, workspace, node, mode)?;
        return Err(super::success());
    }
    let Some(window) = state
        .swayward
        .layout
        .focus()
        .map(|mapped| mapped.window.clone())
    else {
        return Err(swayward_ipc::command::parse_error(
            "Can't float an empty workspace",
        ));
    };
    set_window_floating(state, &window, mode);
    state.swayward.queue_redraw_all();
    Ok(None)
}

pub(super) fn urgent_focused(state: &mut State, value: &str) -> super::HandlerResult {
    // `sway/sway/commands/urgent.c:14-17`: a focused workspace is no
    // container.
    let target = super::targeted::focused_target(state)
        .filter(|_| super::targeted::focused_node(state) != FocusedNode::Nothing);
    let Some(target) = target else {
        return Err(failure("No current container"));
    };
    super::handled(urgent(state, target, value))
}

/// `kill` with no criteria. With the workspace itself focused it closes every
/// view on it; otherwise it closes the focused container and its children
/// (`cmd_kill`, sway/sway/commands/kill.c:15-30).
pub(super) fn kill_focused(state: &mut State) -> super::HandlerResult {
    let workspace_windows = state
        .swayward
        .layout
        .active_workspace()
        .and_then(|workspace| {
            workspace.is_workspace_focused().then(|| {
                workspace
                    .windows()
                    .map(|window| window.id().get())
                    .collect::<Vec<_>>()
            })
        });
    if let Some(windows) = workspace_windows {
        for window in windows {
            state.do_action(Action::CloseWindowById(window), false);
        }
    } else if let Some(target) = super::targeted::focused_target(state) {
        kill(state, target.into())?;
    }
    Ok(None)
}

pub(super) fn resize_set_focused(
    state: &mut State,
    width: Option<ResizeAmount>,
    height: Option<ResizeAmount>,
) -> super::HandlerResult {
    let target = focused_resize_target(state)?;
    super::handled(resize_set(state, target, width, height))
}

/// sway's handler_context.container is NULL when a workspace holds focus, so
/// cmd_resize refuses before parsing set/grow/shrink (sway/commands/resize.c:559-562).
fn focused_resize_target(state: &State) -> Result<CommandTarget, CommandOutcome> {
    let workspace_focused = state
        .swayward
        .layout
        .active_workspace()
        .is_some_and(|workspace| workspace.is_workspace_focused());
    match super::targeted::focused_target(state) {
        Some(target) if !workspace_focused => Ok(target),
        _ => Err(swayward_ipc::command::parse_error("Cannot resize nothing")),
    }
}

pub(super) fn resize_focused(
    state: &mut State,
    grow: bool,
    axis: ResizeAxis,
    first: ResizeAmount,
    second: Option<ResizeAmount>,
) -> super::HandlerResult {
    let target = focused_resize_target(state)?;
    super::handled(resize(state, target, grow, axis, first, second))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_set_preserves_units_and_nonpositive_sentinels() {
        let amount = |amount, unit| ResizeAmount { amount, unit };
        assert_eq!(
            set_size_change(amount(50, ResizeUnit::Default), false),
            Some(SizeChange::SetProportion(50.))
        );
        assert_eq!(
            set_size_change(amount(50, ResizeUnit::Default), true),
            Some(SizeChange::SetFixed(50))
        );
        assert_eq!(
            set_size_change(amount(50, ResizeUnit::PercentagePoints), true),
            Some(SizeChange::SetProportion(50.))
        );
        assert_eq!(set_size_change(amount(0, ResizeUnit::Pixels), false), None);
        assert_eq!(
            set_size_change(amount(-1, ResizeUnit::PercentagePoints), true),
            None
        );
    }
}
