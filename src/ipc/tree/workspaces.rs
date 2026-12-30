use super::*;
use crate::layout::floating_tree::StackSlot;

pub(super) struct WorkspaceNodeContext<'a> {
    pub(super) compositor_layout: &'a Layout<Mapped>,
    pub(super) workspace: &'a crate::layout::workspace::Workspace<Mapped>,
    pub(super) output: &'a str,
    pub(super) index: usize,
    pub(super) rect: Rect,
    pub(super) output_origin: Rect,
    pub(super) metadata: &'a TreeMetadata<'a>,
}

pub fn describe_workspaces(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
) -> Vec<Workspace> {
    describe_workspaces_with_marks(
        layout,
        global_space,
        &Default::default(),
        &Default::default(),
    )
}

pub(crate) fn describe_workspaces_with_marks(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
    marks: &WindowMarks,
    container_marks: &ContainerMarks,
) -> Vec<Workspace> {
    let metadata = TreeMetadata::new(layout, marks, container_marks);
    layout
        .monitors()
        .flat_map(|monitor| {
            monitor
                .sway_workspaces()
                .map(move |(index, workspace)| (monitor, index, workspace))
        })
        .filter(|(monitor, _, workspace)| {
            workspace.must_be_kept() || monitor.active_workspace_ref().id() == workspace.id()
        })
        .map(|(monitor, index, workspace)| {
            let focused = layout
                .active_monitor_ref()
                .is_some_and(|active| active.output() == monitor.output())
                && monitor.active_workspace_idx() == index;
            let (node, properties) = describe_workspace(WorkspaceNodeContext {
                compositor_layout: layout,
                workspace,
                output: monitor.output_name(),
                index,
                rect: workspace_rect(global_space, monitor.output(), workspace),
                output_origin: output_rect(global_space, monitor.output()),
                metadata: &metadata,
            });
            workspace_reply(
                node,
                properties,
                focused,
                monitor.active_workspace_idx() == index,
            )
        })
        .collect()
}

/// GET_WORKSPACES entry from a workspace's GET_TREE node. Sway serialises both
/// from the same node and drops the children (`sway/sway/ipc-server.c:836-845`).
fn workspace_reply(
    node: Node,
    properties: swayward_ipc::WorkspaceProperties,
    focused: bool,
    visible: bool,
) -> Workspace {
    let Node {
        border,
        current_border_width,
        deco_rect,
        floating,
        floating_nodes,
        focus,
        focused: _,
        fullscreen_mode,
        geometry,
        id,
        layout,
        marks,
        name,
        orientation,
        percent,
        rect,
        scratchpad_state,
        sticky,
        node_type,
        urgent,
        window,
        window_rect,
        ..
    } = node;
    Workspace {
        border,
        current_border_width,
        deco_rect,
        floating,
        floating_nodes,
        focus,
        focused,
        fullscreen_mode,
        geometry,
        id,
        layout,
        marks,
        name: name.unwrap_or_default(),
        nodes: vec![],
        num: properties.num,
        orientation,
        output: properties.output,
        percent,
        rect,
        representation: properties.representation,
        scratchpad_state,
        sticky,
        node_type,
        urgent,
        visible,
        window,
        window_rect,
    }
}

pub(super) fn describe_workspace_node(context: WorkspaceNodeContext<'_>) -> Node {
    let (mut node, properties) = describe_workspace(context);
    node.properties = NodeProperties::Workspace(properties);
    node
}

/// Whether the workspace is the active one on its output, and whether that
/// output also holds the seat focus.
struct WorkspaceState {
    focused: bool,
    visible: bool,
}

fn workspace_state(context: &WorkspaceNodeContext<'_>) -> WorkspaceState {
    let on_output = |monitor: &crate::layout::monitor::Monitor<Mapped>| {
        monitor.output_name() == context.output
            && monitor.active_workspace_ref().id() == context.workspace.id()
    };
    WorkspaceState {
        focused: context
            .compositor_layout
            .active_monitor_ref()
            .is_some_and(on_output),
        // Visibility is per output, not per seat: the active workspace of
        // every output is on screen, while only one of them holds keyboard
        // focus.
        visible: context.compositor_layout.monitors().any(on_output),
    }
}

/// The workspace node with its properties split out; the node's own
/// `properties` field is left as `None {}`.
fn describe_workspace(
    context: WorkspaceNodeContext<'_>,
) -> (Node, swayward_ipc::WorkspaceProperties) {
    let state = workspace_state(&context);
    let workspace = context.workspace;
    let windows = workspace
        .windows()
        .map(|mapped| (&mapped.window, mapped))
        .collect::<HashMap<_, _>>();
    let (tree, restored) = workspace.ipc_tiling_snapshot();
    let stale_tiling = tree
        .nodes()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| workspace.tiling().ipc_focus_is_stale(*id))
        .collect::<Vec<_>>();
    let find_window = |window: &Window| windows.get(window).copied();
    let mut tiled = tiled_part(&context, &state, tree, &find_window);
    let mut floating_nodes = floating_part(&context, &state, &restored, &find_window);
    let mut focus = std::mem::take(&mut tiled.focus);
    order_focus(
        workspace,
        &mut focus,
        &tiled.nodes,
        &floating_nodes,
        &stale_tiling,
        &find_window,
    );
    let representation = workspace.tiling().has_had_tile().then(|| {
        tree_representation(
            ipc_layout(workspace.tiling().representation_layout()),
            &tiled.nodes,
        )
    });
    set_tabbed_percentages(
        tiled.layout,
        &mut tiled.nodes,
        context.rect,
        workspace.tiling().titlebar_height().round() as i32,
    );
    apply_workspace_visibility(
        tiled.layout,
        &focus,
        &mut tiled.nodes,
        &mut floating_nodes,
        state.visible,
        !workspace.global_fullscreen_orphaned(),
    );
    let mut node = common_node(CommonNodeContext {
        id: workspace_id(workspace.id().get()),
        node_type: NodeType::Workspace,
        layout: tiled.layout,
        orientation: &tiled.orientation,
        name: Some(&workspace.sway_display_name(context.index)),
        rect: context.rect,
        nodes: tiled.nodes,
        floating_nodes,
        focus,
        focused: tiled.focused || state.focused && workspace.active_window().is_none(),
        properties: NodeProperties::None {},
    });
    // Sway reports 1 for every workspace node, independent of whether a child
    // is fullscreen (`ipc_json_describe_workspace`, sway 1.12).
    node.fullscreen_mode = 1;
    node.urgent = workspace.is_urgent();
    let properties = swayward_ipc::WorkspaceProperties {
        num: workspace.sway_display_number(context.index),
        output: context.output.into(),
        representation,
    };
    (node, properties)
}

/// The tiling tree's root, whose layout, children and focus the workspace
/// node adopts.
fn tiled_part<'a>(
    context: &WorkspaceNodeContext<'_>,
    state: &WorkspaceState,
    tree: IpcNode<Window>,
    find_window: &impl Fn(&Window) -> Option<&'a Mapped>,
) -> Node {
    let workspace = context.workspace;
    // Layout geometry is output-relative and already carries the working-area
    // origin: tiled leaves come from `parent_area`, which is the gap-inset
    // working area, and floating positions come from `scale_by_working_area`.
    // Children are therefore translated by the output origin, never by the
    // workspace rect, which would add the exclusive zone and the gaps twice.
    // Only the workspace node itself is reported at `rect`.
    let mut tiled = describe_tiling(
        tree,
        find_window,
        context.output_origin,
        context.metadata.marks,
        context.metadata.container_marks,
    )
    .unwrap_or_else(|| empty_tiling_node(context.rect));
    if !state.focused || workspace.floating_is_active() {
        clear_focused(&mut tiled);
    }
    tiled
}

/// The workspace's floating containers in `workspace->floating` order,
/// bottom to top.
///
/// Sway keeps groups and single windows in that one list
/// (sway/sway/ipc-json.c:532-540). A fullscreen floating view is a tiled
/// tile here, but sway keeps it at its slot in the list
/// (sway/sway/tree/container.c:1186-1218), so it sorts by the stamp it left
/// the floating layer with; one that never had a slot is on top.
///
/// GET_TREE serialises `floating_nodes` from this list and
/// `workspace_for_each_container` walks it in the same order
/// (sway/sway/tree/workspace.c:836-850), so criteria matching and the tree
/// reply agree on the stacking order.
pub(crate) fn stacked_roots(
    workspace: &crate::layout::workspace::Workspace<Mapped>,
) -> Vec<StackSlot<Window>> {
    let stacking = stacking_keys(workspace);
    let restored = workspace.ipc_restored_floating_windows();
    let groups = workspace
        .floating()
        .tree_roots()
        .map(|root| (StackSlot::Tree(root), None));
    let singles = workspace
        .floating()
        .tiles_with_offsets()
        .map(|(tile, _)| tile)
        .chain(
            workspace
                .tiling()
                .tiles()
                .filter(|tile| restored.contains(&tile.window().window)),
        )
        .map(|tile| {
            (
                StackSlot::Window(tile.window().window.clone()),
                tile.floating_stamp(),
            )
        });
    let mut slots = groups.chain(singles).collect::<Vec<_>>();
    // Stable sorting keeps groups ahead of single windows when stamps are missing.
    slots.sort_by_key(|(slot, fallback)| stacking_key(&stacking, slot, *fallback));
    slots.into_iter().map(|(slot, _)| slot).collect()
}

type StackingKeys = HashMap<StackSlot<Window>, (u64, Reverse<usize>)>;

fn stacking_keys(workspace: &crate::layout::workspace::Workspace<Mapped>) -> StackingKeys {
    workspace
        .floating()
        .stacking_stamps()
        .into_iter()
        .enumerate()
        .map(|(index, (slot, stamp))| (slot, (stamp, Reverse(index))))
        .collect()
}

fn stacking_key(
    stacking: &StackingKeys,
    slot: &StackSlot<Window>,
    fallback: Option<u64>,
) -> (u64, Reverse<usize>) {
    stacking
        .get(slot)
        .copied()
        .unwrap_or((fallback.unwrap_or(u64::MAX), Reverse(0)))
}

/// The workspace's floating nodes, in [`stacked_roots`] order.
fn floating_part<'a>(
    context: &WorkspaceNodeContext<'_>,
    state: &WorkspaceState,
    restored: &HashSet<&Window>,
    find_window: &impl Fn(&Window) -> Option<&'a Mapped>,
) -> Vec<Node> {
    let workspace = context.workspace;
    let active_window = state.focused.then(|| workspace.active_window()).flatten();
    let active_group = active_window
        .filter(|_| workspace.floating_is_active())
        .and_then(|active| workspace.floating_tree_root_for_window(&active.window));
    let active_window = active_window.map(Mapped::id);
    let shifts = workspace
        .floating_tree_ipc_shifts()
        .collect::<HashMap<_, _>>();
    let stacking = stacking_keys(workspace);
    let mut floating_nodes = workspace
        .ipc_floating_trees()
        .filter_map(|(root, tree, sticky)| {
            // `container_replace` hands a scratchpad view's membership to the
            // container that `container_split` wraps it in
            // (sway/sway/tree/container.c:1471-1564), so a group holding a
            // scratchpad window is itself the scratchpad container.
            let in_scratchpad =
                tree.any_window(&|window| context.metadata.scratchpad.contains_key(window));
            let mut node = describe_tiling(
                tree,
                find_window,
                context.output_origin,
                context.metadata.marks,
                context.metadata.container_marks,
            )?;
            if let Some(shift) = shifts.get(&root) {
                shift_descendants(&mut node, shift.x.round() as i32, shift.y.round() as i32);
            }
            node.node_type = NodeType::FloatingCon;
            node.floating = Some("user_on".into());
            node.scratchpad_state = Some(if in_scratchpad { "fresh" } else { "none" }.into());
            node.sticky = sticky;
            // A floating group's own tree keeps its internal focus while another layer is
            // active; sway reports a container focused only when it holds the seat focus.
            if active_group != Some(root) {
                clear_focused(&mut node);
            }
            Some((stacking_key(&stacking, &StackSlot::Tree(root), None), node))
        })
        .chain(
            workspace
                .ipc_floating_windows(restored)
                .map(|(tile, layout, sticky, mode)| {
                    let mut node = describe_floating_window(context, tile, &layout);
                    node.sticky = sticky;
                    // A fullscreen floating view keeps its global or workspace mode
                    // (sway/commands/fullscreen.c:47-52, sway/ipc-json.c:619).
                    if let Some(mode) = mode {
                        node.fullscreen_mode = mode as i32;
                    }
                    // With the workspace itself focused no view holds the seat focus, even a
                    // fullscreen floating view that is the tiling tree's only leaf.
                    node.focused = active_window == Some(tile.window().id())
                        && !workspace.is_workspace_focused();
                    let slot = StackSlot::Window(tile.window().window.clone());
                    (stacking_key(&stacking, &slot, tile.floating_stamp()), node)
                }),
        )
        .collect::<Vec<_>>();
    floating_nodes.sort_by_key(|(key, _)| *key);
    floating_nodes.into_iter().map(|(_, node)| node).collect()
}

pub(super) fn shift_descendants(node: &mut Node, dx: i32, dy: i32) {
    for child in &mut node.nodes {
        // A client can ask for any position, so the sum may leave i32.
        child.rect.x = child.rect.x.saturating_add(dx);
        child.rect.y = child.rect.y.saturating_add(dy);
        shift_descendants(child, dx, dy);
    }
}

fn describe_floating_window(
    context: &WorkspaceNodeContext<'_>,
    tile: &crate::layout::tile::Tile<Mapped>,
    layout: &swayward_ipc::WindowLayout,
) -> Node {
    let workspace = context.workspace;
    let (x, y) = layout.tile_pos_in_workspace_view.unwrap_or_default();
    let rect = offset_rect(
        Rectangle::new(
            (x, y).into(),
            (layout.tile_size.0, layout.tile_size.1).into(),
        ),
        context.output_origin,
    );
    let border = tile.sway_border_thickness();
    let deco_rect = workspace.floating().ipc_decoration_rect(tile, layout);
    let frame = ViewFrame {
        rect,
        border: ipc_border(border.0),
        border_width: i32::from(border.1),
        has_titlebar: deco_rect.is_some(),
        edges: ResizeEdge::all(),
    };
    let mut node = describe_window(WindowNodeContext {
        mapped: tile.window(),
        rect,
        border: frame.border,
        border_width: frame.border_width,
        window_rect: frame.window_rect(),
        node_type: NodeType::FloatingCon,
        floating: "user_on",
        parent: Some(context.rect),
        marks: context.metadata.marks,
        in_scratchpad: context
            .metadata
            .scratchpad
            .contains_key(&tile.window().window),
        visible: true,
    });
    node.deco_rect = deco_rect.map_or_else(Rect::default, |rect| {
        offset_rect(rect, context.output_origin)
    });
    node
}

/// Merge floating ids into the tiled focus list, then order it most recent first.
fn order_focus<'a>(
    workspace: &crate::layout::workspace::Workspace<Mapped>,
    focus: &mut Vec<i64>,
    nodes: &[Node],
    floating_nodes: &[Node],
    stale_tiling: &[NodeId],
    find_window: &impl Fn(&Window) -> Option<&'a Mapped>,
) {
    let floating_focus = floating_nodes.iter().rev().map(|node| node.id);
    focus.extend(floating_focus);
    // With a floating container focused, every entry follows the focus stack, which the
    // recency sort reproduces (`focus_inactive_children_iterator`, sway/ipc-json.c:786-807).
    if workspace.floating_is_active() || !workspace.tiling().ipc_focus_follows_history() {
        order_by_recency(
            workspace,
            focus,
            nodes,
            floating_nodes,
            stale_tiling,
            find_window,
        );
    }
    // A fullscreen view floated while focused is the seat focus too: sway
    // raises its old parent and then the view (`container_set_floating`,
    // sway/tree/container.c:969-973).
    if workspace.floating_is_active() || workspace.active_floating_is_fullscreen() {
        // The focused floating container heads the seat stack even when it
        // is not on top, as after a move onto a floating mark stacks it
        // below another view (`seat_set_focus`, sway/input/seat.c).
        let active = workspace
            .active_window()
            .map(|window| window_id(window.id()));
        let index = floating_nodes
            .iter()
            .find(|node| active.is_some_and(|active| node_holds(node, active)))
            .and_then(|node| focus.iter().position(|entry| *entry == node.id));
        if let Some(index) = index {
            let id = focus[index];
            focus.remove(index);
            focus.insert(0, id);
        }
    }
    // A view never focused, such as one mapped under a fullscreen view, and a
    // wrapper the tree created without focusing it joined the tail of the focus
    // stack when they were created and have not moved (`seat_node_from_node`,
    // sway/input/seat.c:327-349). They follow in creation order.
    let mut tail = workspace
        .tiles()
        .filter(|tile| tile.window().focus_timestamp().is_none())
        .map(|tile| (window_id(tile.window().id()), tile.seat_stack_seq()))
        .chain(stale_tiling.iter().map(|id| (container_id(*id), id.0)))
        .collect::<Vec<_>>();
    if tail.is_empty() {
        return;
    }
    let focus_ids = focus.iter().copied().collect::<HashSet<_>>();
    tail.retain(|(id, _)| focus_ids.contains(id));
    tail.sort_unstable_by_key(|(_, seq)| *seq);
    let tail_ids = tail.iter().map(|(id, _)| *id).collect::<HashSet<_>>();
    focus.retain(|id| !tail_ids.contains(id));
    focus.extend(tail.into_iter().map(|(id, _)| id));
}

fn node_holds(node: &Node, id: i64) -> bool {
    node.id == id || node.nodes.iter().any(|child| node_holds(child, id))
}

fn order_by_recency<'a>(
    workspace: &crate::layout::workspace::Workspace<Mapped>,
    focus: &mut [i64],
    nodes: &[Node],
    floating_nodes: &[Node],
    stale_tiling: &[NodeId],
    find_window: &impl Fn(&Window) -> Option<&'a Mapped>,
) {
    let stale_tiling = stale_tiling
        .iter()
        .map(|id| container_id(*id))
        .collect::<HashSet<_>>();
    let focus_timestamps = workspace
        .windows()
        .filter_map(|window| Some((window_id(window.id()), window.focus_timestamp()?)))
        .collect::<HashMap<_, _>>();
    // A node that was never focused joins the tail of sway's focus stack
    // (`seat_node_from_node`, sway/input/seat.c:327-349). So a wrapper that
    // was never focused sorts behind every focused node. A never-focused
    // window beside it was created after the wrapper took every workspace
    // child, so it joined the tail later and sorts behind the wrapper.
    let timestamps = nodes
        .iter()
        .chain(floating_nodes)
        .map(|child| (child.id, newest_focus_timestamp(child, &focus_timestamps)))
        .collect::<HashMap<_, _>>();
    // The tiled list already follows sway's focus stack, which raises a
    // container whenever focus enters it (`seat_set_raw_focus`,
    // sway/input/seat.c). A container keeps that place after the focused
    // view leaves it, so a tiled entry ranks as recent as the last time
    // focus entered it.
    let last_entered = workspace
        .tiling()
        .last_entered_windows()
        .filter_map(|(node, window)| {
            let mapped = find_window(window)?;
            Some((container_id(node), mapped.focus_timestamp()?))
        })
        .chain(
            workspace
                .tiling()
                .entered_by_departed()
                .map(|(node, stamp)| (container_id(node), stamp)),
        )
        .fold(std::collections::HashMap::new(), |mut map, (id, stamp)| {
            let entry = map.entry(id).or_insert(stamp);
            *entry = (*entry).max(stamp);
            map
        });
    // A floating group keeps its place too after a view focus entered it through leaves it.
    let departed = workspace
        .floating()
        .trees_entered_by_departed()
        .map(|(root, stamp)| (container_id(root), stamp))
        .collect::<HashMap<_, _>>();
    // A split a view swapped into without raising it keeps its own place on the stack, below
    // that view's newer focus (`swap_places`, sway/tree/container.c:1718-1764).
    let capped = workspace
        .tiling()
        .capped_entry_stamps()
        .map(|(node, stamp)| (container_id(node), stamp))
        .collect::<std::collections::HashMap<_, _>>();
    focus.sort_by_cached_key(|id| {
        let effective = timestamps.get(id).and_then(|timestamp| {
            capped
                .get(id)
                .copied()
                .or_else(|| (*timestamp).max(last_entered.get(id).max(departed.get(id)).copied()))
        });
        // A container focus entered ranks on the stack even when no view in it holds a
        // focus time of its own, such as one a departed view raised.
        let rank = match (stale_tiling.contains(id), effective.is_some()) {
            (false, true) => 2,
            (true, _) => 1,
            (false, false) => 0,
        };
        Reverse((rank, effective))
    });
}

/// A workspace fullscreen container hides every view outside it, across the
/// tiling and floating layers (`view_is_visible`,
/// `sway/sway/tree/view.c:1187-1193`). A tiling global fullscreen view a
/// `layout` wrap or a `floating` change orphaned hides nothing, in either
/// layer (`tiling_fullscreen_hides` false).
fn apply_workspace_visibility(
    layout: NodeLayout,
    focus: &[i64],
    nodes: &mut [Node],
    floating_nodes: &mut [Node],
    workspace_visible: bool,
    tiling_fullscreen_hides: bool,
) {
    let floating_fullscreen =
        tiling_fullscreen_hides && floating_nodes.iter().any(contains_fullscreen);
    let tiling_fullscreen = if !tiling_fullscreen_hides {
        false
    } else if floating_fullscreen {
        // A tiled global fullscreen view beside the floating workspace fullscreen is visible
        // too (`container_is_fullscreen_or_child`, sway/tree/view.c:1195-1201).
        if !apply_fullscreen_state(nodes, workspace_visible) {
            for node in nodes.iter_mut() {
                set_windows_visible(node, false);
            }
        }
        false
    } else {
        apply_fullscreen_state(nodes, workspace_visible)
    };
    if !tiling_fullscreen && !floating_fullscreen {
        set_child_windows_visible(layout, focus, nodes, workspace_visible);
    }
    for node in floating_nodes {
        let shown = !tiling_fullscreen && (!floating_fullscreen || contains_fullscreen(node));
        // A sticky container and its children skip the workspace check: one left on a
        // hidden workspace by output evacuation still reports visible
        // (`container_is_sticky_or_child`, sway/sway/tree/view.c:1176-1179).
        set_windows_visible(node, (workspace_visible || node.sticky) && shown);
        // Inside the floating group that holds the fullscreen view, only that
        // view is visible (`view_is_visible`, sway/tree/view.c:1187-1193).
        if shown && floating_fullscreen && node.fullscreen_mode == 0 {
            apply_fullscreen_state(&mut node.nodes, workspace_visible);
        }
        if tiling_fullscreen {
            clear_focused(node);
        }
    }
}
