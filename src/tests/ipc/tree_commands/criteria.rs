#[test]
fn criteria_split_commands_apply_to_every_matched_window() {
    for (command, expected_layout) in [
        ("split vertical", "splitv"),
        ("splitv", "splitv"),
        ("splith", "splith"),
        ("splitt", "splitv"),
    ] {
        let mut f = Fixture::new();
        f.add_output(1, (1920, 1080));
        let client = f.add_client();
        for app_id in ["matched-1", "other", "matched-2", "matched-3"] {
            let window = f.client(client).create_window();
            window.xdg_toplevel.set_app_id(app_id.into());
            window.commit();
            let surface = window.surface.clone();
            f.roundtrip(client);
            let window = f.client(client).window(&surface);
            window.attach_new_buffer();
            window.ack_last_and_commit();
            f.double_roundtrip(client);
        }

        let outcome =
            crate::command::execute(f.niri_state(), &format!("[app_id=matched-] {command}"));
        assert!(outcome[0].success, "{command}: {outcome:?}");

        let swayward = f.swayward();
        let tree = serde_json::to_value(describe_tree(
            &swayward.layout,
            &swayward.global_space,
            &swayward.marks_by_window,
            &swayward.marks_by_container,
        ))
        .unwrap();
        for app_id in ["matched-1", "matched-2", "matched-3"] {
            let parent = find_json_parent_of_app_id(&tree, app_id).unwrap();
            assert_eq!(parent["layout"], expected_layout, "{command}: {app_id}");
            assert_eq!(
                parent["nodes"].as_array().unwrap().len(),
                1,
                "{command}: {app_id}"
            );
        }
        let other_parent = find_json_parent_of_app_id(&tree, "other").unwrap();
        assert_eq!(other_parent["layout"], "splith", "{command}: non-match");
        assert_eq!(
            other_parent["nodes"].as_array().unwrap().len(),
            4,
            "{command}: non-match"
        );
    }
}

#[test]
fn split_none_flattens_only_a_singleton_parent_and_preserves_focus() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "first");
    map_test_window(&mut f, client, "second");
    let focused = f.swayward().layout.focus().unwrap().id();

    assert!(crate::command::execute(f.niri_state(), "split vertical")[0].success);
    let before = f
        .swayward()
        .layout
        .active_workspace()
        .unwrap()
        .ipc_tiling_tree();
    assert_eq!(before.nodes().len(), 4);

    let outcome = crate::command::execute(f.niri_state(), "split none");
    assert!(outcome[0].success, "{outcome:?}");
    {
        let workspace = f.swayward().layout.active_workspace().unwrap();
        assert_eq!(workspace.ipc_tiling_tree().nodes().len(), 3);
        workspace.verify_invariants(None);
    }
    assert_eq!(f.swayward().layout.focus().unwrap().id(), focused);

    let before = f
        .swayward()
        .layout
        .active_workspace()
        .unwrap()
        .ipc_tiling_tree();
    let outcome = crate::command::execute(f.niri_state(), "split none");
    assert_eq!(
        outcome,
        [swayward_ipc::CommandOutcome {
            success: false,
            error: Some("Can only flatten a child container with no siblings".into()),
            parse_error: Some(false),
        }]
    );
    let workspace = f.swayward().layout.active_workspace().unwrap();
    assert_eq!(workspace.ipc_tiling_tree(), before);
    workspace.verify_invariants(None);
}

/// diff-fam-v3-split-none: sway's `container_flatten` keeps climbing while each
/// ancestor has one child (sway/tree/container.c:526-538), so `split none`
/// under a stacked wrapper removes both the split and the stacked wrapper.
#[test]
fn split_none_flattens_every_singleton_ancestor() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "only");

    for command in ["layout stacking", "splith", "split none"] {
        let outcome = crate::command::execute(f.niri_state(), command);
        assert!(outcome[0].success, "{command}: {outcome:?}");
    }

    let swayward = f.swayward();
    let tree = serde_json::to_value(describe_tree(
        &swayward.layout,
        &swayward.global_space,
        &swayward.marks_by_window,
        &swayward.marks_by_container,
    ))
    .unwrap();
    let parent = find_json_parent_of_app_id(&tree, "only").unwrap();
    assert_eq!(parent["type"], "workspace");
    assert_eq!(parent["representation"], "H[only]");
    swayward
        .layout
        .active_workspace()
        .unwrap()
        .verify_invariants(None);
}

/// diff-fam-v3-split-none-floating-group: a view alone in a floating split
/// has a parent with one child, so sway's `container_flatten` replaces the
/// floating root with the view (sway/commands/split.c:35-50,
/// sway/tree/container.c:526-538,1471-1491), which floats on its own again in
/// the root's box.
#[test]
fn split_none_flattens_a_floating_group_root_into_its_view() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "only");

    for command in ["floating enable", "split toggle"] {
        let outcome = crate::command::execute(f.niri_state(), command);
        assert!(outcome[0].success, "{command}: {outcome:?}");
    }
    let tree_json = |f: &mut Fixture| {
        let swayward = f.swayward();
        serde_json::to_value(describe_tree(
            &swayward.layout,
            &swayward.global_space,
            &swayward.marks_by_window,
            &swayward.marks_by_container,
        ))
        .unwrap()
    };
    let tree = tree_json(&mut f);
    let group = find_json_parent_of_app_id(&tree, "only").unwrap();
    assert_eq!(group["type"], "floating_con");
    let group_rect = group["rect"].clone();

    let outcome = crate::command::execute(f.niri_state(), "split none");
    assert!(outcome[0].success, "{outcome:?}");

    let tree = tree_json(&mut f);
    let parent = find_json_parent_of_app_id(&tree, "only").unwrap();
    assert_eq!(parent["type"], "workspace");
    let view = &parent["floating_nodes"][0];
    assert_eq!(view["app_id"], "only");
    assert_eq!(view["type"], "floating_con");
    assert_eq!(view["focused"], true);
    assert_eq!(view["rect"]["x"], group_rect["x"]);
    let workspace = f.swayward().layout.active_workspace().unwrap();
    assert!(workspace.floating().tree_roots().next().is_none());
    workspace.verify_invariants(None);

    // The view is a floating root now, which sway refuses to flatten.
    let outcome = crate::command::execute(f.niri_state(), "split none");
    assert!(!outcome[0].success, "{outcome:?}");
}

#[test]
fn criteria_split_none_flattens_the_matched_singleton_parent() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "first");
    map_test_window(&mut f, client, "matched");
    let focused = f.swayward().layout.focus().unwrap().id();

    assert!(crate::command::execute(f.niri_state(), "split vertical")[0].success);
    let outcome = crate::command::execute(f.niri_state(), "[app_id=matched] split none");
    assert!(outcome[0].success, "{outcome:?}");
    let workspace = f.swayward().layout.active_workspace().unwrap();
    assert_eq!(workspace.ipc_tiling_tree().nodes().len(), 3);
    workspace.verify_invariants(None);
    assert_eq!(f.swayward().layout.focus().unwrap().id(), focused);
}

#[test]
fn criteria_split_command_applies_to_a_matched_split_container() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    for _ in 0..3 {
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }

    f.swayward().layout.nest_or_unnest_window_left(None);
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
    assert!(crate::command::execute(f.niri_state(), "mark split-target")[0].success);
    let outcome = crate::command::execute(f.niri_state(), "[con_mark=split-target] split vertical");
    assert!(outcome[0].success, "{outcome:?}");

    let swayward = f.swayward();
    let tree = serde_json::to_value(describe_tree(
        &swayward.layout,
        &swayward.global_space,
        &swayward.marks_by_window,
        &swayward.marks_by_container,
    ))
    .unwrap();
    let marked = find_json_node_with_mark(&tree, "split-target").unwrap();
    fn find_parent(value: &Value, id: i64) -> Option<&Value> {
        for key in ["nodes", "floating_nodes"] {
            let children = value[key].as_array()?;
            if children.iter().any(|child| child["id"] == id) {
                return Some(value);
            }
            if let Some(parent) = children.iter().find_map(|child| find_parent(child, id)) {
                return Some(parent);
            }
        }
        None
    }
    let parent = find_parent(&tree, marked["id"].as_i64().unwrap()).unwrap();
    assert_eq!(parent["layout"], "splitv");
    assert_eq!(parent["nodes"].as_array().unwrap().len(), 1);
}

#[test]
fn layout_default_without_previous_split_is_a_parse_error() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));

    let outcome = crate::command::execute(f.niri_state(), "layout default");
    assert!(!outcome[0].success);
    assert_eq!(outcome[0].parse_error, Some(true));
}

#[test]
fn criteria_layout_applies_to_every_matched_windows_container() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    for workspace in ["one", "two"] {
        assert!(
            crate::command::execute(f.niri_state(), &format!("workspace {workspace}"))[0].success
        );
        for app_id in ["matched-layout", "other"] {
            let window = f.client(client).create_window();
            window.xdg_toplevel.set_app_id(app_id.into());
            window.commit();
            let surface = window.surface.clone();
            f.roundtrip(client);
            let window = f.client(client).window(&surface);
            window.attach_new_buffer();
            window.ack_last_and_commit();
            f.double_roundtrip(client);
        }
    }

    // Each matched view is the handler container, so sway keeps each
    // workspace's layout and wraps its children in a container with the new
    // layout (sway/commands/layout.c:134-149,178-183). The fresh wrapper has
    // no previous split, so `layout default` is invalid syntax
    // (sway/commands/layout.c:106-108,165-167).
    for (command, wrapper_layout, success) in [
        ("layout tabbed", TreeLayout::Tabbed, true),
        ("layout default", TreeLayout::Tabbed, false),
        ("layout toggle all", TreeLayout::SplitH, true),
    ] {
        let outcome = crate::command::execute(
            f.niri_state(),
            &format!("[app_id=matched-layout] {command}"),
        );
        assert_eq!(outcome[0].success, success, "{command}: {outcome:?}");
        for workspace in ["one", "two"] {
            let tree = f
                .swayward()
                .layout
                .workspaces()
                .find(|(_, _, candidate)| candidate.sway_name().as_deref() == Some(workspace))
                .unwrap()
                .2
                .ipc_tiling_tree();
            let IpcNode::Split {
                layout, children, ..
            } = tree
            else {
                panic!("{command}: {workspace}: workspace is not a split");
            };
            assert_eq!(layout, TreeLayout::SplitH, "{command}: {workspace}");
            let [IpcNode::Split { layout, .. }] = children.as_slice() else {
                panic!("{command}: {workspace}: expected one wrapper");
            };
            assert_eq!(*layout, wrapper_layout, "{command}: {workspace}");
        }
    }
}

#[test]
fn criteria_fullscreen_applies_to_every_matched_split_and_its_descendants() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let mut windows = Vec::new();
    for workspace in ["one", "two"] {
        assert!(
            crate::command::execute(f.niri_state(), &format!("workspace {workspace}"))[0].success
        );
        for app_id in ["outside", "inside-1", "inside-2"] {
            map_test_window(&mut f, client, app_id);
            windows.push((
                workspace,
                app_id,
                f.swayward().layout.focus().unwrap().window.clone(),
            ));
        }
        f.swayward().layout.nest_or_unnest_window_left(None);
        assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
        assert!(
            crate::command::execute(
                f.niri_state(),
                &format!("mark fullscreen-group-{workspace}")
            )[0]
            .success
        );
    }

    let outcome = crate::command::execute(
        f.niri_state(),
        "[con_mark=fullscreen-group-] fullscreen enable",
    );
    assert!(outcome[0].success, "{outcome:?}");
    for (workspace, app_id, window) in &windows {
        assert_eq!(
            f.swayward().layout.fullscreen_mode(window),
            (*app_id != "outside").then_some(crate::layout::tiling_tree::FullscreenMode::Workspace),
            "{workspace}: {app_id}"
        );
    }

    let outcome = crate::command::execute(
        f.niri_state(),
        "[con_mark=fullscreen-group-] fullscreen disable",
    );
    assert!(outcome[0].success, "{outcome:?}");
    for (workspace, app_id, window) in windows {
        assert_eq!(
            f.swayward().layout.fullscreen_mode(&window),
            None,
            "{workspace}: {app_id}"
        );
    }
}

#[test]
fn criteria_kill_closes_every_descendant_of_every_matched_split() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let mut surfaces = Vec::new();
    for workspace in ["one", "two"] {
        assert!(
            crate::command::execute(f.niri_state(), &format!("workspace {workspace}"))[0].success
        );
        for app_id in ["outside", "inside-1", "inside-2"] {
            let window = f.client(client).create_window();
            window.xdg_toplevel.set_app_id(app_id.into());
            window.commit();
            let surface = window.surface.clone();
            f.roundtrip(client);
            let window = f.client(client).window(&surface);
            window.attach_new_buffer();
            window.ack_last_and_commit();
            f.double_roundtrip(client);
            surfaces.push((app_id, surface));
        }
        f.swayward().layout.nest_or_unnest_window_left(None);
        assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
        assert!(
            crate::command::execute(f.niri_state(), &format!("mark kill-group-{workspace}"))[0]
                .success
        );
    }

    let outcome = crate::command::execute(f.niri_state(), "[con_mark=kill-group-] kill");
    assert!(outcome[0].success, "{outcome:?}");
    f.double_roundtrip(client);
    for (app_id, surface) in surfaces {
        assert_eq!(
            f.client(client).window(&surface).close_requested,
            app_id != "outside",
            "{app_id}"
        );
    }
}

#[test]
fn criteria_kill_closes_every_descendant_of_a_hidden_scratchpad_split() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let mut surfaces = Vec::new();
    for _ in 0..3 {
        surfaces.push(windows::map_window(&mut f, client, Default::default()));
    }
    f.swayward().layout.nest_or_unnest_window_left(None);
    for command in ["focus parent", "mark grp", "move scratchpad"] {
        let reply = crate::command::execute(f.niri_state(), command);
        assert!(reply[0].success, "{command}: {reply:?}");
    }

    let reply = crate::command::execute(f.niri_state(), "[con_mark=grp] kill");
    assert!(reply[0].success, "{reply:?}");
    f.double_roundtrip(client);
    let closed = surfaces
        .iter()
        .map(|surface| f.client(client).window(surface).close_requested)
        .collect::<Vec<_>>();
    assert_eq!(closed, [false, true, true]);
}

#[test]
fn criteria_comma_kill_follows_a_split_moved_to_another_workspace() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let mut surfaces = Vec::new();
    for _ in 0..3 {
        surfaces.push(windows::map_window(&mut f, client, Default::default()));
    }
    f.swayward().layout.nest_or_unnest_window_left(None);
    for command in ["focus parent", "mark grp"] {
        let reply = crate::command::execute(f.niri_state(), command);
        assert!(reply[0].success, "{command}: {reply:?}");
    }

    // An empty destination can reuse its existing root for the incoming split.
    let reply = crate::command::execute(
        f.niri_state(),
        "[con_mark=grp] move container to workspace two, kill",
    );
    assert_eq!(reply.len(), 2, "{reply:?}");
    assert!(reply.iter().all(|outcome| outcome.success), "{reply:?}");
    f.double_roundtrip(client);
    let closed = surfaces
        .iter()
        .map(|surface| f.client(client).window(surface).close_requested)
        .collect::<Vec<_>>();
    assert_eq!(closed, [false, true, true]);
}

#[test]
fn kill_closes_every_descendant_of_the_focused_split() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let mut surfaces = Vec::new();
    for _ in 0..3 {
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
        surfaces.push(surface);
    }
    f.swayward().layout.nest_or_unnest_window_left(None);
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);

    let outcome = crate::command::execute(f.niri_state(), "kill");
    assert!(outcome[0].success, "{outcome:?}");
    f.double_roundtrip(client);
    assert!(!f.client(client).window(&surfaces[0]).close_requested);
    assert!(f.client(client).window(&surfaces[1]).close_requested);
    assert!(f.client(client).window(&surfaces[2]).close_requested);
}

/// Oracle: kill_floating_group. `kill` closes every view in the container,
/// a floating group or a split inside one included (`cmd_kill`,
/// sway/commands/kill.c:15-31). Random seed 314 step 19.
#[test]
fn kill_closes_every_window_of_a_floating_group_split() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let mut surfaces = Vec::new();
    let mut map = |f: &mut Fixture| {
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
        surfaces.push(surface);
    };
    map(&mut f);
    map(&mut f);
    assert!(crate::command::execute(f.niri_state(), "splitv")[0].success);
    map(&mut f);
    for command in [
        "focus parent",
        "focus parent",
        "floating toggle",
        "focus child",
        "focus child",
        "focus parent",
    ] {
        let reply = crate::command::execute(f.niri_state(), command);
        assert!(reply[0].success, "{command}: {reply:?}");
    }

    let outcome = crate::command::execute(f.niri_state(), "kill");
    assert!(outcome[0].success, "{outcome:?}");
    f.double_roundtrip(client);
    let closed = surfaces
        .iter()
        .map(|surface| f.client(client).window(surface).close_requested)
        .collect::<Vec<_>>();
    assert_eq!(closed, [false, true, true], "the inner split closes");
}

/// Oracle: opacity_floating_group. `opacity` on a floating group root
/// succeeds like on a tiled split (`cmd_opacity`,
/// sway/commands/opacity.c:15-44).
#[test]
fn opacity_applies_to_a_floating_group() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    for _ in 0..2 {
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }
    for command in ["focus parent", "floating toggle"] {
        let reply = crate::command::execute(f.niri_state(), command);
        assert!(reply[0].success, "{command}: {reply:?}");
    }

    let outcome = crate::command::execute(f.niri_state(), "opacity 0.5");
    assert!(outcome[0].success, "{outcome:?}");
    let opacities = f
        .swayward()
        .layout
        .windows()
        .map(|(_, mapped)| mapped.command_opacity())
        .collect::<Vec<_>>();
    assert_eq!(opacities, [0.5, 0.5]);
}

fn run_split_mark_command(f: &mut Fixture, command: &str) {
    let outcomes = crate::command::execute(f.niri_state(), command);
    assert!(
        outcomes.iter().all(|outcome| outcome.success),
        "{command}: {outcomes:?}"
    );
}

fn map_marked_split(
    f: &mut Fixture,
    client: super::client::ClientId,
) -> [wayland_client::protocol::wl_surface::WlSurface; 2] {
    let spec = || windows::WindowSpec {
        app_id: Some("split-child"),
        ..Default::default()
    };
    let first = windows::map_window(f, client, spec());
    run_split_mark_command(f, "splitv");
    let second = windows::map_window(f, client, spec());
    run_split_mark_command(f, "focus parent; mark split");
    [first, second]
}

fn assert_split_mark_released(destroy: bool) {
    let (mut f, socket) = ipc_fixture();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "anchor");
    run_split_mark_command(&mut f, "mark anchor");
    let children = map_marked_split(&mut f, client);
    let mut stream = UnixStream::connect(socket).unwrap();
    assert_eq!(
        query_ipc(&mut f, &mut stream, MessageType::GetMarks),
        serde_json::json!(["anchor", "split"]),
    );
    assert_eq!(f.swayward().marks_by_container.len(), 1);

    for surface in children {
        let window = f.client(client).window(&surface);
        if destroy {
            window.destroy_role();
        } else {
            window.attach_null();
            window.commit();
        }
        f.double_roundtrip(client);
    }
    assert_eq!(f.swayward().layout.windows().count(), 1);
    assert_eq!(
        query_ipc(&mut f, &mut stream, MessageType::GetMarks),
        serde_json::json!(["anchor"]),
    );
    assert_eq!(
        f.swayward().marks_by_container.len(),
        0,
        "retired split marks"
    );
}

#[test]
fn split_mark_is_released_on_null_buffer_unmap() {
    assert_split_mark_released(false);
}

#[test]
fn split_mark_is_released_on_direct_toplevel_destroy() {
    assert_split_mark_released(true);
}

#[test]
fn split_mark_is_released_when_commands_move_all_children_out() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "anchor");
    map_marked_split(&mut f, client);
    assert_eq!(f.swayward().marks_by_container.len(), 1);

    run_split_mark_command(
        &mut f,
        "[app_id=^split-child$] move container to workspace moved",
    );
    assert_eq!(f.swayward().layout.windows().count(), 3);
    assert!(f.swayward().marks_by_container.is_empty());
}

#[test]
fn split_mark_survives_hiding_and_showing_the_scratchpad_group() {
    let (mut f, socket) = ipc_fixture();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "anchor");
    map_marked_split(&mut f, client);
    let mut stream = UnixStream::connect(socket).unwrap();

    // Separate dispatches: the split must survive pruning while it is hidden.
    run_split_mark_command(&mut f, "[con_mark=^split$] move scratchpad");
    let tree = query_ipc(&mut f, &mut stream, MessageType::GetTree);
    let scratchpad = &tree["nodes"][0]["nodes"][0];
    assert_eq!(scratchpad["name"], "__i3_scratch");
    assert!(find_json_node_with_mark(scratchpad, "split").is_some());

    run_split_mark_command(&mut f, "[con_mark=^split$] scratchpad show");
    let tree = query_ipc(&mut f, &mut stream, MessageType::GetTree);
    let shown = find_json_node_with_mark(&tree["nodes"][1], "split").unwrap();
    assert_eq!(shown["type"], "floating_con");
    assert_eq!(shown["nodes"].as_array().unwrap().len(), 2);
}

#[test]
fn split_mark_survives_workspace_move_and_layer_changes() {
    let (mut f, socket) = ipc_fixture();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "anchor");
    run_split_mark_command(&mut f, "workspace moved");
    map_test_window(&mut f, client, "destination-anchor");
    run_split_mark_command(&mut f, "workspace back_and_forth");
    map_marked_split(&mut f, client);
    let mut stream = UnixStream::connect(socket).unwrap();

    for (command, expected_type) in [
        ("move container to workspace moved", "con"),
        ("floating enable", "floating_con"),
        ("floating disable", "con"),
    ] {
        run_split_mark_command(&mut f, &format!("[con_mark=^split$] {command}"));
        let tree = query_ipc(&mut f, &mut stream, MessageType::GetTree);
        let moved = tree["nodes"][1]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["name"] == "moved")
            .unwrap();
        let split = find_json_node_with_mark(moved, "split")
            .unwrap_or_else(|| panic!("{command} lost the split mark: {moved}"));
        assert_eq!(split["type"], expected_type, "{command}");
        assert_eq!(split["nodes"].as_array().unwrap().len(), 2, "{command}");
    }
}

#[test]
fn removing_the_last_window_mark_drops_its_index_entry() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "marked-view");
    for command in [
        "[app_id=^marked-view$] unmark removable",
        "unmark removable",
        "mark --add --toggle removable",
    ] {
        run_split_mark_command(&mut f, "mark removable");
        assert_eq!(f.swayward().marks_by_window.len(), 1);
        run_split_mark_command(&mut f, command);
        assert!(f.swayward().marks_by_window.is_empty(), "{command}");
    }
}

#[test]
fn container_mark_survives_singleton_flattening() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    for _ in 0..2 {
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }

    assert!(crate::command::execute(f.niri_state(), "split v")[0].success);
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
    assert!(crate::command::execute(f.niri_state(), "mark survivor")[0].success);
    assert!(crate::command::execute(f.niri_state(), "focus child")[0].success);
    assert!(crate::command::execute(f.niri_state(), "split h")[0].success);
    assert!(crate::command::execute(f.niri_state(), "layout toggle split")[0].success);

    let outcome = crate::command::execute(f.niri_state(), "[con_mark=survivor] focus");
    assert!(outcome[0].success, "{outcome:?}");
}

#[test]
fn view_criteria_exclude_splits_but_container_criteria_include_them() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    for app_id in ["first", "second", "third"] {
        let window = f.client(client).create_window();
        window.xdg_toplevel.set_app_id(app_id.into());
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }

    f.swayward().layout.nest_or_unnest_window_left(None);
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
    assert!(crate::command::execute(f.niri_state(), "mark split")[0].success);
    let swayward = f.swayward();
    let tree = serde_json::to_value(describe_tree(
        &swayward.layout,
        &swayward.global_space,
        &swayward.marks_by_window,
        &swayward.marks_by_container,
    ))
    .unwrap();
    let split_id = find_json_node_with_mark(&tree, "split").unwrap()["id"]
        .as_i64()
        .unwrap();

    let outcome = crate::command::execute(f.niri_state(), "[con_mark=split] layout tabbed");
    assert!(outcome[0].success, "{outcome:?}");
    assert_eq!(outcome[0].error, None);
    let outcome = crate::command::execute(
        f.niri_state(),
        &format!("[con_id={split_id}] layout stacking"),
    );
    assert!(outcome[0].success, "{outcome:?}");
    assert_eq!(outcome[0].error, None);

    let outcome = crate::command::execute(f.niri_state(), "[all] kill");
    assert!(outcome[0].success, "{outcome:?}");
    assert_eq!(outcome[0].error, None);
}

#[test]
fn mark_on_empty_workspace_fails_without_removing_existing_mark() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let window = f.client(client).create_window();
    window.commit();
    let surface = window.surface.clone();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    assert!(crate::command::execute(f.niri_state(), "mark keepme")[0].success);
    assert!(crate::command::execute(f.niri_state(), "workspace 2")[0].success);
    let outcome = crate::command::execute(f.niri_state(), "mark keepme");
    assert!(!outcome[0].success, "{outcome:?}");
    assert_eq!(
        outcome[0].error.as_deref(),
        Some("Only containers can have marks")
    );
    assert_eq!(
        f.swayward().marks_by_window.values().next().unwrap(),
        &["keepme".to_owned()]
    );
}

#[test]
fn focused_leaf_con_id_matches_get_tree_and_focused_criteria() {
    let (mut f, _) = ipc_fixture();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let window = f.client(client).create_window();
    window.xdg_toplevel.set_app_id("focused-leaf".into());
    window.commit();
    let surface = window.surface.clone();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    let tree = get_tree(&mut f);
    let focused_id = find_json_node(&tree, "con", true).unwrap()["id"]
        .as_i64()
        .unwrap();

    for (criterion, mark) in [
        (format!(r#"con_id={focused_id}"#), "numeric"),
        ("con_id=__focused__".to_owned(), "focused"),
    ] {
        let result = crate::command::execute(
            f.niri_state(),
            &format!(r#"[{criterion} app_id="focused-leaf"] mark {mark}"#),
        );
        assert!(result[0].success, "{criterion}: {result:?}");
    }
    let focused = f.swayward().layout.focus().unwrap().id();
    assert_eq!(
        f.swayward().marks_by_window.get(&focused).unwrap(),
        &["focused".to_owned()]
    );

    crate::command::execute(f.niri_state(), &format!(r#"[id={focused_id}] mark x11-id"#));
    assert_eq!(
        f.swayward().marks_by_window.get(&focused).unwrap(),
        &["focused".to_owned()],
        "a native Wayland view must not expose its con_id as an X11 window id"
    );

    let result = crate::command::execute(f.niri_state(), "[con_id=not-a-number] nop");
    assert_eq!(result[0].parse_error, Some(true));
    assert_eq!(
        result[0].error.as_deref(),
        Some("The value for 'con_id' should be '__focused__' or numeric")
    );
}

#[test]
fn swap_con_id_and_mark_preserve_focus_and_reject_invalid_targets() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let mut ids = Vec::new();
    for name in ["first", "second", "third"] {
        let window = f.client(client).create_window();
        window.xdg_toplevel.set_app_id(name.into());
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
        ids.push(f.swayward().layout.focus().unwrap().id());
    }
    assert!(
        crate::command::execute(
            f.niri_state(),
            &format!("[con_id={}] focus", crate::ipc::tree::window_id(ids[0]))
        )[0]
        .success
    );
    assert!(crate::command::execute(f.niri_state(), "mark target")[0].success);
    assert!(
        crate::command::execute(
            f.niri_state(),
            &format!("[con_id={}] focus", crate::ipc::tree::window_id(ids[2]))
        )[0]
        .success
    );
    let focused = f.swayward().layout.focus().unwrap().id();

    assert!(
        crate::command::execute(
            f.niri_state(),
            &format!(
                "swap container with con_id {}",
                crate::ipc::tree::window_id(ids[1])
            )
        )[0]
        .success
    );
    assert_eq!(f.swayward().layout.focus().unwrap().id(), focused);
    assert!(crate::command::execute(f.niri_state(), "swap container with mark target")[0].success);
    assert_eq!(f.swayward().layout.focus().unwrap().id(), focused);

    let x11_id = crate::ipc::tree::window_id(ids[0]);
    let unsupported_id =
        crate::command::execute(f.niri_state(), &format!("swap container with id {x11_id}"));
    assert_eq!(unsupported_id[0].parse_error, Some(true));
    assert_eq!(
        unsupported_id[0].error.as_deref(),
        Some("swap container with id is unsupported because X11 window IDs are unavailable")
    );

    assert!(crate::command::execute(f.niri_state(), "split vertical")[0].success);
    let fourth = f.client(client).create_window();
    fourth.xdg_toplevel.set_app_id("fourth".into());
    fourth.commit();
    let surface = fourth.surface.clone();
    f.roundtrip(client);
    let fourth = f.client(client).window(&surface);
    fourth.attach_new_buffer();
    fourth.ack_last_and_commit();
    f.double_roundtrip(client);
    let fourth = f.swayward().layout.focus().unwrap().id();
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
    let parent = f
        .swayward()
        .layout
        .active_workspace()
        .unwrap()
        .focused_container_node()
        .unwrap();
    let child = crate::ipc::tree::window_id(fourth);
    let result = crate::command::execute(
        f.niri_state(),
        &format!("swap container with con_id {child}"),
    );
    assert_eq!(
        result[0].error.as_deref(),
        Some("Cannot swap ancestor and descendant")
    );
    assert_eq!(
        f.swayward()
            .layout
            .active_workspace()
            .unwrap()
            .focused_container_node(),
        Some(parent)
    );

    assert!(crate::command::execute(f.niri_state(), "focus child")[0].success);
    let self_id = crate::ipc::tree::window_id(f.swayward().layout.focus().unwrap().id());
    for (command, expected) in [
        (
            "swap container with con_id 999",
            "Failed to find con_id '999'",
        ),
        (
            &format!("swap container with con_id {self_id}"),
            "Cannot swap a container with itself",
        ),
    ] {
        let result = crate::command::execute(f.niri_state(), command);
        assert_eq!(result[0].error.as_deref(), Some(expected));
    }
}

#[test]
fn map_time_marks_remain_globally_unique() {
    let mut config = swayward_config::Config::default();
    for app_id in ["first", "second"] {
        config.window_rules.push(swayward_config::WindowRule {
            matches: vec![swayward_config::window_rule::Match {
                app_id: Some(format!("^{app_id}$").parse().unwrap()),
                ..Default::default()
            }],
            sway_for_window_commands: vec![swayward_config::SwayForWindowCommand(
                "mark --add shared".into(),
            )],
            ..Default::default()
        });
    }
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    for app_id in ["first", "second"] {
        let window = f.client(client).create_window();
        window.xdg_toplevel.set_app_id(app_id.into());
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }

    assert_eq!(
        f.swayward()
            .marks_by_window
            .values()
            .filter(|marks| marks.iter().any(|mark| mark == "shared"))
            .count(),
        1
    );
}

#[test]
fn marks_are_globally_unique_across_windows_and_containers() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    for _ in 0..2 {
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }

    assert!(crate::command::execute(f.niri_state(), "layout tabbed")[0].success);
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
    assert!(crate::command::execute(f.niri_state(), "mark keep")[0].success);
    assert!(crate::command::execute(f.niri_state(), "mark --add unique")[0].success);
    assert!(crate::command::execute(f.niri_state(), "workspace second")[0].success);
    for _ in 0..2 {
        let window = f.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
    }
    assert!(crate::command::execute(f.niri_state(), "layout tabbed")[0].success);
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
    assert!(crate::command::execute(f.niri_state(), "mark --toggle unique")[0].success);

    fn mark_count(state: &crate::swayward::State, expected: &str) -> usize {
        state
            .swayward
            .marks_by_window
            .values()
            .chain(state.swayward.marks_by_container.values())
            .flatten()
            .filter(|mark| mark.as_str() == expected)
            .count()
    }
    assert_eq!(mark_count(f.niri_state(), "unique"), 1);
    assert_eq!(mark_count(f.niri_state(), "keep"), 1);

    assert!(crate::command::execute(f.niri_state(), "mark --toggle unique")[0].success);
    assert_eq!(mark_count(f.niri_state(), "unique"), 0);
    assert_eq!(mark_count(f.niri_state(), "keep"), 1);

    assert!(crate::command::execute(f.niri_state(), "mark unique")[0].success);
    assert!(crate::command::execute(f.niri_state(), "focus child")[0].success);
    assert!(crate::command::execute(f.niri_state(), "mark unique")[0].success);
    assert_eq!(mark_count(f.niri_state(), "unique"), 1);
    assert!(f
        .swayward()
        .marks_by_container
        .values()
        .all(|marks| !marks.iter().any(|mark| mark == "unique")));

    assert!(crate::command::execute(f.niri_state(), "workspace empty")[0].success);
    let outcome = crate::command::execute(f.niri_state(), "mark unique");
    assert!(!outcome[0].success, "{outcome:?}");
    assert_eq!(mark_count(f.niri_state(), "unique"), 1);
}

/// Criteria walk resident floating-group leaves through the group's IPC
/// snapshot. Run app_id criteria at every step of a group's lifecycle: while
/// it floats, while it is hidden in the scratchpad, after it is shown, and as
/// its leaves unmap one by one. None of these may panic the compositor.
#[test]
fn criteria_over_floating_group_leaves_survive_group_lifecycle() {
    let mut f = Fixture::new();
    f.add_output(1, (800, 600));
    let client = f.add_client();
    let mut surfaces = Vec::new();
    for _ in 0..3 {
        let window = f.client(client).create_window();
        window.xdg_toplevel.set_app_id("grouped".into());
        window.commit();
        let surface = window.surface.clone();
        f.roundtrip(client);
        let window = f.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        f.double_roundtrip(client);
        surfaces.push(surface);
    }
    f.swayward().layout.nest_or_unnest_window_left(None);
    assert!(crate::command::execute(f.niri_state(), "focus parent")[0].success);
    assert!(crate::command::execute(f.niri_state(), "floating enable")[0].success);

    let matched = |f: &mut Fixture| {
        let outcome = crate::command::execute(f.niri_state(), "[app_id=^grouped$] nop");
        let remaining = f.swayward().layout.windows().count();
        assert_eq!(
            outcome[0].success,
            remaining > 0,
            "{remaining}: {outcome:?}"
        );
    };
    matched(&mut f);
    assert!(crate::command::execute(f.niri_state(), "move scratchpad")[0].success);
    matched(&mut f);
    assert!(crate::command::execute(f.niri_state(), "scratchpad show")[0].success);
    matched(&mut f);
    for surface in surfaces {
        let window = f.client(client).window(&surface);
        window.attach_null();
        window.commit();
        f.double_roundtrip(client);
        matched(&mut f);
    }
}

/// Oracle: state/criteria_order_split_before_child and
/// state/criteria_order_scratchpad_last. Plain `mark n` moves the mark to
/// each match in turn, so the target left holding it is the last in match
/// order. Sway walks parents before children, outputs before the hidden
/// scratchpad (`sway/sway/criteria.c:500-512`,
/// `sway/sway/tree/root.c:246-261`).
#[test]
fn criteria_commands_apply_to_matches_in_sways_walk_order() {
    fn marks_of<'a>(tree: &'a Value, app_id: Option<&str>) -> Vec<&'a Value> {
        let mut found = Vec::new();
        fn walk<'a>(node: &'a Value, app_id: Option<&str>, found: &mut Vec<&'a Value>) {
            let is_split = node["type"] == "con" && node["app_id"].is_null();
            if app_id.map_or(is_split, |app_id| node["app_id"] == app_id) {
                found.push(&node["marks"]);
            }
            for key in ["nodes", "floating_nodes"] {
                for child in node[key].as_array().into_iter().flatten() {
                    walk(child, app_id, found);
                }
            }
        }
        walk(tree, app_id, &mut found);
        found
    }
    let ipc_tree = |f: &mut Fixture| {
        let swayward = f.swayward();
        serde_json::to_value(describe_tree(
            &swayward.layout,
            &swayward.global_space,
            &swayward.marks_by_window,
            &swayward.marks_by_container,
        ))
        .unwrap()
    };
    let run = |f: &mut Fixture, command: &str| {
        let outcome = crate::command::execute(f.niri_state(), command);
        assert!(outcome.iter().all(|o| o.success), "{command}: {outcome:?}");
    };

    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "fixture-1");
    run(&mut f, "splitv");
    map_test_window(&mut f, client, "fixture-2");
    run(&mut f, "splith");
    map_test_window(&mut f, client, "fixture-3");
    run(&mut f, "mark m-child");
    run(&mut f, "focus parent");
    run(&mut f, "mark m-parent");
    run(&mut f, "[con_mark=\"^m-\"] mark n");
    let tree = ipc_tree(&mut f);
    assert_eq!(
        marks_of(&tree, Some("fixture-3")),
        [&serde_json::json!(["n"])]
    );
    assert_eq!(marks_of(&tree, None), [&serde_json::json!([])]);

    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_test_window(&mut f, client, "fixture-1");
    run(&mut f, "mark m-a");
    run(&mut f, "move scratchpad");
    map_test_window(&mut f, client, "fixture-2");
    run(&mut f, "mark m-b");
    run(&mut f, "[con_mark=\"^m-\"] mark n");
    let tree = ipc_tree(&mut f);
    assert_eq!(
        marks_of(&tree, Some("fixture-1")),
        [&serde_json::json!(["n"])]
    );
    assert_eq!(marks_of(&tree, Some("fixture-2")), [&serde_json::json!([])]);
}

/// Map one window per app id and return their surfaces in order.
fn map_apps(
    f: &mut Fixture,
    client: super::client::ClientId,
    app_ids: &[&str],
) -> Vec<wayland_client::protocol::wl_surface::WlSurface> {
    app_ids
        .iter()
        .map(|app_id| {
            let window = f.client(client).create_window();
            window.xdg_toplevel.set_app_id((*app_id).into());
            window.commit();
            let surface = window.surface.clone();
            f.roundtrip(client);
            let window = f.client(client).window(&surface);
            window.attach_new_buffer();
            window.ack_last_and_commit();
            f.double_roundtrip(client);
            surface
        })
        .collect()
}

/// Sway resolves a criteria block when it reads it (`sway/sway/commands.c:236-254`), so a
/// command that fails to parse right after the block leaves the rest of the list on the new
/// block's matches, not on the previous block's.
#[test]
fn a_rejected_command_does_not_leave_the_list_on_the_previous_criteria() {
    for (command, killed) in [
        ("[app_id=a] nop; [app_id=b] split bogus, kill", "b"),
        // Within one block the matches are kept across a rejection.
        ("[app_id=a] mark was-a, split bogus, kill", "a"),
        ("[con_mark=seed] unmark seed, split bogus, kill", "a"),
    ] {
        let mut f = Fixture::new();
        f.add_output(1, (1920, 1080));
        let client = f.add_client();
        let surfaces = map_apps(&mut f, client, &["a", "b", "c"]);
        assert!(crate::command::execute(f.niri_state(), "[app_id=a] mark seed")[0].success);

        let outcome = crate::command::execute(f.niri_state(), command);
        assert_eq!(
            outcome
                .iter()
                .map(|reply| reply.success)
                .collect::<Vec<_>>(),
            [true, false, true],
            "{command}: {outcome:?}"
        );
        f.double_roundtrip(client);
        for (app_id, surface) in ["a", "b", "c"].into_iter().zip(&surfaces) {
            assert_eq!(
                f.client(client).window(surface).close_requested,
                app_id == killed,
                "{command}: {app_id}"
            );
        }
    }
}

/// Fixtures whose rule `command` is stored in the config or added at run time.
fn for_window_fixtures(command: &str) -> [Fixture; 2] {
    let config = swayward_config::Config::parse_mem(&format!(
        r##"window-rule {{
            match app-id="^ruled$"
            sway-for-window-command r#"{command}"#
        }}"##
    ))
    .unwrap();
    let mut configured = Fixture::with_config(config);
    configured.add_output(1, (1920, 1080));
    let mut runtime = Fixture::new();
    runtime.add_output(1, (1920, 1080));
    // A variable's separators do not end the command that uses it, so it is
    // how a run-time rule gets a list.
    let outcome = crate::command::execute(
        runtime.niri_state(),
        &format!("set $rule '{command}'; for_window [app_id=ruled] $rule"),
    );
    assert_eq!(outcome.len(), 2, "{outcome:?}");
    assert!(outcome.iter().all(|reply| reply.success), "{outcome:?}");
    [configured, runtime]
}

/// Sway runs a rule with the matched view as every command's container
/// (`view_execute_criteria`, sway/tree/view.c:581), so what follows a `;`
/// acts on it even after the rule sent it away from focus.
#[test]
fn for_window_commands_after_a_semicolon_target_the_matched_window() {
    for mut f in for_window_fixtures("move container to workspace 2; mark ruled; floating enable") {
        let client = f.add_client();
        map_apps(&mut f, client, &["bystander", "ruled"]);

        let tree = tree_json(&mut f);
        let ruled = find_json_node_with_app_id(&tree, "ruled").unwrap();
        assert_eq!(ruled["marks"], serde_json::json!(["ruled"]), "{ruled}");
        assert_eq!(ruled["type"], "floating_con", "{ruled}");
        let bystander = find_json_node_with_app_id(&tree, "bystander").unwrap();
        assert_eq!(bystander["marks"], serde_json::json!([]), "{bystander}");
        assert_eq!(bystander["type"], "con", "{bystander}");
        assert_eq!(bystander["focused"], true, "{bystander}");
    }
}

/// Commands that read no container still run from a rule, wherever they stand
/// in it, and a command with its own criteria keeps them.
#[test]
fn for_window_runs_commands_that_take_no_container() {
    for (name, command) in [
        ("after", "floating enable; exec touch PATH; workspace 7"),
        ("first", "exec touch PATH; floating enable; workspace 7"),
        ("comma", "floating enable, exec touch PATH, workspace 7"),
    ] {
        let scratch = ScratchDir::new(&format!("for-window-exec-{name}"));
        for (index, mut f) in
            for_window_fixtures(&command.replace("PATH", scratch.join("done").to_str().unwrap()))
                .into_iter()
                .enumerate()
        {
            let output = scratch.join("done");
            let _ = std::fs::remove_file(&output);
            let client = f.add_client();
            map_apps(&mut f, client, &["ruled"]);

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !output.exists() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "{command} ({index}): exec did not run"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let tree = tree_json(&mut f);
            let ruled = find_json_node_with_app_id(&tree, "ruled").unwrap();
            assert_eq!(ruled["type"], "floating_con", "{command}: {ruled}");
            assert_eq!(
                f.swayward().layout.active_workspace().unwrap().sway_name(),
                Some("7".to_owned()),
                "{command}"
            );
        }
    }

    for mut f in for_window_fixtures("nop; [app_id=bystander] mark other; mark own") {
        let client = f.add_client();
        map_apps(&mut f, client, &["bystander", "ruled"]);
        let tree = tree_json(&mut f);
        for (app_id, mark) in [("bystander", "other"), ("ruled", "own")] {
            let node = find_json_node_with_app_id(&tree, app_id).unwrap();
            assert_eq!(node["marks"], serde_json::json!([mark]), "{node}");
        }
    }
}

/// `fullscreen` acts on a floating container like on a tiled one
/// (sway/commands/fullscreen.c:22-55), so a rule can float a view and then
/// make it fullscreen.
#[test]
fn for_window_can_float_a_view_and_make_it_fullscreen() {
    for command in [
        "floating enable, fullscreen enable",
        "floating enable; fullscreen enable",
        "floating enable, fullscreen toggle",
    ] {
        for mut f in for_window_fixtures(command) {
            let client = f.add_client();
            map_apps(&mut f, client, &["bystander", "ruled"]);
            f.double_roundtrip(client);

            let tree = tree_json(&mut f);
            let ruled = find_json_node_with_app_id(&tree, "ruled").unwrap();
            assert_eq!(ruled["fullscreen_mode"], 1, "{command}: {ruled}");
            assert_eq!(ruled["type"], "floating_con", "{command}: {ruled}");
            assert_eq!(ruled["focused"], true, "{command}: {ruled}");

            for reply in
                crate::command::execute(f.niri_state(), "[app_id=ruled] fullscreen disable")
            {
                assert!(reply.success, "{command}: {reply:?}");
            }
            let tree = tree_json(&mut f);
            let ruled = find_json_node_with_app_id(&tree, "ruled").unwrap();
            assert_eq!(ruled["fullscreen_mode"], 0, "{command}: {ruled}");
            assert_eq!(ruled["type"], "floating_con", "{command}: {ruled}");
            f.swayward().layout.verify_invariants();
        }
    }
}

/// `container_set_fullscreen` returns at once when the container already has
/// the mode, before it touches focus (sway/tree/container.c:1313-1317).
#[test]
fn criteria_fullscreen_disable_on_a_plain_floater_leaves_focus_alone() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_apps(&mut f, client, &["floater"]);
    assert!(crate::command::execute(f.niri_state(), "floating enable")[0].success);
    map_apps(&mut f, client, &["other"]);
    assert!(crate::command::execute(f.niri_state(), "floating enable")[0].success);
    map_apps(&mut f, client, &["tiled"]);
    let before = tree_json(&mut f);
    assert_eq!(
        find_json_node_with_app_id(&before, "tiled").unwrap()["focused"],
        true
    );

    let outcome = crate::command::execute(f.niri_state(), "[app_id=floater] fullscreen disable");
    assert!(outcome[0].success, "{outcome:?}");
    assert_eq!(tree_json(&mut f), before);

    // Taking fullscreen does focus it (`container_fullscreen_workspace`,
    // sway/tree/container.c:1214-1222).
    let outcome = crate::command::execute(f.niri_state(), "[app_id=floater] fullscreen toggle");
    assert!(outcome[0].success, "{outcome:?}");
    let tree = tree_json(&mut f);
    let floater = find_json_node_with_app_id(&tree, "floater").unwrap();
    assert_eq!(floater["fullscreen_mode"], 1, "{floater}");
    assert_eq!(floater["type"], "floating_con", "{floater}");
    assert_eq!(floater["focused"], true, "{floater}");

    let outcome =
        crate::command::execute(f.niri_state(), "[app_id=floater] fullscreen enable global");
    assert!(outcome[0].success, "{outcome:?}");
    let tree = tree_json(&mut f);
    let floater = find_json_node_with_app_id(&tree, "floater").unwrap();
    assert_eq!(floater["fullscreen_mode"], 2, "{floater}");
    assert_eq!(floater["type"], "floating_con", "{floater}");

    let outcome = crate::command::execute(f.niri_state(), "[app_id=floater] fullscreen toggle");
    assert!(outcome[0].success, "{outcome:?}");
    let tree = tree_json(&mut f);
    let floater = find_json_node_with_app_id(&tree, "floater").unwrap();
    assert_eq!(floater["fullscreen_mode"], 0, "{floater}");
    assert_eq!(floater["type"], "floating_con", "{floater}");
    f.swayward().layout.verify_invariants();
}

/// A container as sway's `representation` writes one, which GET_TREE gives
/// only for workspaces.
fn shape(node: &Value) -> String {
    let children = node["nodes"].as_array().unwrap();
    let letter = match node["layout"].as_str().unwrap() {
        "splith" => "H",
        "splitv" => "V",
        "tabbed" => "T",
        "stacked" => "S",
        _ => return node["app_id"].as_str().unwrap().to_owned(),
    };
    let children = children.iter().map(shape).collect::<Vec<_>>();
    format!("{letter}[{}]", children.join(" "))
}

/// A floating split holding `g1` and an inner split of `g2` and `g3`, marked
/// `group` and `inner`, with the tiled views `t1` and `t2` beside it and `t2`
/// focused.
fn floating_group_fixture() -> Fixture {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    map_apps(&mut f, client, &["g1"]);
    for command in ["floating enable", "splith"] {
        assert!(crate::command::execute(f.niri_state(), command)[0].success);
    }
    map_apps(&mut f, client, &["g2"]);
    assert!(crate::command::execute(f.niri_state(), "splitv")[0].success);
    map_apps(&mut f, client, &["g3"]);
    for command in [
        "focus parent",
        "mark inner",
        "focus parent",
        "mark group",
        "focus tiling",
    ] {
        crate::command::execute(f.niri_state(), command);
    }
    let client = f.add_client();
    // Nothing is tiled yet, so leave the group before mapping beside it.
    assert!(crate::command::execute(f.niri_state(), "workspace 2")[0].success);
    map_apps(&mut f, client, &["t1", "t2"]);
    for app_id in ["t1", "t2"] {
        let command = format!("[app_id={app_id}] move container to workspace 1");
        assert!(crate::command::execute(f.niri_state(), &command)[0].success);
    }
    assert!(crate::command::execute(f.niri_state(), "[app_id=t2] focus")[0].success);
    let tree = tree_json(&mut f);
    let group = find_json_node_with_mark(&tree, "group").unwrap();
    assert_eq!(group["type"], "floating_con", "{group}");
    assert_eq!(shape(group), "H[g1 V[g2 g3]]", "{group}");
    assert_eq!(
        find_json_node_with_app_id(&tree, "t2").unwrap()["focused"],
        true
    );
    f
}

#[test]
fn criteria_fullscreen_applies_to_any_container_of_a_floating_group() {
    let modes = |f: &mut Fixture| {
        let tree = tree_json(f);
        ["group", "inner"]
            .into_iter()
            .map(|mark| find_json_node_with_mark(&tree, mark))
            .chain(
                ["g1", "g2", "t1"]
                    .into_iter()
                    .map(|app_id| find_json_node_with_app_id(&tree, app_id)),
            )
            .map(|node| node.unwrap()["fullscreen_mode"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    for (criteria, expected) in [
        ("[con_mark=group]", [1, 0, 0, 0, 0]),
        ("[con_mark=inner]", [0, 1, 0, 0, 0]),
        ("[app_id=g2]", [0, 0, 0, 1, 0]),
    ] {
        let mut f = floating_group_fixture();
        // Another container's fullscreen ends (sway/tree/container.c:1327-1329).
        assert!(
            crate::command::execute(f.niri_state(), "[app_id=t1] fullscreen enable")[0].success
        );
        assert_eq!(modes(&mut f), [0, 0, 0, 0, 1], "{criteria}");

        let outcome =
            crate::command::execute(f.niri_state(), &format!("{criteria} fullscreen enable"));
        assert!(outcome[0].success, "{criteria}: {outcome:?}");
        assert_eq!(modes(&mut f), expected, "{criteria}");
        f.swayward().layout.verify_invariants();
        let tree = tree_json(&mut f);
        let target = match criteria {
            "[con_mark=group]" => find_json_node_with_mark(&tree, "group"),
            "[con_mark=inner]" => find_json_node_with_mark(&tree, "inner"),
            _ => find_json_node_with_app_id(&tree, "g2"),
        }
        .unwrap();
        assert_eq!(target["focused"], true, "{criteria}: {target}");
        assert_eq!(target["rect"]["width"], 1920, "{criteria}: {target}");

        let outcome =
            crate::command::execute(f.niri_state(), &format!("{criteria} fullscreen toggle"));
        assert!(outcome[0].success, "{criteria}: {outcome:?}");
        assert_eq!(modes(&mut f), [0; 5], "{criteria}");
        f.swayward().layout.verify_invariants();

        // Already out of fullscreen, so focus stays where it is.
        assert!(crate::command::execute(f.niri_state(), "[app_id=t2] focus")[0].success);
        let before = tree_json(&mut f);
        let outcome =
            crate::command::execute(f.niri_state(), &format!("{criteria} fullscreen disable"));
        assert!(outcome[0].success, "{criteria}: {outcome:?}");
        assert_eq!(tree_json(&mut f), before, "{criteria}");
    }
}

/// `layout` works on the matched container's parent and refuses a floating
/// container, split or not (sway/commands/layout.c:134-157).
#[test]
fn criteria_layout_on_a_floating_group_changes_the_parent_and_refuses_the_root() {
    for (command, expected) in [
        ("layout tabbed", "T[g1 V[g2 g3]]"),
        ("layout toggle all", "V[g1 V[g2 g3]]"),
        ("layout stacking, layout default", "H[g1 V[g2 g3]]"),
    ] {
        let mut f = floating_group_fixture();
        for reply in crate::command::execute(f.niri_state(), &format!("[con_mark=inner] {command}"))
        {
            assert!(reply.success, "{command}: {reply:?}");
        }
        let tree = tree_json(&mut f);
        let group = find_json_node_with_mark(&tree, "group").unwrap();
        assert_eq!(shape(group), expected, "{command}");
        f.swayward().layout.verify_invariants();
    }

    let mut f = floating_group_fixture();
    for command in ["layout tabbed", "layout toggle", "layout default"] {
        let outcome =
            crate::command::execute(f.niri_state(), &format!("[con_mark=group] {command}"));
        assert_eq!(
            outcome[0].error.as_deref(),
            Some("Unable to change layout of floating windows"),
            "{command}"
        );
        assert_eq!(outcome[0].parse_error, Some(false), "{command}");
    }
    // A fullscreen floater is still floating.
    for command in [
        "[app_id=t1] floating enable, fullscreen enable",
        "[app_id=t1] layout tabbed",
    ] {
        let outcome = crate::command::execute(f.niri_state(), command);
        let refused = command.ends_with("tabbed");
        assert_eq!(outcome[0].success, !refused, "{command}: {outcome:?}");
    }
}
