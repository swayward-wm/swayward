#[test]
fn get_tree_hides_windows_on_background_workspaces() {
    // Sway reports `visible` per window, not per workspace: the captured
    // tests/fixtures/sway/two_workspaces.tree.json has visible:false on the
    // window sitting on the background workspace. Waybar's hasFlag recurses
    // into child nodes, so a window that always claims visibility lights up
    // every workspace button on the bar.
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));

    let client = fixture.add_client();
    for command in ["workspace 1", "workspace 2"] {
        assert!(crate::command::execute(fixture.niri_state(), command)[0].success);
        let window = fixture.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        fixture.roundtrip(client);
        let window = fixture.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        fixture.double_roundtrip(client);
    }

    let mut stream = UnixStream::connect(&socket).unwrap();
    let tree = query_ipc(&mut fixture, &mut stream, MessageType::GetTree);

    fn windows(node: &Value, workspace: Option<&str>, out: &mut Vec<(String, bool)>) {
        let workspace = if node["type"] == "workspace" {
            node["name"].as_str()
        } else {
            workspace
        };
        if node["type"] == "con" && node["nodes"].as_array().is_none_or(|n| n.is_empty()) {
            out.push((workspace.unwrap_or("?").to_owned(), node["visible"] == true));
        }
        for key in ["nodes", "floating_nodes"] {
            for child in node[key].as_array().into_iter().flatten() {
                windows(child, workspace, out);
            }
        }
    }

    let mut found = Vec::new();
    windows(&tree, None, &mut found);
    found.sort();
    assert_eq!(
        found,
        [("1".to_owned(), false), ("2".to_owned(), true)],
        "only the active workspace's window is visible"
    );
}

#[test]
fn every_message_type_replies_and_leaves_the_connection_usable() {
    // AGENTS.md: every SWAYSOCK reply is sway-shaped or a structured failure,
    // and it never hangs. Enumerate boundary and unknown request numbers, not
    // only the currently named MessageType variants.
    //
    // Sway's own range is 0..=12 plus 100 and 101 (sway/include/ipc.h:8-24). 11 is
    // IPC_SYNC, which sway declines with {"success": false} rather than
    // closing the socket (sway/sway/ipc-server.c:919-925).
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1920, 1080));
    fixture.niri_state().ipc_refresh_layout();
    let mut stream = UnixStream::connect(&socket).unwrap();

    let types: Vec<u32> = (0..=13)
        .chain([99, 100, 101, 102, 1000, 9999, u32::MAX])
        .collect();
    for raw_type in types {
        // SUBSCRIBE needs a JSON array; anything else would be a parse failure
        // rather than a test of the type dispatch.
        let payload = if raw_type == 2 { "[]" } else { "" };
        stream
            .write_all(&swayward_ipc::wire::encode_raw(raw_type, payload).unwrap())
            .unwrap();
        let (reply_type, reply) = read_ipc_reply(&mut fixture, &mut stream);

        assert_eq!(
            reply_type, raw_type,
            "reply must echo the request type for {raw_type}"
        );
        let value: Value = serde_json::from_str(&reply)
            .unwrap_or_else(|e| panic!("type {raw_type} returned invalid JSON: {reply}: {e}"));

        match raw_type {
            0 | 1 | 3 | 5 | 6 | 8 | 100 | 101 => assert!(
                value.is_array(),
                "type {raw_type} must reply with an array, got {reply}"
            ),
            2 | 4 | 7 | 9 | 10 | 12 => assert!(
                value.is_object(),
                "type {raw_type} must reply with an object, got {reply}"
            ),
            _ => assert!(value.is_object(), "failure {raw_type} must be an object"),
        }
        if raw_type == 11 {
            assert_eq!(
                value,
                serde_json::json!({"success": false}),
                "IPC_SYNC must match sway's decline exactly"
            );
        }
        if !matches!(raw_type, 0..=12 | 100 | 101) {
            assert_eq!(
                value,
                serde_json::json!({"success": false, "error": "not implemented"}),
                "unsupported type {raw_type} must report failure"
            );
        }
    }

    // The connection survived every unsupported type and still serves a real
    // request. A client that gets one bad reply and a dead socket is worse off
    // than one that gets an error.
    let version = query_ipc(&mut fixture, &mut stream, MessageType::GetVersion);
    assert_eq!(version["variant"], "swayward");
}

#[test]
fn get_version_reports_swayward_version_independently_of_niri_base() {
    let (mut fixture, socket) = ipc_fixture();
    let mut stream = UnixStream::connect(socket).unwrap();

    let version = query_ipc(&mut fixture, &mut stream, MessageType::GetVersion);
    let human_readable = version["human_readable"].as_str().unwrap();

    assert!(human_readable.starts_with(&format!("swayward {} (", crate::utils::SWAYWARD_VERSION)));
    assert!(human_readable.ends_with(')'));
    assert_eq!(version["major"], 1);
    assert_eq!(version["minor"], 0);
    assert_eq!(version["patch"], 0);
}

fn nested_split_fixture() -> Fixture {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    for _ in 0..3 {
        let window = fixture.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        fixture.roundtrip(client);
        let window = fixture.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        fixture.double_roundtrip(client);
    }
    fixture.swayward().layout.nest_or_unnest_window_left(None);
    assert!(crate::command::execute(fixture.niri_state(), "focus parent")[0].success);
    assert!(fixture
        .swayward()
        .layout
        .active_workspace()
        .unwrap()
        .focused_container_node()
        .is_some());
    fixture
}

fn command_tree(fixture: &mut Fixture) -> Value {
    let swayward = fixture.swayward();
    serde_json::to_value(describe_tree(
        &swayward.layout,
        &swayward.global_space,
        &swayward.marks_by_window,
        &swayward.marks_by_container,
    ))
    .unwrap()
}

#[test]
fn floating_group_command_serializes_one_recursive_root() {
    let mut fixture = nested_split_fixture();

    let outcomes = crate::command::execute(fixture.niri_state(), "floating enable");

    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert!(outcomes[0].success, "{outcomes:?}");
    let tree = command_tree(&mut fixture);
    fn visible_workspace(node: &Value) -> Option<&Value> {
        if node["type"] == "workspace" && node["name"] != "__i3_scratch" {
            return Some(node);
        }
        node["nodes"].as_array()?.iter().find_map(visible_workspace)
    }
    let workspace = visible_workspace(&tree).unwrap();
    assert_eq!(workspace["nodes"].as_array().unwrap().len(), 1, "{tree:#}");
    let floating = &workspace["floating_nodes"];
    assert_eq!(floating.as_array().unwrap().len(), 1);
    assert_eq!(floating[0]["type"], "floating_con");
    assert_eq!(floating[0]["floating"], "user_on");
    fn leaf_count(node: &Value) -> usize {
        if node["type"] == "con" && node["nodes"].as_array().is_some_and(Vec::is_empty) {
            return 1;
        }
        node["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(leaf_count)
            .sum()
    }
    assert_eq!(leaf_count(&floating[0]), 2, "{tree:#}");
}

#[test]
fn move_position_moves_a_focused_floating_group() {
    let mut fixture = nested_split_fixture();
    assert!(crate::command::execute(fixture.niri_state(), "floating enable")[0].success);

    let outcomes = crate::command::execute(fixture.niri_state(), "move position 120 100");

    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert!(outcomes[0].success, "{outcomes:?}");
    let tree = command_tree(&mut fixture);
    let floating = find_json_node(&tree, "floating_con", false).unwrap();
    assert_eq!(floating["rect"]["x"], 120);
    assert_eq!(floating["rect"]["y"], 100);

    let id = floating["id"].as_u64().unwrap();
    let outcomes = crate::command::execute(
        fixture.niri_state(),
        &format!("[con_id={id}] move position 75 50"),
    );
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert!(outcomes[0].success, "{outcomes:?}");
    let tree = command_tree(&mut fixture);
    let floating = find_json_node(&tree, "floating_con", false).unwrap();
    assert_eq!(floating["rect"]["x"], 75);
    assert_eq!(floating["rect"]["y"], 50);

    let outcomes = crate::command::execute(fixture.niri_state(), "move position center");
    assert!(outcomes[0].success, "{outcomes:?}");
    let tree = command_tree(&mut fixture);
    let floating = find_json_node(&tree, "floating_con", false).unwrap();
    assert_eq!(floating["rect"]["x"], 200);
    assert_eq!(floating["rect"]["y"], 75);

    assert!(crate::command::execute(fixture.niri_state(), "focus child")[0].success);
    let outcomes = crate::command::execute(fixture.niri_state(), "move position 300 250");
    assert_eq!(
        outcomes[0].error.as_deref(),
        Some("Only floating containers can be moved to an absolute position"),
        "{outcomes:?}"
    );
    let tree = command_tree(&mut fixture);
    let floating = find_json_node(&tree, "floating_con", false).unwrap();
    assert_eq!(floating["rect"]["x"], 200);
    assert_eq!(floating["rect"]["y"], 75);
}

#[test]
fn criteria_targeted_floating_group_commands_operate_on_the_root() {
    let mut fixture = nested_split_fixture();
    assert!(crate::command::execute(fixture.niri_state(), "mark floating-group")[0].success);
    assert!(crate::command::execute(fixture.niri_state(), "focus child")[0].success);

    for command in [
        r#"[con_mark="floating-group"] floating enable"#,
        r#"[con_mark="floating-group"] sticky enable"#,
        r#"[con_mark="floating-group"] move scratchpad"#,
    ] {
        let outcomes = crate::command::execute(fixture.niri_state(), command);
        assert_eq!(outcomes.len(), 1, "{command}: {outcomes:?}");
        assert!(outcomes[0].success, "{command}: {outcomes:?}");
    }
    assert_eq!(fixture.swayward().layout.scratchpad_windows().count(), 2);
}

#[test]
fn sticky_on_a_focused_floating_group_marks_the_root() {
    // Oracle: grouped_sticky_events (grouped_sticky_after). Sway sets
    // is_sticky on the focused container, here the floating group itself
    // (sway/commands/sticky.c:20-26).
    let mut fixture = nested_split_fixture();
    assert!(crate::command::execute(fixture.niri_state(), "floating enable")[0].success);
    assert!(crate::command::execute(fixture.niri_state(), "sticky enable")[0].success);

    let tree = command_tree(&mut fixture);
    let floating = &tree["nodes"][1]["nodes"][0]["floating_nodes"];
    assert_eq!(floating.as_array().map(Vec::len), Some(1), "{tree:#}");
    assert_eq!(floating[0]["sticky"], true, "{tree:#}");
    for child in floating[0]["nodes"].as_array().unwrap() {
        assert_eq!(child["sticky"], false, "{tree:#}");
    }
}

#[test]
fn floating_accepts_sways_boolean_vocabulary() {
    let mut f = Fixture::new();
    f.add_output(1, (800, 600));
    let client = f.add_client();
    let window = f.client(client).create_window();
    window.commit();
    let surface = window.surface.clone();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    for (value, expected) in [
        ("1", true),
        ("yes", true),
        ("on", true),
        ("true", true),
        ("enable", true),
        ("enabled", true),
        ("active", true),
        ("no", false),
        ("off", false),
        ("false", false),
        ("disable", false),
        ("disabled", false),
        ("inactive", false),
        ("arbitrary", false),
    ] {
        let command = format!("floating {value}");
        let outcome = crate::command::execute(f.niri_state(), &command);
        assert!(outcome[0].success, "{command}: {outcome:?}");
        let window = f.swayward().layout.focus().unwrap().window.clone();
        assert_eq!(
            f.swayward()
                .layout
                .workspaces()
                .any(|(_, _, workspace)| workspace.is_floating(&window)),
            expected,
            "{command}"
        );
    }
    for expected in [true, false] {
        let outcome = crate::command::execute(f.niri_state(), "floating toggle");
        assert!(outcome[0].success, "{outcome:?}");
        let window = f.swayward().layout.focus().unwrap().window.clone();
        assert_eq!(
            f.swayward()
                .layout
                .workspaces()
                .any(|(_, _, workspace)| workspace.is_floating(&window)),
            expected
        );
    }

    for (command, expected) in [
        (
            "floating",
            "Invalid floating command (expected 1 argument, got 0)",
        ),
        (
            "floating yes now",
            "Invalid floating command (expected 1 argument, got 2)",
        ),
    ] {
        let outcome = crate::command::execute(f.niri_state(), command);
        assert_eq!(outcome[0].error.as_deref(), Some(expected), "{command}");
        assert_eq!(outcome[0].parse_error, Some(true));
    }
}

#[test]
fn floating_sizes_accept_i32_values_and_reject_malformed_values() {
    let mut f = Fixture::new();
    f.add_output(1, (800, 600));

    for (command, minimum, expected) in [
        ("floating_minimum_size -10 x +20", true, (-10, 20)),
        (
            "floating_maximum_size 2147483647 x -2147483648",
            false,
            (i32::MAX, i32::MIN),
        ),
        // Sway casts strtol's long to int (`sway/sway/commands/floating_minmax_size.c`),
        // keeping the low 32 bits. Oracle: command-fuzz
        // family-floating_minimum_size-overflow and family-floating_maximum_size-overflow.
        (
            "floating_minimum_size 2147483648 x 50",
            true,
            (i32::MIN, 50),
        ),
        (
            "floating_maximum_size 10 x -2147483649",
            false,
            (10, i32::MAX),
        ),
    ] {
        let outcome = crate::command::execute(f.niri_state(), command);
        assert!(outcome[0].success, "{command}: {outcome:?}");
        let layout = &f.swayward().config.borrow().layout;
        let size = if minimum {
            layout.floating_minimum_size
        } else {
            layout.floating_maximum_size
        };
        assert_eq!((size.width, size.height), expected, "{command}");
    }

    for (command, expected) in [
        (
            "floating_minimum_size 10px x 20",
            "Expected 'floating_minimum_size <width> x <height>'",
        ),
        (
            "floating_minimum_size 10 by 20",
            "Expected 'floating_minimum_size <width> x <height>'",
        ),
        (
            "floating_minimum_size 10 x 20 extra",
            "Invalid floating_minimum_size command (expected 3 arguments, got 4)",
        ),
        (
            "floating_maximum_size wide x 20",
            "Expected 'floating_maximum_size <width> x <height>'",
        ),
        (
            "floating_maximum_size 10 X 20",
            "Expected 'floating_maximum_size <width> x <height>'",
        ),
        (
            "floating_maximum_size 10 x",
            "Invalid floating_maximum_size command (expected 3 arguments, got 2)",
        ),
    ] {
        let before = f.swayward().config.borrow().layout.clone();
        let outcome = crate::command::execute(f.niri_state(), command);
        assert_eq!(outcome[0].error.as_deref(), Some(expected), "{command}");
        assert_eq!(outcome[0].parse_error, Some(true), "{command}");
        assert_eq!(f.swayward().config.borrow().layout, before, "{command}");
    }
}

/// Oracle: scratchpad_group_marked (hidden and shown). Sway keeps a marked
/// floating group's marks while it is in the scratchpad: GET_TREE shows them
/// on the hidden root, GET_MARKS lists them (`sway/sway/ipc-server.c:604-610`
/// walks hidden scratchpad containers through `root_for_each_container`), and
/// `[con_mark=...] scratchpad show` finds the group again.
#[test]
fn marked_floating_group_keeps_its_mark_through_the_scratchpad() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    for command in [None, Some("splitv"), Some("splith")] {
        if let Some(command) = command {
            assert!(crate::command::execute(f.niri_state(), command)[0].success);
        }
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }
    for command in [
        "focus parent",
        "mark oracle-group",
        "floating enable",
        "move scratchpad",
    ] {
        assert!(
            crate::command::execute(f.niri_state(), command)[0].success,
            "{command}"
        );
    }

    fn marked(node: &Value, out: &mut Vec<(String, String)>) {
        if node["marks"]
            .as_array()
            .is_some_and(|marks| marks.iter().any(|mark| mark == "oracle-group"))
        {
            out.push((
                node["type"].as_str().unwrap().to_owned(),
                node["scratchpad_state"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            ));
        }
        for key in ["nodes", "floating_nodes"] {
            for child in node[key].as_array().into_iter().flatten() {
                marked(child, out);
            }
        }
    }
    let mut hidden = Vec::new();
    marked(&command_tree(&mut f), &mut hidden);
    assert_eq!(hidden, [("floating_con".to_owned(), "fresh".to_owned())]);

    let outcome = crate::command::execute(
        f.niri_state(),
        "[con_mark=\"oracle-group\"] scratchpad show",
    );
    assert!(outcome[0].success, "{outcome:?}");
    let tree = command_tree(&mut f);
    let mut shown = Vec::new();
    marked(&tree, &mut shown);
    // Only the mark and the group's placement are pinned here; the shown
    // group's scratchpad_state is a separate known difference.
    assert_eq!(shown.len(), 1, "{tree:#}");
    assert_eq!(shown[0].0, "floating_con");
    let workspace = &tree["nodes"][1]["nodes"][0];
    assert_eq!(
        workspace["floating_nodes"].as_array().unwrap().len(),
        1,
        "{tree:#}"
    );
}
#[test]
fn hiding_active_standalone_float_falls_back_to_the_recursive_root() {
    let mut fixture = nested_split_fixture();
    assert!(crate::command::execute(fixture.niri_state(), "floating enable")[0].success);
    let client = fixture.add_client();
    let mut standalone = Vec::new();
    for app_id in ["standalone-a", "standalone-b"] {
        let window = fixture.client(client).create_window();
        window.xdg_toplevel.set_app_id(app_id.into());
        window.commit();
        let surface = window.surface.clone();
        fixture.roundtrip(client);
        let window = fixture.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        fixture.double_roundtrip(client);
        assert!(crate::command::execute(fixture.niri_state(), "floating enable")[0].success);
        standalone.push(fixture.swayward().layout.focus().unwrap().id());
    }
    assert!(crate::command::execute(fixture.niri_state(), "move scratchpad")[0].success);
    let active = fixture
        .swayward()
        .layout
        .active_workspace()
        .unwrap()
        .floating()
        .active_window()
        .unwrap()
        .id();
    assert_eq!(active, standalone[0]);
}

/// Oracle: inhibit_idle_tree_reports_policy_result; differential seeds 1589,
/// 1302, 4296. GET_TREE's `inhibit_idle` is `view_inhibit_idle`, the user
/// policy evaluated against the view's current state
/// (`sway/sway/desktop/idle_inhibit_v1.c:114-163`), so it turns false when a
/// `focus` view loses focus or a `visible` view is hidden by a workspace switch
/// or an inactive tab.
#[test]
fn get_tree_inhibit_idle_follows_focus_and_visibility() {
    fn views(node: &Value, out: &mut Vec<Value>) {
        if node["type"] == "con" && node["nodes"].as_array().is_none_or(|n| n.is_empty()) {
            out.push(node.clone());
        }
        for key in ["nodes", "floating_nodes"] {
            for child in node[key].as_array().into_iter().flatten() {
                views(child, out);
            }
        }
    }
    let inhibit = |fixture: &mut Fixture| {
        let mut out = Vec::new();
        views(&command_tree(fixture), &mut out);
        out.iter()
            .map(|view| {
                (
                    view["idle_inhibitors"]["user"].as_str().unwrap().to_owned(),
                    view["inhibit_idle"].as_bool().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let run = |fixture: &mut Fixture, command: &str| {
        assert!(
            crate::command::execute(fixture.niri_state(), command)[0].success,
            "{command}"
        );
    };
    let open = |fixture: &mut Fixture, client| {
        let window = fixture.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        fixture.roundtrip(client);
        let window = fixture.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        fixture.double_roundtrip(client);
    };
    let pair = |user: &str, active| vec![(user.to_owned(), active)];

    // `focus` holds only while the view has the seat focus.
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1280, 720));
    let client = fixture.add_client();
    open(&mut fixture, client);
    run(&mut fixture, "inhibit_idle focus");
    assert_eq!(inhibit(&mut fixture), pair("focus", true));
    run(&mut fixture, "focus parent");
    assert_eq!(inhibit(&mut fixture), pair("focus", false));

    // `visible` drops when the workspace goes to the background.
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1280, 720));
    let client = fixture.add_client();
    open(&mut fixture, client);
    run(&mut fixture, "inhibit_idle visible");
    assert_eq!(inhibit(&mut fixture), pair("visible", true));
    run(&mut fixture, "workspace number 3");
    assert_eq!(inhibit(&mut fixture), pair("visible", false));

    // ...and when another tab takes the front.
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1280, 720));
    let client = fixture.add_client();
    run(&mut fixture, "layout tabbed");
    open(&mut fixture, client);
    run(&mut fixture, "inhibit_idle visible");
    open(&mut fixture, client);
    assert_eq!(
        inhibit(&mut fixture),
        [("visible".to_owned(), false), ("none".to_owned(), false)]
    );
}

/// Refreshes the user-policy idle inhibitor and reads it back, checking it
/// against the per-window definition: `visible` holds when the window's
/// workspace is the active one on some output
/// (`Layout::window_is_on_visible_workspace`).
fn user_idle_inhibited(fixture: &mut Fixture) -> bool {
    use swayward_ipc::command::InhibitIdleMode;

    let swayward = fixture.swayward();
    let layout = &swayward.layout;
    let expected = layout
        .windows()
        .any(|(_, mapped)| match mapped.inhibit_idle_mode() {
            InhibitIdleMode::None => false,
            InhibitIdleMode::Open => true,
            InhibitIdleMode::Focus => mapped.is_focused(),
            InhibitIdleMode::Fullscreen => mapped.pending_sizing_mode().is_fullscreen(),
            InhibitIdleMode::Visible => layout.window_is_on_visible_workspace(&mapped.window),
        });
    swayward.refresh_idle_inhibit();
    let inhibited = swayward.idle_notifier_state.is_inhibited();
    assert_eq!(inhibited, expected, "per-window reference disagrees");
    inhibited
}

fn set_inhibit_idle(fixture: &mut Fixture, app_id: &str, mode: &str) {
    let command = format!("[app_id=\"^{app_id}$\"] inhibit_idle {mode}");
    assert!(
        crate::command::execute(fixture.niri_state(), &command)[0].success,
        "{command}"
    );
}

fn window_with_app_id(fixture: &mut Fixture, app_id: &str) -> smithay::desktop::Window {
    fixture
        .swayward()
        .layout
        .windows()
        .find(|(_, mapped)| {
            crate::utils::with_toplevel_role(mapped.toplevel(), |role| {
                role.app_id.as_deref() == Some(app_id)
            })
        })
        .unwrap()
        .1
        .window
        .clone()
}

/// `inhibit_idle visible` holds while the view's workspace is shown on any
/// output, primary or secondary, and drops when that workspace goes to the
/// background (`sway/sway/desktop/idle_inhibit_v1.c:114-163`).
#[test]
fn user_idle_inhibit_visible_follows_active_workspaces_on_every_output() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    f.add_output(2, (1280, 720));
    let client = f.add_client();

    f.niri_focus_output(1);
    run_ok(&mut f, "workspace one");
    map_app(&mut f, client, "primary");
    assert!(!user_idle_inhibited(&mut f));
    set_inhibit_idle(&mut f, "primary", "visible");
    assert!(user_idle_inhibited(&mut f));
    run_ok(&mut f, "workspace one-hidden");
    assert!(!user_idle_inhibited(&mut f));

    f.niri_focus_output(2);
    run_ok(&mut f, "workspace two");
    map_app(&mut f, client, "secondary");
    set_inhibit_idle(&mut f, "secondary", "visible");
    assert!(user_idle_inhibited(&mut f));
    run_ok(&mut f, "workspace two-hidden");
    assert!(!user_idle_inhibited(&mut f));

    // Showing either background workspace again restores the inhibitor,
    // even when focus moves to the other output.
    run_ok(&mut f, "workspace two");
    assert!(user_idle_inhibited(&mut f));
    f.niri_focus_output(1);
    assert!(user_idle_inhibited(&mut f));
    f.niri_focus_output(2);
    run_ok(&mut f, "workspace two-hidden");
    assert!(!user_idle_inhibited(&mut f));
    f.niri_focus_output(1);
    run_ok(&mut f, "workspace one");
    assert!(user_idle_inhibited(&mut f));

    // A `none` view on the shown workspace does not count.
    set_inhibit_idle(&mut f, "primary", "none");
    assert!(!user_idle_inhibited(&mut f));
}

/// A hidden scratchpad view or group sits on no workspace, so `visible`
/// does not hold for it; `scratchpad show` brings it back.
#[test]
fn user_idle_inhibit_visible_ignores_hidden_scratchpad() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let client = f.add_client();

    map_app(&mut f, client, "scratch");
    set_inhibit_idle(&mut f, "scratch", "visible");
    assert!(user_idle_inhibited(&mut f));
    run_ok(&mut f, "[app_id=\"^scratch$\"] move scratchpad");
    assert!(!user_idle_inhibited(&mut f));
    run_ok(&mut f, "scratchpad show");
    assert!(user_idle_inhibited(&mut f));

    // A hidden scratchpad group: every view below its root is hidden.
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    for app_id in ["sg-a", "sg-b", "sg-c"] {
        map_app(&mut f, client, app_id);
    }
    f.swayward().layout.nest_or_unnest_window_left(None);
    for command in ["focus parent", "move scratchpad"] {
        run_ok(&mut f, command);
    }
    let in_group: Vec<_> = ["sg-a", "sg-b", "sg-c"]
        .into_iter()
        .filter(|app_id| {
            let window = window_with_app_id(&mut f, app_id);
            f.swayward().layout.window_scratchpad_place(&window)
                == crate::layout::ScratchpadPlace::InHiddenGroup
        })
        .collect();
    assert!(!in_group.is_empty());
    for app_id in &in_group {
        set_inhibit_idle(&mut f, app_id, "visible");
    }
    assert!(!user_idle_inhibited(&mut f));
    run_ok(&mut f, "scratchpad show");
    assert!(user_idle_inhibited(&mut f));
}

/// `open`, `focus`, `fullscreen` and `none` read the view's own state,
/// wherever the view is.
#[test]
fn user_idle_inhibit_open_focus_fullscreen_and_none() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    map_app(&mut f, client, "a");
    map_app(&mut f, client, "b");

    set_inhibit_idle(&mut f, "a", "none");
    assert!(!user_idle_inhibited(&mut f));

    set_inhibit_idle(&mut f, "a", "focus");
    assert!(!user_idle_inhibited(&mut f));
    run_ok(&mut f, "[app_id=\"^a$\"] focus");
    assert!(user_idle_inhibited(&mut f));
    run_ok(&mut f, "[app_id=\"^b$\"] focus");
    assert!(!user_idle_inhibited(&mut f));

    set_inhibit_idle(&mut f, "a", "fullscreen");
    assert!(!user_idle_inhibited(&mut f));
    run_ok(&mut f, "[app_id=\"^a$\"] fullscreen enable");
    assert!(user_idle_inhibited(&mut f));
    run_ok(&mut f, "[app_id=\"^a$\"] fullscreen disable");
    assert!(!user_idle_inhibited(&mut f));

    // `open` holds even on a background workspace.
    set_inhibit_idle(&mut f, "a", "open");
    run_ok(&mut f, "workspace elsewhere");
    assert!(user_idle_inhibited(&mut f));
    set_inhibit_idle(&mut f, "a", "none");
    assert!(!user_idle_inhibited(&mut f));
}

/// With no outputs no workspace is shown, so `visible` drops while `open`
/// still holds.
#[test]
fn user_idle_inhibit_without_outputs() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    map_app(&mut f, client, "a");
    set_inhibit_idle(&mut f, "a", "visible");
    assert!(user_idle_inhibited(&mut f));

    let output = f.niri_output(1);
    f.swayward().remove_output(&output);
    assert_eq!(f.swayward().layout.monitors().count(), 0);
    assert!(!user_idle_inhibited(&mut f));

    let window = window_with_app_id(&mut f, "a");
    f.swayward().layout.with_windows_mut(|mapped, _| {
        if mapped.window == window {
            mapped.set_inhibit_idle_mode(swayward_ipc::command::InhibitIdleMode::Open);
        }
    });
    assert!(user_idle_inhibited(&mut f));
}

/// A tile held by an interactive move is on no workspace: `visible` drops for
/// it, while `open` and `focus` still read the view.
#[test]
fn user_idle_inhibit_during_interactive_move() {
    use swayward_ipc::command::InhibitIdleMode;

    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    map_app(&mut f, client, "a");
    run_ok(&mut f, "floating enable");
    let window = window_with_app_id(&mut f, "a");
    let output = f.niri_output(1);
    let layout = &mut f.swayward().layout;
    assert!(layout.interactive_move_begin(
        window.clone(),
        &output,
        smithay::utils::Point::default()
    ));
    assert!(layout.interactive_move_update(
        &window,
        smithay::utils::Point::from((1000., 0.)),
        output,
        smithay::utils::Point::default(),
    ));
    assert!(layout
        .workspaces()
        .all(|(_, _, workspace)| !workspace.has_window(&window)));
    assert!(layout.has_window(&window));

    let set_mode = |f: &mut Fixture, mode| {
        f.swayward().layout.with_windows_mut(|mapped, _| {
            if mapped.window == window {
                mapped.set_inhibit_idle_mode(mode);
            }
        });
    };
    set_mode(&mut f, InhibitIdleMode::Visible);
    assert!(!user_idle_inhibited(&mut f));
    set_mode(&mut f, InhibitIdleMode::Open);
    assert!(user_idle_inhibited(&mut f));
    set_mode(&mut f, InhibitIdleMode::None);
    assert!(!user_idle_inhibited(&mut f));
}
