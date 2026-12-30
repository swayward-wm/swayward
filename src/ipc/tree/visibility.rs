use super::*;

pub(super) fn newest_focus_timestamp(
    node: &Node,
    focus_timestamps: &std::collections::HashMap<i64, std::time::Duration>,
) -> Option<std::time::Duration> {
    node.nodes
        .iter()
        .chain(&node.floating_nodes)
        .filter_map(|child| newest_focus_timestamp(child, focus_timestamps))
        .chain(focus_timestamps.get(&node.id).copied())
        .max()
}

pub(super) fn set_tabbed_percentages(
    layout: NodeLayout,
    children: &mut [Node],
    parent_rect: Rect,
    titlebar_height: i32,
) {
    // Percent is computed from sway's pending container boxes, before the
    // serializer exposes the content rectangles below nested titlebars. A
    // tabbed or stacked parent takes `container_titlebar_height()` rows from
    // every non-view child whatever the borders below it
    // (`apply_tabbed_layout`, sway/tree/arrange.c:185-212), so the height is
    // the configured one, not one read back from a child's `deco_rect`.
    let offset = match layout {
        NodeLayout::Tabbed => titlebar_height,
        NodeLayout::Stacked => i32::try_from(children.len())
            .map_or(i32::MAX, |count| titlebar_height.saturating_mul(count)),
        _ => 0,
    };
    // A tiny output scale makes logical rectangles large enough that an i32
    // area overflows, so compute areas in f64.
    let area = |rect: Rect| f64::from(rect.width) * f64::from(rect.height);
    let parent_area = area(parent_rect);
    for child in children {
        // A wrapper sway never arranged keeps calloc's empty box, which the
        // tree already reports, with no titlebar to subtract
        // (sway/ipc-json.c:744-755).
        if !child.nodes.is_empty() && child.rect.width == 0 && child.rect.height <= 0 {
            continue;
        }
        // A fullscreen container has no titlebar row (`get_deco_rect`,
        // sway/ipc-json.c:543-553): its box is the output's, and the layout
        // already reported its percent.
        if child.fullscreen_mode != 0 {
            set_tabbed_percentages(child.layout, &mut child.nodes, child.rect, titlebar_height);
            continue;
        }
        // Under a split each child has its own box, so its children measure
        // against that box, not the split's.
        let mut pending_rect = if offset == 0 && !child.nodes.is_empty() {
            child.rect
        } else {
            parent_rect
        };
        if offset > 0 && !child.nodes.is_empty() {
            pending_rect.y = pending_rect.y.saturating_add(offset);
            pending_rect.height = pending_rect.height.saturating_sub(offset).max(0);
            child.percent = Some(if parent_area == 0. {
                1.
            } else {
                area(pending_rect) / parent_area
            });
        }
        set_tabbed_percentages(
            child.layout,
            &mut child.nodes,
            pending_rect,
            titlebar_height,
        );
    }
}

pub(super) fn clear_focused(node: &mut Node) {
    node.focused = false;
    for child in node.nodes.iter_mut().chain(&mut node.floating_nodes) {
        clear_focused(child);
    }
}

/// Marks every window in a workspace subtree as shown or hidden.
///
/// Sway reports `visible` per window: a window on a workspace that is not its
/// output's active one is not visible (`view_is_visible`,
/// `sway/sway/tree/view.c:1157-1203`, and the
/// captured `sway-ipc/fixtures/two_workspaces.tree.json` in the pinned oracle shows
/// `visible: false` for the window on the background workspace). Waybar's
/// `hasFlag` recurses into child nodes, so a window wrongly claiming to be
/// visible marks its whole workspace button visible.
///
/// A window on an inactive tab is not visible either: sway walks up from the
/// view and, at every tabbed or stacked ancestor, requires the seat's active
/// tiling child to be on its path (`view_is_visible`, `sway/sway/tree/view.c:1180-1193`).
/// The active tiling child is the first tiling entry of that container's
/// `focus` list, which the reply already carries.
pub(super) fn set_windows_visible(node: &mut Node, visible: bool) {
    if let swayward_ipc::NodeProperties::View(properties) = &mut node.properties {
        properties.visible = visible;
    }
    set_child_windows_visible(node.layout, &node.focus, &mut node.nodes, visible);
    for child in &mut node.floating_nodes {
        set_windows_visible(child, visible);
    }
}

pub(super) fn apply_fullscreen_state(nodes: &mut [Node], workspace_visible: bool) -> bool {
    fn apply(nodes: &mut [Node], workspace_visible: bool) -> bool {
        let Some(fullscreen) = nodes.iter().position(contains_fullscreen) else {
            return false;
        };
        for (index, node) in nodes.iter_mut().enumerate() {
            if index == fullscreen {
                let pending_tab_wrapper = node.fullscreen_mode == 0
                    && node.percent == Some(0.)
                    && matches!(node.layout, NodeLayout::Tabbed | NodeLayout::Stacked);
                if node.fullscreen_mode == 0 {
                    if pending_tab_wrapper {
                        for child in &mut node.nodes {
                            child.percent = None;
                        }
                    }
                    apply(&mut node.nodes, workspace_visible);
                } else {
                    set_windows_visible(node, workspace_visible);
                }
            } else {
                set_windows_visible(node, false);
            }
        }
        true
    }

    apply(nodes, workspace_visible)
}

/// Recomputes each view's `inhibit_idle` from the finished tree.
///
/// Sway serializes `view_inhibit_idle`, which evaluates the user inhibitor
/// against the view's current state (`sway_idle_inhibit_v1_is_active`,
/// `sway/sway/desktop/idle_inhibit_v1.c:114-163`): `focus` needs the seat's
/// focused container to be the view, `fullscreen` needs the view fullscreen
/// or inside a fullscreen container and visible, and `visible` follows
/// `view_is_visible`. The per-window `focused` and `visible` flags are only
/// final once the workspace, tab and fullscreen passes have run, so this runs
/// last over the whole tree.
pub(super) fn refresh_inhibit_idle(node: &mut Node, in_fullscreen: bool) {
    // Sway serializes workspaces with `fullscreen_mode: 1`, so only
    // containers count (`container_is_fullscreen_or_child`).
    let in_fullscreen = in_fullscreen
        || (matches!(node.node_type, NodeType::Con | NodeType::FloatingCon)
            && node.fullscreen_mode != 0);
    if let swayward_ipc::NodeProperties::View(properties) = &mut node.properties {
        properties.inhibit_idle = match properties.idle_inhibitors.user.as_str() {
            "open" => true,
            "focus" => node.focused,
            "fullscreen" => in_fullscreen && properties.visible,
            "visible" => properties.visible,
            _ => false,
        };
    }
    for child in node.nodes.iter_mut().chain(&mut node.floating_nodes) {
        refresh_inhibit_idle(child, in_fullscreen);
    }
}

pub(super) fn contains_fullscreen(node: &Node) -> bool {
    node.fullscreen_mode != 0 || node.nodes.iter().any(contains_fullscreen)
}

pub(super) fn set_child_windows_visible(
    layout: NodeLayout,
    focus: &[i64],
    children: &mut [Node],
    visible: bool,
) {
    let active_tab = if matches!(layout, NodeLayout::Tabbed | NodeLayout::Stacked) {
        let child_ids = children
            .iter()
            .map(|child| child.id)
            .collect::<HashSet<_>>();
        focus
            .iter()
            .copied()
            .find(|id| child_ids.contains(id))
            .or_else(|| children.first().map(|child| child.id))
    } else {
        None
    };
    for child in children {
        let shown = active_tab.is_none_or(|active| active == child.id);
        set_windows_visible(child, visible && shown);
    }
}
