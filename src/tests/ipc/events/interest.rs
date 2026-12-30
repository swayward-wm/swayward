// Only `window`, `workspace` and `output` subscribers receive what the tree
// diff produces, so the event bridge describes the tree for them alone.

/// Connect and subscribe to `families`, returning the stream and the bytes
/// read past the reply.
fn subscribed_stream(
    fixture: &mut Fixture,
    socket: &std::path::Path,
    families: &str,
) -> (UnixStream, Vec<u8>) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, families).unwrap())
        .unwrap();
    let ((msg_type, reply), remainder) =
        read_ipc_reply_with_remainder(fixture, &mut stream, Vec::new());
    assert_eq!(msg_type, MessageType::Subscribe as u32);
    assert_eq!(reply, r#"{"success": true}"#, "{families}");
    (stream, remainder)
}

fn send_ipc_event(fixture: &mut Fixture, event: swayward_ipc::legacy::Event) {
    fixture
        .swayward()
        .ipc_server
        .as_ref()
        .unwrap()
        .send_event(event);
}

fn mode_barrier() -> swayward_ipc::legacy::Event {
    swayward_ipc::legacy::Event::BindingModeChanged {
        mode: "barrier".into(),
        pango_markup: false,
    }
}

#[test]
fn non_tree_subscribers_never_describe_the_tree_on_refresh() {
    use swayward_ipc::legacy::Event;
    let cases = [
        (
            "shutdown",
            Event::Shutdown {
                reason: "exit".into(),
            },
            EVENT_SHUTDOWN,
        ),
        ("mode", mode_barrier(), EVENT_MODE),
        (
            "binding",
            Event::SwayBinding {
                command: "nop".into(),
                event_state_mask: Vec::new(),
                input_codes: Vec::new(),
                input_code: 0,
                symbols: vec!["a".into()],
                symbol: Some("a".into()),
                input_type: "keyboard".into(),
            },
            EVENT_BINDING,
        ),
        (
            "tick",
            Event::Tick {
                payload: "barrier".into(),
                first: false,
            },
            EVENT_TICK,
        ),
        (
            "input",
            Event::SwayInputChanged {
                change: "added".into(),
                input: serde_json::json!({"identifier": "test"}),
            },
            EVENT_INPUT,
        ),
        ("barconfig_update", mode_barrier(), 0),
        ("bar_state_update", mode_barrier(), 0),
    ];
    for (family, event, expected_type) in cases {
        let (mut fixture, socket) = ipc_fixture();
        fixture.add_output(1, (1920, 1080));
        let client = fixture.add_client();
        map_test_window(&mut fixture, client, "existing");

        let (mut subscriber, mut remainder) =
            subscribed_stream(&mut fixture, &socket, &format!(r#"["{family}"]"#));
        if family == "tick" {
            (_, remainder) =
                read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
        }

        let before = crate::ipc::tree::describe_tree_calls();
        map_test_window(&mut fixture, client, "mapped");
        assert!(crate::command::execute(fixture.niri_state(), "focus left")[0].success);
        for _ in 0..3 {
            fixture.niri_state().ipc_refresh_layout();
        }
        assert_eq!(
            crate::ipc::tree::describe_tree_calls(),
            before,
            "a {family}-only subscriber must not cost a tree description"
        );

        send_ipc_event(&mut fixture, event);
        let next = try_read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
        if expected_type == 0 {
            assert!(next.is_none(), "{family} received an event: {next:?}");
        } else {
            let ((event_type, _), remainder) = next.expect(family);
            assert_eq!(event_type, expected_type, "{family}");
            assert!(remainder.is_empty(), "{family}");
        }
    }
}

#[test]
fn an_additive_window_subscribe_gets_neither_history_nor_a_gap() {
    // A partially rejected subscribe still arms the families before the bad
    // entry (`sway/sway/ipc-server.c:720-792`).
    for (payload, reply) in [
        (r#"["window"]"#, r#"{"success": true}"#),
        (r#"["window", 5]"#, r#"{"success": false}"#),
    ] {
        let (mut fixture, socket) = ipc_fixture();
        fixture.add_output(1, (1920, 1080));
        let client = fixture.add_client();
        map_test_window(&mut fixture, client, "before");
        let (mut subscriber, remainder) = subscribed_stream(&mut fixture, &socket, r#"["mode"]"#);
        assert!(remainder.is_empty());

        // The baseline goes stale: nothing is subscribed to the tree.
        let before = crate::ipc::tree::describe_tree_calls();
        map_test_window(&mut fixture, client, "history");
        fixture.niri_state().ipc_refresh_layout();
        assert_eq!(crate::ipc::tree::describe_tree_calls(), before);

        subscriber
            .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, payload).unwrap())
            .unwrap();
        let ((msg_type, actual), remainder) =
            read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
        assert_eq!(msg_type, MessageType::Subscribe as u32);
        assert_eq!(actual, reply, "{payload}");

        // Nothing the stale baseline yields reaches the new subscriber.
        send_ipc_event(&mut fixture, mode_barrier());
        let ((event_type, _), remainder) =
            read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
        assert_eq!(event_type, EVENT_MODE, "{payload}: history leaked");

        // And the next change arrives against the warmed baseline.
        map_test_window(&mut fixture, client, "live");
        fixture.niri_state().ipc_refresh_layout();
        let ((event_type, event), _) =
            read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
        assert_eq!(event_type, EVENT_WINDOW, "{payload}");
        let event = serde_json::from_str::<Value>(&event).unwrap();
        assert_eq!(event["change"], "new", "{payload}");
        assert_eq!(event["container"]["app_id"], "live", "{payload}");
    }
}

#[test]
fn an_additive_workspace_subscribe_reports_focus_from_the_current_workspace() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "anchor");
    let (mut subscriber, _) = subscribed_stream(&mut fixture, &socket, r#"["mode"]"#);

    // Leave workspace 1 while no one diffs the tree.
    assert!(crate::command::execute(fixture.niri_state(), "workspace 2")[0].success);

    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let ((_, reply), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(reply, r#"{"success": true}"#);
    send_ipc_event(&mut fixture, mode_barrier());
    let ((event_type, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_MODE, "workspace history leaked");

    assert!(crate::command::execute(fixture.niri_state(), "workspace 3")[0].success);
    let mut changes = Vec::new();
    let mut remainder = remainder;
    while let Some(((event_type, event), rest)) =
        try_read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder)
    {
        assert_eq!(event_type, EVENT_WORKSPACE);
        let event = serde_json::from_str::<Value>(&event).unwrap();
        changes.push((
            event["change"].as_str().unwrap().to_owned(),
            event["old"]["name"].clone(),
            event["current"]["name"].clone(),
        ));
        remainder = rest;
    }
    assert_eq!(
        changes,
        [
            ("init".to_owned(), Value::Null, "3".into()),
            ("focus".to_owned(), "2".into(), "3".into()),
            ("empty".to_owned(), Value::Null, "2".into()),
        ]
    );
}

#[test]
fn a_rejected_subscribe_arms_nothing() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    let (mut subscriber, _) = subscribed_stream(&mut fixture, &socket, r#"["mode"]"#);
    subscriber
        .write_all(
            &swayward_ipc::wire::encode(MessageType::Subscribe, r#"["bogus","window"]"#).unwrap(),
        )
        .unwrap();
    let ((_, reply), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(reply, r#"{"success": false}"#);

    let before = crate::ipc::tree::describe_tree_calls();
    map_test_window(&mut fixture, client, "unseen");
    fixture.niri_state().ipc_refresh_layout();
    assert_eq!(crate::ipc::tree::describe_tree_calls(), before);
    send_ipc_event(&mut fixture, mode_barrier());
    let ((event_type, _), _) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_MODE);
}

#[test]
fn a_same_workspace_command_does_not_describe_the_settled_tree() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    for app_id in ["a", "b", "c"] {
        map_test_window(&mut fixture, client, app_id);
    }
    let mut subscriber = subscribe_to_window_events(&mut fixture, &socket);

    let mut remainder = Vec::new();
    for (command, change) in [("focus left", "focus"), ("move left", "move")] {
        let builds = crate::ipc::server::settled_tree_builds();
        assert!(crate::command::execute(fixture.niri_state(), command)[0].success);
        assert_eq!(
            crate::ipc::server::settled_tree_builds(),
            builds,
            "{command}"
        );
        // Keyboard focus, which the focus event reports, follows on the
        // next refresh.
        fixture.niri_state().update_keyboard_focus();
        fixture.niri_state().ipc_refresh_layout();
        let ((event_type, event), rest) =
            read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
        assert_eq!(event_type, EVENT_WINDOW);
        let event = serde_json::from_str::<Value>(&event).unwrap();
        assert_eq!(event["change"], change, "{command}");
        remainder = rest;
    }
}

#[test]
fn a_workspace_switch_reports_both_workspaces_as_the_settled_tree() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    for app_id in ["a", "b"] {
        map_test_window(&mut fixture, client, app_id);
    }
    assert!(crate::command::execute(fixture.niri_state(), "workspace 2")[0].success);
    map_test_window(&mut fixture, client, "c");
    let (mut subscriber, remainder) = subscribed_stream(&mut fixture, &socket, r#"["workspace"]"#);

    let builds = crate::ipc::server::settled_tree_builds();
    assert!(crate::command::execute(fixture.niri_state(), "workspace 1")[0].success);
    assert_eq!(crate::ipc::server::settled_tree_builds(), builds + 1);
    let ((event_type, event), _) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_WORKSPACE);
    let event = serde_json::from_str::<Value>(&event).unwrap();
    assert_eq!(event["change"], "focus");

    let mut workspaces = Vec::new();
    collect_workspace_nodes(&get_tree(&mut fixture), &mut workspaces);
    let workspace = |name: &str| {
        workspaces
            .iter()
            .find(|workspace| workspace["name"] == name)
            .unwrap()
            .clone()
    };
    let mut old = workspace("2");
    old["focused"] = false.into();
    let mut current = workspace("1");
    current["focused"] = true.into();
    assert_eq!(event["old"], old);
    assert_eq!(event["current"], current);
}

#[test]
fn a_dropped_subscriber_takes_its_families_with_it() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    let mut window = subscribe_to_window_events(&mut fixture, &socket);
    // A `mode` subscriber that never reads overflows its queue and is
    // dropped. The window subscriber is sent none of that traffic, so it
    // keeps its queue and its stream.
    let (_mode, _) = subscribed_stream(&mut fixture, &socket, r#"["mode"]"#);
    assert_eq!(event_stream_count(&mut fixture), 2);
    for _ in 0..4097 {
        send_ipc_event(&mut fixture, mode_barrier());
    }
    assert_eq!(event_stream_count(&mut fixture), 1);

    let before = crate::ipc::tree::describe_tree_calls();
    map_test_window(&mut fixture, client, "seen");
    fixture.niri_state().ipc_refresh_layout();
    assert!(crate::ipc::tree::describe_tree_calls() > before);
    let ((event_type, event), _) =
        read_ipc_reply_with_remainder(&mut fixture, &mut window, Vec::new());
    assert_eq!(event_type, EVENT_WINDOW);
    assert_eq!(
        serde_json::from_str::<Value>(&event).unwrap()["change"],
        "new"
    );

    // Dropping the connection takes the last tree interest with it.
    drop(window);
    let deadline = Instant::now() + Duration::from_secs(1);
    while event_stream_count(&mut fixture) != 0 && Instant::now() < deadline {
        fixture.dispatch();
    }
    assert_eq!(event_stream_count(&mut fixture), 0);
    let before = crate::ipc::tree::describe_tree_calls();
    map_test_window(&mut fixture, client, "unseen");
    fixture.niri_state().ipc_refresh_layout();
    assert_eq!(crate::ipc::tree::describe_tree_calls(), before);
}

/// Map one window and return its sway container id.
fn snapshot_target(fixture: &mut Fixture) -> i64 {
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    map_test_window(fixture, client, "target");
    crate::ipc::tree::window_id(fixture.swayward().layout.focus().unwrap().id())
}

#[test]
fn container_snapshots_describe_the_tree_only_for_window_subscribers() {
    // A snapshot only travels in a `window` event.
    for families in [
        None,
        Some(r#"["mode"]"#),
        Some(r#"["binding"]"#),
        Some(r#"["workspace", "output"]"#),
        Some(r#"["window"]"#),
        Some(r#"["mode", "window"]"#),
    ] {
        let (mut fixture, socket) = ipc_fixture();
        let id = snapshot_target(&mut fixture);
        let _subscriber =
            families.map(|families| subscribed_stream(&mut fixture, &socket, families));
        let window = families.is_some_and(|families| families.contains("window"));

        let before = crate::ipc::tree::describe_tree_calls();
        let snapshot = fixture.niri_state().ipc_container_snapshot(id);
        assert_eq!(
            crate::ipc::tree::describe_tree_calls() - before,
            usize::from(window),
            "{families:?}"
        );
        match snapshot {
            Some(container) => {
                assert!(window, "{families:?}");
                assert_eq!(container["id"], id);
                assert_eq!(container["app_id"], "target");
            }
            None => assert!(!window, "{families:?}"),
        }
    }
}

#[test]
fn an_open_workspace_transaction_still_takes_container_snapshots() {
    // The transaction's ordering passes read the window events it queued
    // next to the workspace ones, whoever is subscribed.
    for families in [r#"["mode"]"#, r#"["workspace"]"#] {
        let (mut fixture, socket) = ipc_fixture();
        let id = snapshot_target(&mut fixture);
        let _subscriber = subscribed_stream(&mut fixture, &socket, families);

        let state = fixture.niri_state();
        assert!(state.ipc_container_snapshot(id).is_none(), "{families}");
        state.ipc_begin_workspace_transaction();
        let container = state.ipc_container_snapshot(id).expect(families);
        assert_eq!(container["id"], id, "{families}");
        state.ipc_commit_workspace_transaction();
        assert!(state.ipc_container_snapshot(id).is_none(), "{families}");
    }
}

#[test]
fn replace_mode_mark_without_window_subscribers_describes_no_tree() {
    let (mut fixture, _socket) = ipc_fixture();
    let id = snapshot_target(&mut fixture);
    let window = fixture.swayward().layout.focus().unwrap().id();
    assert_eq!(crate::ipc::tree::window_id(window), id);

    let before = crate::ipc::tree::describe_tree_calls();
    for command in ["mark first", "mark second"] {
        assert!(crate::command::execute(fixture.niri_state(), command)[0].success);
        fixture.niri_state().ipc_refresh_layout();
    }
    assert_eq!(crate::ipc::tree::describe_tree_calls(), before);
    let swayward = fixture.swayward();
    assert_eq!(
        swayward.marks_by_window.get(&window),
        Some(&vec!["second".to_owned()])
    );
    assert_eq!(swayward.marks.get("first"), None);
    assert_eq!(swayward.marks.get("second"), Some(&window));
}

#[test]
fn replace_mode_mark_reports_the_cleared_marks_to_window_subscribers() {
    let (mut fixture, socket) = ipc_fixture();
    let id = snapshot_target(&mut fixture);
    let mut subscriber = subscribe_to_window_events(&mut fixture, &socket);

    let mut events = Vec::new();
    let mut remainder = Vec::new();
    for command in ["mark first", "mark second"] {
        assert!(crate::command::execute(fixture.niri_state(), command)[0].success);
        fixture.niri_state().ipc_refresh_layout();
        while let Some(((event_type, payload), rest)) =
            try_read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder.clone())
        {
            remainder = rest;
            assert_eq!(event_type, EVENT_WINDOW);
            let event = serde_json::from_str::<Value>(&payload).unwrap();
            assert_eq!(event["container"]["id"], id);
            events.push((
                event["change"].as_str().unwrap().to_owned(),
                event["container"]["marks"].clone(),
            ));
        }
    }
    let mark = |marks: Value| ("mark".to_owned(), marks);
    assert_eq!(
        events,
        [
            mark(serde_json::json!([])),
            mark(serde_json::json!(["first"])),
            mark(serde_json::json!([])),
            mark(serde_json::json!(["second"])),
        ]
    );
    let window = fixture.swayward().layout.focus().unwrap().id();
    assert_eq!(
        fixture.swayward().marks_by_window.get(&window),
        Some(&vec!["second".to_owned()])
    );
}
