use super::workspaces::WorkspaceNodeContext;
use super::*;

pub(crate) fn sway_transform(transform: smithay::utils::Transform) -> &'static str {
    match transform {
        // Sway reports clockwise rotations; Smithay's transform is
        // counter-clockwise, so 90 and 270 are inverted.
        smithay::utils::Transform::Normal => "normal",
        smithay::utils::Transform::_90 => "270",
        smithay::utils::Transform::_180 => "180",
        smithay::utils::Transform::_270 => "90",
        smithay::utils::Transform::Flipped => "flipped",
        smithay::utils::Transform::Flipped90 => "flipped-270",
        smithay::utils::Transform::Flipped180 => "flipped-180",
        smithay::utils::Transform::Flipped270 => "flipped-90",
    }
}

pub(crate) fn sway_subpixel_hinting(subpixel: smithay::output::Subpixel) -> &'static str {
    match subpixel {
        smithay::output::Subpixel::Unknown => "unknown",
        smithay::output::Subpixel::None => "none",
        smithay::output::Subpixel::HorizontalRgb => "rgb",
        smithay::output::Subpixel::HorizontalBgr => "bgr",
        smithay::output::Subpixel::VerticalRgb => "vrgb",
        smithay::output::Subpixel::VerticalBgr => "vbgr",
    }
}

/// Output state the layout does not hold. [`Default`] describes every output
/// as powered on and offering only its current mode.
#[derive(Clone, Copy, Default)]
pub struct OutputState<'a> {
    /// Runtime power by output name; a missing output is on.
    pub power: Option<&'a std::collections::HashMap<String, bool>>,
    /// The backend's connectors, which know every mode an output offers.
    pub connectors: Option<&'a crate::backend::IpcOutputMap>,
}

impl OutputState<'_> {
    fn is_powered(&self, name: &str) -> bool {
        self.power
            .and_then(|power| power.get(name).copied())
            .unwrap_or(true)
    }

    /// Every mode the output offers, as sway lists `wlr_output->modes`
    /// (`sway/sway/ipc-json.c:308-320`), or `None` if the backend does not
    /// know the output.
    fn modes(&self, name: &str) -> Option<Vec<OutputMode>> {
        let connector = self
            .connectors?
            .values()
            .find(|connector| connector.name == name)?;
        Some(
            connector
                .modes
                .iter()
                .map(|mode| OutputMode {
                    width: mode.width.into(),
                    height: mode.height.into(),
                    refresh: i32::try_from(mode.refresh_rate).unwrap_or(i32::MAX),
                })
                .collect(),
        )
    }
}

pub fn describe_outputs(layout: &Layout<Mapped>, global_space: &Space<Window>) -> Vec<Output> {
    describe_outputs_with_state(layout, global_space, OutputState::default())
}

pub fn describe_outputs_with_state(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
    output_state: OutputState<'_>,
) -> Vec<Output> {
    let root_rect = layout
        .monitors()
        .filter_map(|monitor| output_rectangle(global_space, monitor.output()))
        .reduce(|a, b| a.merge(b));
    layout
        .monitors()
        .map(|monitor| output_properties(layout, global_space, monitor, output_state, root_rect))
        .collect()
}

/// One monitor's GET_OUTPUTS entry. GET_TREE output nodes reuse it, as sway
/// serialises both from one function (`sway/sway/ipc-json.c:331-372`).
fn output_properties(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
    monitor: &crate::layout::monitor::Monitor<Mapped>,
    output_state: OutputState<'_>,
    root_rect: Option<smithay::utils::Rectangle<i32, smithay::utils::Logical>>,
) -> Output {
    let output = monitor.output();
    let mode = output.current_mode();
    let physical = output.physical_properties();
    let transform = sway_transform(output.current_transform());
    let subpixel_hinting = sway_subpixel_hinting(physical.subpixel);
    let current_mode = mode.map_or(
        OutputMode {
            width: 0,
            height: 0,
            refresh: 0,
        },
        |mode| OutputMode {
            width: mode.size.w,
            height: mode.size.h,
            refresh: mode.refresh,
        },
    );
    let powered = output_state.is_powered(monitor.output_name());
    // This serializer describes the active layout, so active is true and
    // primary is false. Runtime power state supplies sway's identical dpms and
    // power fields, and the backend's connectors supply the modes.
    // Like sway's default scale filter, integer scales use nearest and
    // fractional scales use linear (`sway/sway/config/output.c:650-665`).
    // Backend adaptive-sync, tearing, HDR, and render-time capability/state do
    // not reach this query, so those fields conservatively report their
    // disabled defaults. Keep GET_OUTPUTS documented as Partial until
    // that state is plumbed in.
    Output {
        active: true,
        adaptive_sync_status: "disabled".into(),
        allow_tearing: false,
        border: NodeBorder::None,
        current_border_width: 0,
        current_mode,
        current_workspace: Some(
            monitor
                .active_workspace_ref()
                .sway_name()
                .unwrap_or_else(|| (monitor.active_workspace_idx() + 1).to_string()),
        ),
        deco_rect: Rect::default(),
        dpms: powered,
        features: OutputFeatures {
            adaptive_sync: false,
            hdr: false,
        },
        floating: None,
        floating_nodes: vec![],
        focus: output_focus(monitor),
        focused: layout
            .active_monitor_ref()
            .is_some_and(|active| active.output() == output),
        fullscreen_mode: 0,
        geometry: Rect::default(),
        hdr: false,
        id: output_id(monitor.output_name()),
        layout: NodeLayout::Output,
        make: physical.make.clone(),
        marks: vec![],
        max_render_time: 0,
        model: physical.model.clone(),
        modes: output_state
            .modes(monitor.output_name())
            .unwrap_or_else(|| mode.map(|_| current_mode).into_iter().collect()),
        name: monitor.output_name().clone(),
        nodes: vec![],
        non_desktop: false,
        orientation: "none".into(),
        percent: root_rect.and_then(|root| {
            let root_area = i64::from(root.size.w) * i64::from(root.size.h);
            let rect = output_rect(global_space, output);
            let output_area = i64::from(rect.width) * i64::from(rect.height);
            (root_area != 0).then(|| output_area as f64 / root_area as f64)
        }),
        power: powered,
        primary: false,
        rect: output_rect(global_space, output),
        scale: output.current_scale().fractional_scale(),
        scale_filter: if output.current_scale().fractional_scale().fract() == 0. {
            "nearest"
        } else {
            "linear"
        }
        .into(),
        scratchpad_state: None,
        serial: physical.serial_number.clone(),
        sticky: false,
        subpixel_hinting: subpixel_hinting.into(),
        transform: transform.into(),
        node_type: NodeType::Output,
        urgent: false,
        window: None,
        window_rect: Rect::default(),
    }
}

/// The output's workspaces in focus order, most recent first.
///
/// Sway builds an output's `focus` from the seat's focus-inactive children
/// (ipc_json_describe_node, sway/sway/ipc-json.c:827-835), so GET_OUTPUTS and the
/// GET_TREE output node list every workspace on the output, not just the
/// active one. Only workspaces the replies describe are included: an empty,
/// non-persistent, inactive workspace is already gone in sway.
fn workspaces_by_focus(
    monitor: &crate::layout::monitor::Monitor<Mapped>,
) -> Vec<&crate::layout::workspace::Workspace<Mapped>> {
    let active = monitor.active_workspace_ref().id();
    // The seat focus stack is one list across outputs, so a workspace evacuated from a
    // disabled output keeps its rank among the survivor's (sway/sway/tree/output.c:205-253).
    let mut workspaces = monitor
        .sway_workspaces()
        .map(|(_, workspace)| workspace)
        .filter(|workspace| workspace.must_be_kept() || workspace.id() == active)
        .collect::<Vec<_>>();
    workspaces.sort_by_key(|workspace| std::cmp::Reverse(workspace.focus_seq()));
    workspaces
}

fn output_focus(monitor: &crate::layout::monitor::Monitor<Mapped>) -> Vec<i64> {
    workspaces_by_focus(monitor)
        .into_iter()
        .map(|workspace| workspace_id(workspace.id().get()))
        .collect()
}

/// The output's rank in sway's seat focus stack, higher for more recent.
///
/// Sway orders the root's `focus` by each output's topmost node of any kind
/// (`focus_inactive_children_iterator`, sway/sway/ipc-json.c:786-803). An empty workspace
/// counts, such as the replacement `workspace_move_to_output` raw-focuses
/// (sway/sway/tree/workspace.c:1148-1154), and so does a view that was focused before it
/// moved to a workspace that never was. Outputs never focused keep their workspaces'
/// creation order.
pub(super) fn output_focus_rank(
    monitor: &crate::layout::monitor::Monitor<Mapped>,
) -> (Option<std::time::Duration>, Option<i64>) {
    let workspaces = workspaces_by_focus(monitor);
    let newest = workspaces
        .iter()
        .filter_map(|workspace| workspace.focus_timestamp())
        .chain(
            monitor
                .windows()
                .filter_map(|window| window.focus_timestamp()),
        )
        .max();
    (
        newest,
        workspaces.first().map(|workspace| workspace.focus_seq()),
    )
}

pub(super) fn describe_output_node(
    layout: &Layout<Mapped>,
    global_space: &Space<Window>,
    monitor: &crate::layout::monitor::Monitor<Mapped>,
    output_state: OutputState<'_>,
    root_rect: Rect,
    marks: &WindowMarks,
    container_marks: &ContainerMarks,
) -> Node {
    let rect = output_rect(global_space, monitor.output());
    // A workspace covers the usable area, not the whole output: sway subtracts
    // every layer-shell exclusive zone, so a bar's strip belongs to the output
    // rect and not to the workspace below it. See the GET_TREE example in
    // sway/sway-ipc.7.scd, where the output is y=0 h=1080 while its workspace
    // is y=23 h=1057 under a 23px bar. Scripts size floating windows from this
    // rect, so reporting the full output puts them under the bar. Each
    // workspace carries its own gaps (`workspace_add_gaps`,
    // sway/sway/tree/workspace.c:1007-1031), so the rect is per workspace.
    let workspaces = monitor
        .sway_workspaces()
        .filter(|(_, workspace)| {
            workspace.must_be_kept() || monitor.active_workspace_ref().id() == workspace.id()
        })
        .map(|(index, workspace)| {
            describe_workspace_node(WorkspaceNodeContext {
                compositor_layout: layout,
                workspace,
                output: monitor.output_name(),
                index,
                rect: workspace_rect(global_space, monitor.output(), workspace),
                output_origin: rect,
                marks,
                container_marks,
            })
        })
        .collect::<Vec<_>>();
    let focus = output_focus(monitor);
    // The node computes its own percent below, so the GET_OUTPUTS root is unused.
    let output = output_properties(layout, global_space, monitor, output_state, None);
    let mut node = common_node(CommonNodeContext {
        id: output.id,
        node_type: NodeType::Output,
        layout: NodeLayout::Output,
        orientation: "none",
        name: Some(&output.name),
        rect,
        nodes: workspaces,
        floating_nodes: vec![],
        focus,
        focused: false,
        properties: NodeProperties::Output(OutputProperties {
            active: output.active,
            adaptive_sync_status: output.adaptive_sync_status,
            allow_tearing: output.allow_tearing,
            current_mode: output.current_mode,
            current_workspace: output.current_workspace,
            dpms: output.dpms,
            features: output.features,
            hdr: output.hdr,
            make: output.make,
            max_render_time: output.max_render_time,
            model: output.model,
            modes: output.modes,
            non_desktop: output.non_desktop,
            power: output.power,
            primary: output.primary,
            scale: output.scale,
            scale_filter: output.scale_filter,
            serial: output.serial,
            transform: output.transform,
        }),
    });
    let root_area = i64::from(root_rect.width) * i64::from(root_rect.height);
    let output_area = i64::from(rect.width) * i64::from(rect.height);
    node.percent = (root_area != 0).then(|| output_area as f64 / root_area as f64);
    node
}
