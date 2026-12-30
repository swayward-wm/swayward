use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use smithay::desktop::{Space, Window};
use smithay::utils::{Logical, Rectangle};
use swayward_ipc::{
    IdleInhibitors, Node, NodeBorder, NodeLayout, NodeProperties, NodeType, Output, OutputFeatures,
    OutputMode, OutputProperties, Rect, ViewProperties, Workspace,
};

use crate::layout::tiling_tree::{IpcNode, Layout as TreeLayout, NodeId};
use crate::layout::{Layout, LayoutElement as _};
use crate::swayward::{ContainerMarks, WindowMarks};
use crate::utils::{with_toplevel_role, ResizeEdge};
use crate::window::mapped::MappedId;
use crate::window::Mapped;

mod geometry;
mod ids;
mod node;
mod outputs;
mod visibility;
mod workspaces;

use geometry::*;
pub(crate) use ids::{container_id, window_id, window_id_from_raw, workspace_id};
use ids::{ipc_layout, orientation, output_id};
pub(crate) use node::describe_tiling;
use node::*;
use outputs::{describe_output_node, output_focus_rank};
pub use outputs::{describe_outputs, describe_outputs_with_state, OutputState};
#[cfg(test)]
pub(crate) use outputs::{sway_subpixel_hinting, sway_transform};
use visibility::*;
pub use workspaces::describe_workspaces;
use workspaces::{describe_workspace_node, WorkspaceNodeContext};
pub(crate) use workspaces::{describe_workspaces_with_marks, stacked_roots};

#[cfg(test)]
thread_local! {
    /// How many trees this thread described.
    static DESCRIBE_TREE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many trees this thread described, for tests that pin when the event
/// bridge describes one.
#[cfg(test)]
pub(crate) fn describe_tree_calls() -> usize {
    DESCRIBE_TREE_CALLS.with(std::cell::Cell::get)
}

const ROOT_ID: i64 = 1;
const SCRATCH_OUTPUT_ID: i64 = i32::MAX as i64;
const SCRATCH_WORKSPACE_ID: i64 = SCRATCH_OUTPUT_ID - 1;
const ID_NAMESPACE_SIZE: i64 = 100_000_000;
const OUTPUT_ID_BASE: i64 = ID_NAMESPACE_SIZE;
const WORKSPACE_ID_BASE: i64 = 2 * ID_NAMESPACE_SIZE;
const CONTAINER_ID_BASE: i64 = 3 * ID_NAMESPACE_SIZE;
const WINDOW_ID_BASE: i64 = 4 * ID_NAMESPACE_SIZE;

struct TreeMetadata<'a> {
    marks: &'a WindowMarks,
    container_marks: &'a ContainerMarks,
    scratchpad: HashMap<&'a Window, usize>,
}

impl<'a> TreeMetadata<'a> {
    fn new(
        layout: &'a Layout<Mapped>,
        marks: &'a WindowMarks,
        container_marks: &'a ContainerMarks,
    ) -> Self {
        let mut scratchpad = HashMap::new();
        for (position, window) in layout.scratchpad_order().iter().enumerate() {
            scratchpad.entry(window).or_insert(position);
        }
        Self {
            marks,
            container_marks,
            scratchpad,
        }
    }
}

pub fn describe_tree(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
    marks: &WindowMarks,
    container_marks: &ContainerMarks,
) -> Node {
    describe_tree_with_state(
        layout,
        global_space,
        marks,
        container_marks,
        OutputState::default(),
    )
}

/// [`describe_tree`] with runtime output state, which only the GET_TREE reply
/// observes. Event payloads never carry output nodes.
pub fn describe_tree_with_state(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
    marks: &WindowMarks,
    container_marks: &ContainerMarks,
    output_state: OutputState<'_>,
) -> Node {
    #[cfg(test)]
    DESCRIBE_TREE_CALLS.with(|calls| calls.set(calls.get() + 1));
    let outputs: Vec<_> = layout.monitors().collect();
    let root_rect = outputs
        .iter()
        .filter_map(|monitor| output_rectangle(global_space, monitor.output()))
        .reduce(|a, b| a.merge(b))
        .map(rect_from_rectangle)
        .unwrap_or_default();
    let metadata = TreeMetadata::new(layout, marks, container_marks);
    let mut nodes = vec![scratch_output(layout, root_rect, &metadata)];
    nodes.extend(outputs.iter().map(|monitor| {
        describe_output_node(
            layout,
            global_space,
            monitor,
            output_state,
            root_rect,
            &metadata,
        )
    }));
    let active_output = layout.active_monitor_ref().map(|monitor| monitor.output());
    let mut focused_outputs = outputs.clone();
    focused_outputs.sort_by_key(|monitor| {
        (
            monitor.output() != active_output.unwrap_or(monitor.output()),
            Reverse(output_focus_rank(monitor)),
        )
    });
    let focus = focused_outputs
        .into_iter()
        .map(|monitor| output_id(monitor.output_name()))
        .collect();
    let mut root = common_node(CommonNodeContext {
        id: ROOT_ID,
        node_type: NodeType::Root,
        layout: NodeLayout::SplitH,
        orientation: "horizontal",
        name: Some("root"),
        rect: root_rect,
        nodes,
        floating_nodes: vec![],
        focus,
        focused: false,
        properties: NodeProperties::None {},
    });
    refresh_inhibit_idle(&mut root, false);
    root
}

/// Describe just the workspace that can hold seat focus, if that is enough
/// to match GET_TREE's focus walk.
pub(crate) fn describe_active_workspace_for_focus(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
) -> Option<Node> {
    // The scratch output comes first in GET_TREE. A hidden singleton can
    // still have its stored focus flag set, so keep the full walk in that case.
    if layout.scratchpad_windows().next().is_some() {
        return None;
    }
    let monitor = layout.active_monitor_ref()?;
    let workspace = monitor.active_workspace_ref();
    let output = monitor.output();
    Some(describe_workspace_node(WorkspaceNodeContext {
        compositor_layout: layout,
        workspace,
        output: monitor.output_name(),
        index: monitor.active_workspace_idx(),
        rect: workspace_rect(global_space, output, workspace),
        output_origin: output_rect(global_space, output),
        // Marks do not influence which node is focused.
        metadata: &TreeMetadata::new(layout, &WindowMarks::default(), &ContainerMarks::default()),
    }))
}

fn scratch_output(layout: &Layout<Mapped>, rect: Rect, metadata: &TreeMetadata<'_>) -> Node {
    // The windows of hidden groups are included in the hidden window iterator.
    let windows = layout
        .scratchpad_windows()
        .map(|mapped| (&mapped.window, mapped))
        .collect::<HashMap<_, _>>();
    let mut floating_nodes = layout
        .scratchpad_trees()
        .filter_map(|(tree, sticky)| {
            let mut node = describe_tiling(
                tree,
                &|window| windows.get(window).copied(),
                Rect::default(),
                metadata.marks,
                // A hidden group keeps its marks, as sway's GET_TREE and
                // GET_MARKS walk hidden scratchpad containers
                // (`sway/sway/tree/root.c:250-257`).
                metadata.container_marks,
            )?;
            node.node_type = NodeType::FloatingCon;
            node.floating = Some("user_on".into());
            node.scratchpad_state = Some("fresh".into());
            node.sticky = sticky;
            set_windows_visible(&mut node, false);
            drop_hidden_titlebars(&mut node);
            // The tree keeps its internal focus for when it is shown again,
            // but a hidden container never holds the seat focus: hiding it
            // refocuses the parent's focus-inactive node
            // (root_scratchpad_add_container, sway/tree/root.c:91-104).
            clear_focused(&mut node);
            Some(node)
        })
        .collect::<Vec<_>>();
    fn collect_ids(node: &Node, ids: &mut HashSet<i64>) {
        ids.insert(node.id);
        for child in node.nodes.iter().chain(&node.floating_nodes) {
            collect_ids(child, ids);
        }
    }
    let mut tree_ids = HashSet::new();
    for node in &floating_nodes {
        collect_ids(node, &mut tree_ids);
    }
    let tile_metadata = layout
        .scratchpad_tiles_with_borders()
        .map(|(mapped, sticky, border)| (mapped.id(), (sticky, border)))
        .collect::<HashMap<_, _>>();
    floating_nodes.extend(
        layout
            .scratchpad_windows()
            .filter(|mapped| !tree_ids.contains(&window_id(mapped.id())))
            .map(|mapped| {
                let (sticky, border, border_width) = tile_metadata.get(&mapped.id()).map_or(
                    (false, NodeBorder::Normal, 2),
                    |&(sticky, (style, width))| (sticky, ipc_border(style), i32::from(width)),
                );
                let mut node = describe_window(WindowNodeContext {
                    mapped,
                    rect: Rect::default(),
                    border,
                    border_width,
                    // A hidden window has no content box: zero-sized, inset
                    // by the default 2px side border.
                    window_rect: Rect {
                        x: 2,
                        ..Rect::default()
                    },
                    node_type: NodeType::FloatingCon,
                    floating: "user_on",
                    parent: None,
                    marks: metadata.marks,
                    in_scratchpad: true,
                    visible: false,
                });
                node.sticky = sticky;
                node
            }),
    );
    // Sway lists hidden containers in `root->scratchpad` order, where a
    // container hidden last comes last (sway/ipc-json.c:476-482).
    let order = windows
        .values()
        .filter_map(|mapped| {
            Some((
                window_id(mapped.id()),
                *metadata.scratchpad.get(&mapped.window)?,
            ))
        })
        .collect::<HashMap<_, _>>();
    // A group's key is the earliest scratchpad entry below it. Unlisted
    // roots still sort first, as with the previous Option position key.
    fn first_position(node: &Node, order: &HashMap<i64, usize>) -> Option<usize> {
        node.nodes
            .iter()
            .chain(&node.floating_nodes)
            .filter_map(|child| first_position(child, order))
            .chain(order.get(&node.id).copied())
            .min()
    }
    floating_nodes.sort_by_cached_key(|node| first_position(node, &order));
    let focus = floating_nodes.iter().rev().map(|node| node.id).collect();
    let mut workspace = common_node(CommonNodeContext {
        id: SCRATCH_WORKSPACE_ID,
        node_type: NodeType::Workspace,
        layout: NodeLayout::SplitH,
        orientation: "horizontal",
        name: Some("__i3_scratch"),
        rect,
        nodes: vec![],
        floating_nodes,
        focus,
        focused: false,
        properties: NodeProperties::None {},
    });
    // Sway reports 1 on the scratch workspace (`sway/sway/ipc-json.c:473`).
    workspace.fullscreen_mode = 1;
    common_node(CommonNodeContext {
        id: SCRATCH_OUTPUT_ID,
        node_type: NodeType::Output,
        layout: NodeLayout::Output,
        orientation: "horizontal",
        name: Some("__i3"),
        rect,
        nodes: vec![workspace],
        floating_nodes: vec![],
        focus: vec![SCRATCH_WORKSPACE_ID],
        focused: false,
        properties: NodeProperties::None {},
    })
}

/// A hidden container has no titlebar in GET_TREE: get_deco_rect returns an
/// empty box once the container has no workspace, so the reported box is not
/// shortened by one either (sway/ipc-json.c:543-553,816-824). Give each
/// descendant its full slot and an empty `deco_rect`.
fn drop_hidden_titlebars(node: &mut Node) {
    for child in &mut node.nodes {
        let deco = child.deco_rect.height;
        if deco > 0 {
            child.rect.y = child.rect.y.saturating_sub(deco);
            child.rect.height = child.rect.height.saturating_add(deco);
        }
        child.deco_rect = Rect::default();
        drop_hidden_titlebars(child);
    }
}

#[cfg(test)]
mod tests;
