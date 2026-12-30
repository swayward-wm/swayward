use super::*;
use crate::ipc::tree::describe_active_workspace_for_focus;

#[derive(Default)]
pub(super) struct QueryState {
    pub(super) loaded_config_file_name: String,
    /// The tree the event diff last ran against, as it was described.
    pub(super) event_baseline_tree: Option<swayward_ipc::Node>,
}

pub(crate) fn ipc_outputs_snapshot(state: &State) -> crate::backend::IpcOutputMap {
    state
        .backend
        .ipc_outputs()
        .lock()
        .unwrap_or_else(|poisoned| {
            warn!("backend IPC output state mutex was poisoned; using its last state");
            poisoned.into_inner()
        })
        .clone()
}

const SERIALIZATION_FAILED: &str = r#"{"success":false,"error":"serialization failed"}"#;

fn to_reply(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|_| SERIALIZATION_FAILED.as_bytes().to_vec())
}

fn describe_live_tree(state: &State) -> swayward_ipc::Node {
    let connectors = ipc_outputs_snapshot(state);
    describe_tree_with_state(
        &state.swayward.layout,
        &state.swayward.global_space,
        &state.swayward.marks_by_window,
        &state.swayward.marks_by_container,
        OutputState {
            power: Some(&state.swayward.output_power),
            connectors: Some(&connectors),
        },
    )
}

/// Serialise the reply to one query from live compositor state.
///
/// Sway builds each query reply when the request arrives
/// (`sway/sway/ipc-server.c:815-823`), so a long-lived connection never
/// answers from a connect-time snapshot.
pub(super) fn query_reply(state: &State, msg_type: MessageType) -> Option<Vec<u8>> {
    let swayward = &state.swayward;
    Some(match msg_type {
        MessageType::GetTree => to_reply(&describe_live_tree(state)),
        MessageType::GetWorkspaces => to_reply(&describe_workspaces_with_marks(
            &swayward.layout,
            &swayward.global_space,
            &swayward.marks_by_window,
            &swayward.marks_by_container,
        )),
        MessageType::GetOutputs => to_reply(&describe_all_outputs(state)),
        MessageType::GetMarks => {
            if swayward.marks_by_window.is_empty() && swayward.marks_by_container.is_empty() {
                return Some(b"[]".to_vec());
            }
            // Sway walks the container tree and appends each container's
            // marks in the order it meets them (`sway/sway/tree/root.c:243-262`,
            // `sway/sway/ipc-server.c:604-610,825-834`). Collecting from the tree
            // gives that order, and reaches marks on split containers as well
            // as on views.
            let mut all_marks = Vec::new();
            collect_marks(&describe_live_tree(state), &mut all_marks);
            to_reply(&all_marks)
        }
        MessageType::GetBindingModes => binding_modes(&swayward.config.borrow()).into_bytes(),
        MessageType::GetBindingState => binding_state(&swayward.binding_mode).into_bytes(),
        MessageType::GetInputs => {
            serde_json::to_vec(&describe_inputs(swayward)).unwrap_or_else(|_| b"[]".to_vec())
        }
        MessageType::GetSeats => {
            let devices = describe_inputs(swayward);
            let workspace =
                describe_active_workspace_for_focus(&swayward.layout, &swayward.global_space);
            let focus = match workspace {
                Some(workspace) => tree_focus(&workspace),
                None => tree_focus(&describe_live_tree(state)),
            };
            serde_json::to_vec(&[IpcSeat {
                name: "seat0",
                capabilities: seat_capabilities(&devices),
                focus: focus.unwrap_or(0),
                devices: &devices,
            }])
            .unwrap_or_else(|_| b"[]".to_vec())
        }
        _ => return None,
    })
}

pub(super) fn binding_modes(config: &swayward_config::Config) -> String {
    let modes = std::iter::once("default")
        .chain(config.binding_modes.iter().map(|mode| mode.name.as_str()))
        .collect::<Vec<_>>();
    serde_json::to_string(&modes).unwrap_or_else(|_| "[]".into())
}

pub(super) fn binding_state(mode: &str) -> String {
    serde_json::json!({"name": mode}).to_string()
}

pub(crate) fn keyboard_layouts(state: &mut State) -> Option<KeyboardLayouts> {
    let keyboard = state.swayward.seat.get_keyboard()?;
    keyboard.with_xkb_state(state, |context| {
        let Ok(xkb) = context.xkb().lock() else {
            error!("cannot refresh IPC keyboard layouts: XKB state lock is poisoned");
            return None;
        };
        Some(KeyboardLayouts {
            names: xkb
                .layouts()
                .map(|layout| xkb.layout_name(layout).to_owned())
                .collect(),
            current_idx: xkb.active_layout().0,
        })
    })
}

pub(super) fn serialize_outcomes(outcomes: &[CommandOutcome]) -> String {
    serde_json::to_string(outcomes)
        .unwrap_or_else(|_| r#"[{"success":false,"error":"serialization failed"}]"#.into())
}

#[derive(serde::Serialize)]
pub(super) struct IpcSeat<'a> {
    name: &'a str,
    capabilities: u32,
    focus: i64,
    devices: &'a [serde_json::Value],
}

pub(super) fn describe_input(
    swayward: &crate::swayward::Swayward,
    device: &crate::input::IpcInputDevice,
) -> serde_json::Value {
    let mut value = serde_json::to_value(device).unwrap_or_default();
    if matches!(device.device_type, "pointer" | "touchpad") {
        if let Some(object) = value.as_object_mut() {
            let config = swayward.config.borrow();
            // Each device reports its own config's factor
            // (`sway/sway/ipc-json.c:1189-1197`); swayward keeps one for
            // touchpads and one for other pointers.
            let factor = if device.device_type == "touchpad" {
                config.input.touchpad.scroll_factor
            } else {
                config.input.mouse.scroll_factor
            };
            let factor = factor
                .and_then(|factor| {
                    let (horizontal, vertical) = factor.h_v_factors();
                    (horizontal == vertical).then_some(horizontal)
                })
                .unwrap_or(1.);
            object.insert("scroll_factor".into(), factor.into());
        }
    } else if device.device_type == "keyboard" {
        if let Some(object) = value.as_object_mut() {
            let config = swayward.config.borrow();
            object.insert(
                "repeat_delay".into(),
                serde_json::json!(config.input.keyboard.repeat_delay),
            );
            object.insert(
                "repeat_rate".into(),
                serde_json::json!(config.input.keyboard.repeat_rate),
            );
        }
        let layouts = swayward.ipc_server.as_ref().and_then(|server| {
            server
                .event_stream_state
                .borrow()
                .keyboard_layouts
                .keyboard_layouts
                .clone()
        });
        if let (Some(layouts), Some(object)) = (layouts, value.as_object_mut()) {
            object.insert("xkb_layout_names".into(), serde_json::json!(layouts.names));
            object.insert(
                "xkb_active_layout_index".into(),
                serde_json::json!(layouts.current_idx),
            );
            object.insert(
                "xkb_active_layout_name".into(),
                layouts
                    .names
                    .get(layouts.current_idx as usize)
                    .map_or(serde_json::Value::Null, |name| serde_json::json!(name)),
            );
        }
    }
    value
}

pub(super) fn describe_inputs(swayward: &crate::swayward::Swayward) -> Vec<serde_json::Value> {
    let mut input_devices = swayward.ipc_input_devices.values().collect::<Vec<_>>();
    input_devices.sort_by(|left, right| left.identifier.cmp(&right.identifier));
    input_devices
        .into_iter()
        .map(|device| describe_input(swayward, device))
        .collect()
}

/// The seat's `wl_seat` capability bits, folded from its input devices.
///
/// Sway gives a tablet tool the pointer capability, while switches and tablet
/// pads add none (`sway/sway/input/seat.c:604-625`).
fn seat_capabilities(devices: &[serde_json::Value]) -> u32 {
    devices.iter().fold(0, |capabilities, device| {
        capabilities
            | match device["type"].as_str() {
                Some("pointer" | "touchpad" | "tablet_tool") => 1,
                Some("keyboard") => 2,
                Some("touch") => 4,
                _ => 0,
            }
    })
}

/// The id of the single node GET_TREE marks focused.
///
/// Sway reports `seat_get_focus(seat)` for the seat, which is any node: a
/// view, a split container after `focus parent`, or the workspace when it is
/// empty (`sway/sway/ipc-json.c:1238`). GET_TREE marks the same node
/// `focused`, so the two replies cannot disagree.
fn tree_focus(node: &swayward_ipc::Node) -> Option<i64> {
    if node.focused {
        return Some(node.id);
    }
    node.nodes
        .iter()
        .chain(&node.floating_nodes)
        .find_map(tree_focus)
}

/// The node with `id` in a serialised tree, for tests that read a `GET_TREE`
/// reply off the wire. The event bridge indexes the typed tree instead.
#[cfg(test)]
pub(crate) fn find_node_by_id(value: &serde_json::Value, id: i64) -> Option<&serde_json::Value> {
    if value.get("id").and_then(serde_json::Value::as_i64) == Some(id) {
        return Some(value);
    }
    ["nodes", "floating_nodes"].into_iter().find_map(|key| {
        value
            .get(key)?
            .as_array()?
            .iter()
            .find_map(|child| find_node_by_id(child, id))
    })
}

pub(super) fn find_focused_node(node: &swayward_ipc::Node) -> Option<&swayward_ipc::Node> {
    if node.focused && node.node_type != swayward_ipc::NodeType::Workspace {
        return Some(node);
    }
    node.nodes
        .iter()
        .chain(&node.floating_nodes)
        .find_map(find_focused_node)
}

pub(super) fn clear_workspace_focus(node: &mut swayward_ipc::Node, hide: bool) {
    node.focused = false;
    if hide {
        if let swayward_ipc::NodeProperties::View(properties) = &mut node.properties {
            if !node.sticky {
                properties.visible = false;
            }
        }
    }
    for child in node.nodes.iter_mut().chain(&mut node.floating_nodes) {
        clear_workspace_focus(child, hide);
    }
}

/// Append every mark in the tree, parent before child, matching sway's
/// `root_for_each_container` walk.
pub(super) fn collect_marks(node: &swayward_ipc::Node, out: &mut Vec<String>) {
    out.extend(node.marks.iter().cloned());
    for child in node.nodes.iter().chain(&node.floating_nodes) {
        collect_marks(child, out);
    }
}

/// GET_OUTPUTS: every logical output, then each disabled connector.
fn describe_all_outputs(state: &State) -> serde_json::Value {
    let ipc_outputs = ipc_outputs_snapshot(state);
    let mut outputs = serde_json::to_value(crate::ipc::tree::describe_outputs_with_state(
        &state.swayward.layout,
        &state.swayward.global_space,
        OutputState {
            power: Some(&state.swayward.output_power),
            connectors: Some(&ipc_outputs),
        },
    ))
    .unwrap_or_default();
    if let Some(outputs) = outputs.as_array_mut() {
        outputs.extend(
            ipc_outputs
                .values()
                .filter(|output| output.logical.is_none())
                .map(|output| {
                    serde_json::json!({
                        "active": false,
                        "current_workspace": null,
                        "dpms": false,
                        "features": { "adaptive_sync": false, "hdr": false },
                        "make": output.make,
                        "model": output.model,
                        "modes": output.modes.iter().map(|mode| serde_json::json!({
                            "width": mode.width,
                            "height": mode.height,
                            "refresh": mode.refresh_rate,
                        })).collect::<Vec<_>>(),
                        "name": output.name,
                        "non_desktop": false,
                        "percent": null,
                        "power": false,
                        "primary": false,
                        "rect": swayward_ipc::Rect::default(),
                        "serial": output.serial,
                        "type": "output",
                    })
                }),
        );
    }
    outputs
}

#[cfg(test)]
mod tests {
    use swayward_ipc::{Node, NodeProperties, NodeType};

    use super::*;
    use crate::ipc::tree::{describe_tree_calls, window_id, workspace_id};
    use crate::tests::fixture::Fixture;

    fn map_view(f: &mut Fixture) -> i64 {
        let client = f.state.clients[0].id;
        let window = f.client(client).create_window();
        let surface = window.surface.clone();
        window.commit();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
        window_id(f.swayward().layout.focus().unwrap().id())
    }

    fn run(f: &mut Fixture, commands: &str) {
        let outcomes = crate::command::execute(f.niri_state(), commands);
        assert!(
            !outcomes.is_empty() && outcomes.iter().all(|outcome| outcome.success),
            "{commands}: {outcomes:?}"
        );
    }

    #[test]
    fn get_marks_skips_the_tree_only_without_window_or_container_marks() {
        let mut f = Fixture::new();
        f.add_output(1, (1280, 720));
        f.add_client();
        let view = map_view(&mut f);
        let check = |f: &mut Fixture, expected: &[&str], tree_builds| {
            let before = describe_tree_calls();
            let reply = query_reply(f.niri_state(), MessageType::GetMarks).unwrap();
            assert_eq!(
                serde_json::from_slice::<Vec<String>>(&reply).unwrap(),
                expected
            );
            assert_eq!(describe_tree_calls() - before, tree_builds, "{expected:?}");
        };

        check(&mut f, &[], 0);
        run(&mut f, "mark view");
        assert!(f.swayward().marks_by_container.is_empty());
        check(&mut f, &["view"], 1);

        map_view(&mut f);
        run(&mut f, "focus parent; splitv; mark split");
        check(&mut f, &["split", "view"], 1);

        run(&mut f, &format!("[con_id={view}] unmark"));
        assert!(f.swayward().marks_by_window.is_empty());
        check(&mut f, &["split"], 1);
    }

    fn check_seat_focus(f: &mut Fixture, case: &str, tree_builds: usize) -> (Node, i64) {
        let state = f.niri_state();
        let full_tree = describe_live_tree(state);
        let expected = tree_focus(&full_tree).unwrap_or(0);
        let before = describe_tree_calls();
        let reply = query_reply(state, MessageType::GetSeats).unwrap();
        let seats: serde_json::Value = serde_json::from_slice(&reply).unwrap();
        assert_eq!(seats[0]["focus"], expected, "{case}");
        assert_eq!(describe_tree_calls() - before, tree_builds, "{case}");
        (full_tree, expected)
    }

    #[test]
    fn get_seats_matches_the_full_tree_for_each_active_workspace_focus_kind() {
        let mut f = Fixture::new();
        f.add_output(1, (1280, 720));
        f.add_client();
        let workspace = workspace_id(f.swayward().layout.active_workspace().unwrap().id().get());
        assert_eq!(check_seat_focus(&mut f, "empty workspace", 0).1, workspace);

        let singleton = map_view(&mut f);
        assert_eq!(check_seat_focus(&mut f, "tiled view", 0).1, singleton);

        run(&mut f, "floating enable");
        let (tree, focus) = check_seat_focus(&mut f, "floating singleton", 0);
        assert_eq!(focus, singleton);
        let node = find_node(&tree, focus).unwrap();
        assert_eq!(node.node_type, NodeType::FloatingCon);
        assert!(matches!(node.properties, NodeProperties::View(_)));

        run(&mut f, "floating disable");
        map_view(&mut f);
        // Split the workspace to wrap both views, then focus their parent.
        run(&mut f, "focus parent; splitv; focus child; focus parent");
        let (tree, split) = check_seat_focus(&mut f, "parent split", 0);
        let node = find_node(&tree, split).unwrap();
        assert_eq!(node.node_type, NodeType::Con);
        assert_eq!(node.nodes.len(), 2);

        run(&mut f, "floating enable");
        let (tree, focus) = check_seat_focus(&mut f, "floating group", 0);
        let node = find_node(&tree, focus).unwrap();
        assert_eq!(node.node_type, NodeType::FloatingCon);
        assert_eq!(node.nodes.len(), 2);
    }

    #[test]
    fn get_seats_uses_the_active_output_not_the_first_output() {
        let mut f = Fixture::new();
        f.add_output(1, (1280, 720));
        f.add_output(2, (1280, 720));
        f.add_client();
        run(&mut f, "focus output headless-1");
        map_view(&mut f);
        run(&mut f, "focus output headless-2");
        map_view(&mut f);
        run(&mut f, "workspace number 3");
        let second = map_view(&mut f);
        assert_eq!(
            f.swayward()
                .layout
                .active_monitor_ref()
                .unwrap()
                .output_name(),
            "headless-2"
        );
        assert_eq!(check_seat_focus(&mut f, "second output", 0).1, second);
    }

    #[test]
    fn get_seats_preserves_hidden_scratchpad_focus_precedence() {
        let mut f = Fixture::new();
        f.add_output(1, (1280, 720));
        f.add_client();
        let visible = map_view(&mut f);
        let hidden = map_view(&mut f);
        run(&mut f, "move scratchpad");
        assert_eq!(f.swayward().layout.scratchpad_windows().count(), 1);

        // The scratch output precedes the active workspace in the full tree.
        // Model a hidden singleton whose stored focus flag was not cleared.
        f.swayward().layout.with_windows_mut(|window, output| {
            if window_id(window.id()) == hidden {
                assert!(output.is_none());
                window.set_is_focused(true);
            }
        });
        let (tree, focus) = check_seat_focus(&mut f, "hidden scratchpad", 1);
        assert_eq!(focus, hidden);
        assert_eq!(tree_focus(&tree.nodes[1]), Some(visible));
    }

    #[test]
    fn get_seats_without_outputs_uses_the_full_tree() {
        let mut f = Fixture::new();
        assert_eq!(check_seat_focus(&mut f, "no outputs", 1).1, 0);
    }

    #[test]
    fn tablet_tools_give_the_seat_pointer_capability_like_sway() {
        let devices = |types: &[&str]| {
            types
                .iter()
                .map(|kind| serde_json::json!({ "type": kind }))
                .collect::<Vec<_>>()
        };
        assert_eq!(seat_capabilities(&devices(&["tablet_tool"])), 1);
        assert_eq!(seat_capabilities(&devices(&["tablet_pad", "switch"])), 0);
        assert_eq!(
            seat_capabilities(&devices(&["keyboard", "pointer", "touch", "tablet_tool"])),
            7
        );
    }
}
