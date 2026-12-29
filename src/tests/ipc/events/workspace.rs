#[test]
fn niri_only_window_events_do_not_leak_onto_sway_subscriptions() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    let window = fixture.client(client).create_window();
    window.commit();
    let surface = window.surface.clone();
    fixture.roundtrip(client);
    let window = fixture.client(client).window(&surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    fixture.double_roundtrip(client);

    let mut subscriber = UnixStream::connect(socket).unwrap();
    subscriber
        .write_all(
            &swayward_ipc::wire::encode(MessageType::Subscribe, r#"["window","tick"]"#).unwrap(),
        )
        .unwrap();
    read_ipc_reply(&mut fixture, &mut subscriber);
    fixture
        .swayward()
        .ipc_server
        .as_ref()
        .unwrap()
        .send_event(swayward_ipc::legacy::Event::WindowLayoutsChanged { changes: vec![] });
    send_tick_barrier(&mut fixture);

    let (event_type, _) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(event_type, EVENT_TICK);
}

#[test]
fn workspace_focus_events_mark_only_the_new_workspace_focused() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    let window = fixture.client(client).create_window();
    window.commit();
    let surface = window.surface.clone();
    fixture.roundtrip(client);
    let window = fixture.client(client).window(&surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    fixture.double_roundtrip(client);

    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply, r#"{"success": true}"#);

    let mut command = UnixStream::connect(&socket).unwrap();
    let mut remainder = Vec::new();
    for name in ["2", "3", "1"] {
        let reply = query_ipc_with_payload(
            &mut fixture,
            &mut command,
            MessageType::RunCommand,
            &format!("workspace {name}"),
        );
        assert_eq!(reply[0]["success"], true);
        loop {
            let ((event_type, payload), next) =
                read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
            remainder = next;
            assert_eq!(event_type, EVENT_WORKSPACE);
            let event = serde_json::from_str::<Value>(&payload).unwrap();
            if event["change"] == "focus" {
                assert_eq!(event["current"]["name"], name);
                assert_eq!(event["current"]["focused"], true, "{event}");
                assert_eq!(event["old"]["focused"], false, "{event}");
                if name == "2" {
                    assert_eq!(
                        event["old"]["nodes"][0]["focused"], false,
                        "the old workspace snapshot must reflect the completed focus mutation: {event}"
                    );
                    assert_eq!(event["old"]["nodes"][0]["visible"], false, "{event}");
                }
                break;
            }
        }
    }
}

#[test]
fn workspace_urgency_event_matches_sway_shape() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    for app_id in ["urgent-target", "focused"] {
        map_test_window(&mut fixture, client, app_id);
    }

    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply, r#"{"success": true}"#);

    set_test_window_urgent(&mut fixture, "urgent-target");
    fixture.niri_state().ipc_refresh_layout();

    let (event_type, payload) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(event_type, EVENT_WORKSPACE);
    let actual = serde_json::from_str::<Value>(&payload).unwrap();
    let expected =
        serde_json::from_str::<Value>(&sway_fixture!("events/workspace.urgent.json")).unwrap();
    assert_event_shape(&expected, &actual, "$workspace");
    assert_eq!(actual["change"], "urgent");
    assert_eq!(actual["old"], Value::Null);
    assert_eq!(actual["current"]["urgent"], true);

    // Waybar responds to this event by querying GET_TREE. Before workspace
    // urgency was keyed by the layout id, applying the event looked up its
    // sway tree id instead and never updated the baseline. Every subsequent
    // compositor refresh emitted another urgency event.
    let mut query = UnixStream::connect(&socket).unwrap();
    for _ in 0..32 {
        let _ = query_ipc(&mut fixture, &mut query, MessageType::GetTree);
        fixture.niri_state().ipc_refresh_layout();
    }
    subscriber.set_nonblocking(true).unwrap();
    fixture.dispatch();
    let mut byte = [0];
    assert!(matches!(
        subscriber.read(&mut byte),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
    ));
}

#[test]
fn workspace_move_event_matches_sway_shape() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1280, 720));
    fixture.niri_state().ipc_refresh_layout();

    let mut subscriber = UnixStream::connect(socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply, r#"{"success": true}"#);

    let swayward = fixture.swayward();
    let tree = serde_json::to_value(describe_tree(
        &swayward.layout,
        &swayward.global_space,
        &Default::default(),
        &Default::default(),
    ))
    .unwrap();
    let current =
        serde_json::from_value(find_json_node(&tree, "workspace", false).unwrap().clone()).unwrap();
    fixture.swayward().ipc_server.as_ref().unwrap().send_event(
        swayward_ipc::legacy::Event::WorkspaceMoved {
            current: Box::new(current),
        },
    );

    let (event_type, payload) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(event_type, EVENT_WORKSPACE);
    let actual = serde_json::from_str::<Value>(&payload).unwrap();
    let expected =
        serde_json::from_str::<Value>(&sway_fixture!("events/workspace.move.json")).unwrap();
    assert_eq!(actual["change"], expected["change"]);
    assert_eq!(actual["old"], Value::Null);
    assert_eq!(actual["current"]["type"], "workspace");
}

#[test]
fn workspace_rename_event_matches_sway_shape() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    fixture.niri_state().ipc_refresh_layout();

    let mut subscriber = UnixStream::connect(socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply, r#"{"success": true}"#);

    assert!(
        crate::command::execute(fixture.niri_state(), "rename workspace to event-renamed")[0]
            .success
    );
    let (event_type, payload) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(event_type, EVENT_WORKSPACE);
    let actual = serde_json::from_str::<Value>(&payload).unwrap();
    let expected =
        serde_json::from_str::<Value>(&sway_fixture!("events/workspace.rename.json")).unwrap();
    assert_event_shape(&expected, &actual, "$workspace");
    assert_eq!(actual["change"], "rename");
    assert_eq!(actual["old"], Value::Null);
    assert_eq!(actual["current"]["name"], "event-renamed");
}

/// Run `commands`, then switch workspace with `switch` and return the
/// workspace events of that switch.
fn workspace_switch_events(
    fixture: &mut Fixture,
    socket: &std::path::Path,
    client: super::client::ClientId,
    commands: &[&str],
    switch: &str,
) -> Vec<Value> {
    for command in commands {
        if let Some(app_id) = command.strip_prefix('@') {
            map_test_window(fixture, client, app_id);
        } else {
            let outcomes = crate::command::execute(fixture.niri_state(), command);
            assert!(outcomes.iter().all(|outcome| outcome.success), "{command}");
        }
        fixture.double_roundtrip(client);
    }
    fixture.niri_state().ipc_refresh_layout();
    let mut subscriber = subscribe_for_drain(fixture, socket, r#"["workspace","tick"]"#);
    let outcomes = crate::command::execute(fixture.niri_state(), switch);
    assert!(outcomes.iter().all(|outcome| outcome.success), "{switch}");
    drain_events(fixture, &mut subscriber)
}

/// The `focus` events among `events`, as (old, current).
fn focus_changes(events: &[Value]) -> Vec<(&Value, &Value)> {
    events
        .iter()
        .filter(|event| event["change"] == "focus")
        .map(|event| (&event["old"], &event["current"]))
        .collect()
}

/// The app ids below each floating root of `workspace`, in stacking order.
/// The `focus` list must name every root and tiled child exactly once.
fn floating_root_app_ids(workspace: &Value) -> Vec<Vec<&str>> {
    fn app_ids<'a>(node: &'a Value, out: &mut Vec<&'a str>) {
        out.extend(node["app_id"].as_str());
        for child in node["nodes"].as_array().unwrap() {
            app_ids(child, out);
        }
    }
    let roots = workspace["floating_nodes"].as_array().unwrap();
    let mut children = roots
        .iter()
        .chain(workspace["nodes"].as_array().unwrap())
        .map(|node| node["id"].as_i64().unwrap())
        .collect::<Vec<_>>();
    let mut focus = workspace["focus"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_i64().unwrap())
        .collect::<Vec<_>>();
    children.sort_unstable();
    focus.sort_unstable();
    assert_eq!(focus, children, "{workspace:#}");
    roots
        .iter()
        .map(|root| {
            let mut found = Vec::new();
            app_ids(root, &mut found);
            found
        })
        .collect()
}

fn sticky_event_fixture() -> (Fixture, std::path::PathBuf, super::client::ClientId) {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_named_output_at("left".into(), (1920, 1080), Some((0, 0)));
    fixture.add_named_output_at("right".into(), (1920, 1080), Some((1920, 0)));
    let client = fixture.add_client();
    (fixture, socket, client)
}

#[test]
fn a_sticky_floater_on_another_output_stays_out_of_workspace_events() {
    let (mut fixture, socket, client) = sticky_event_fixture();
    let events = workspace_switch_events(
        &mut fixture,
        &socket,
        client,
        &[
            "focus output right",
            "@sticky",
            "floating enable",
            "sticky enable",
            "focus output left",
            "workspace 5",
            "@five-tiled",
            "@five-floating",
            "floating enable",
            "workspace 1",
            "@one-tiled",
            "@one-floating",
            "floating enable",
        ],
        "workspace 5",
    );
    let focus = focus_changes(&events);
    assert_eq!(focus.len(), 1, "{events:#?}");
    let (old, current) = focus[0];
    assert_eq!((&old["name"], &current["name"]), (&"1".into(), &"5".into()));
    assert_eq!(floating_root_app_ids(old), [["one-floating"]]);
    assert_eq!(old["nodes"][0]["app_id"], "one-tiled");
    assert_eq!(old["representation"], "H[one-tiled]");
    assert_eq!(floating_root_app_ids(current), [["five-floating"]]);
    assert_eq!(current["nodes"][0]["app_id"], "five-tiled");

    // Nor does it follow a focus that leaves its own output.
    let events = workspace_switch_events(&mut fixture, &socket, client, &[], "focus output right");
    let (old, current) = focus_changes(&events)[0];
    assert_eq!(floating_root_app_ids(old), [["five-floating"]]);
    assert_eq!(floating_root_app_ids(current), [["sticky"]]);
}

/// Sway emits the workspace focus before it carries the sticky floaters over
/// (`sway/sway/input/seat.c:1195,1209-1221`).
#[test]
fn a_sticky_floater_is_the_only_one_a_workspace_focus_event_moves() {
    let (mut fixture, socket, client) = sticky_event_fixture();
    let events = workspace_switch_events(
        &mut fixture,
        &socket,
        client,
        &[
            "workspace 5",
            "@five-floating",
            "floating enable",
            "workspace 1",
            "@tiled",
            "@below",
            "floating enable",
            "@sticky",
            "floating enable",
            "sticky enable",
            "@above",
            "floating enable",
        ],
        "workspace 5",
    );
    let (old, current) = focus_changes(&events)[0];
    assert_eq!(
        floating_root_app_ids(old),
        [["below"], ["sticky"], ["above"]]
    );
    // Most recently focused first.
    let ids = |index: usize| old["floating_nodes"][index]["id"].clone();
    assert_eq!(
        old["focus"],
        serde_json::json!([ids(2), ids(1), ids(0), old["nodes"][0]["id"]])
    );
    assert!(old["floating_nodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|node| node["focused"] == false));
    assert_eq!(floating_root_app_ids(current), [["five-floating"]]);
}

/// The views of a floating group are not in the window diff, so no `move`
/// event tells that a group followed the focus.
#[test]
fn a_sticky_floating_group_follows_the_focus_after_the_workspace_event() {
    let (mut fixture, socket, client) = sticky_event_fixture();
    // Oracle: grouped_sticky_events.
    let events = workspace_switch_events(
        &mut fixture,
        &socket,
        client,
        &[
            "splith",
            "@group-1",
            "@group-2",
            "focus parent",
            "floating enable",
            "sticky enable",
        ],
        "workspace 5",
    );
    let (old, current) = focus_changes(&events)[0];
    assert_eq!(floating_root_app_ids(old), [["group-1", "group-2"]]);
    assert_eq!(old["representation"], "H[]");
    for view in old["floating_nodes"][0]["nodes"].as_array().unwrap() {
        assert_eq!(view["visible"], true);
        assert_eq!(view["focused"], false);
    }
    assert!(floating_root_app_ids(current).is_empty());
    let empty = events.iter().find(|event| event["change"] == "empty");
    let empty = &empty.unwrap()["current"];
    assert_eq!(empty["name"], "1");
    assert_eq!(empty["representation"], "H[]");
    assert!(floating_root_app_ids(empty).is_empty());

    // Beside other containers, only the group moves. Every event of a chain
    // finds it on the workspace that event leaves.
    let (mut fixture, socket, client) = sticky_event_fixture();
    let events = workspace_switch_events(
        &mut fixture,
        &socket,
        client,
        &[
            "@tiled",
            "@floating",
            "floating enable",
            "focus tiling",
            "@group-1",
            "splitv",
            "@group-2",
            "focus parent",
            "floating enable",
            "sticky enable",
        ],
        "workspace 6; workspace 1",
    );
    let focus = focus_changes(&events);
    assert_eq!(focus.len(), 2, "{events:#?}");
    let (old, current) = focus[0];
    assert_eq!(
        floating_root_app_ids(old),
        [vec!["floating"], vec!["group-1", "group-2"]]
    );
    assert_eq!(old["nodes"][0]["app_id"], "tiled");
    assert!(floating_root_app_ids(current).is_empty());
    let (old, current) = focus[1];
    assert_eq!(floating_root_app_ids(old), [["group-1", "group-2"]]);
    assert_eq!(floating_root_app_ids(current), [["floating"]]);
}

/// A workspace shown from another output takes the sticky floaters of the
/// workspace it hides, which is not the one the focus leaves
/// (`last_workspace`, `sway/sway/input/seat.c:1146-1150,1209-1221`).
#[test]
fn a_workspace_focused_from_another_output_does_not_list_its_sticky_arrivals() {
    let (mut fixture, socket, client) = sticky_event_fixture();
    let events = workspace_switch_events(
        &mut fixture,
        &socket,
        client,
        &[
            "focus output right",
            "workspace 5",
            "@five-floating",
            "floating enable",
            "workspace 2",
            "@sticky",
            "floating enable",
            "sticky enable",
            "focus output left",
            "@one-floating",
            "floating enable",
        ],
        "workspace 5",
    );
    let (old, current) = focus_changes(&events)[0];
    assert_eq!((&old["name"], &current["name"]), (&"1".into(), &"5".into()));
    assert_eq!(floating_root_app_ids(old), [["one-floating"]]);
    assert_eq!(floating_root_app_ids(current), [["five-floating"]]);
}
