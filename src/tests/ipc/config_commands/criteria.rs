#[test]
fn command_bind_executes_the_sway_command_path() {
    let config = swayward_config::Config::parse_mem(
        "binds { Super+1 repeat=false { command \"workspace 7\"; }; }",
    )
    .unwrap();
    let mut fixture = Fixture::with_config(config);
    fixture.add_output(1, (1920, 1080));
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::Keyboard {
            event: TestKeyEvent {
                device: TestDevice::keyboard("test keyboard"),
                key: 133,
                count: 1,
                state: smithay::backend::input::KeyState::Pressed,
            },
        },
    );
    assert!(
        fixture
            .swayward()
            .seat
            .get_keyboard()
            .unwrap()
            .modifier_state()
            .logo
    );
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::Keyboard {
            event: TestKeyEvent {
                device: TestDevice::keyboard("test keyboard"),
                key: 10,
                count: 2,
                state: smithay::backend::input::KeyState::Pressed,
            },
        },
    );

    let swayward = fixture.swayward();
    let workspaces = describe_workspaces(&swayward.layout, &swayward.global_space);
    assert_eq!(workspaces[0].num, 7);
}

#[test]
fn empty_workspace_commands_return_sway_failures() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));

    for (command, error) in [
        (
            "focus floating",
            "Failed to find a floating container in workspace.",
        ),
        (
            "focus mode_toggle",
            "Failed to find a floating container in workspace.",
        ),
        (
            "focus tiling",
            "Failed to find a tiling container in workspace.",
        ),
        ("resize grow height 10 px", "Cannot resize nothing"),
        ("resize grow width 10 px", "Cannot resize nothing"),
        ("resize grow width 10 px or 5 ppt", "Cannot resize nothing"),
        ("resize set 50 ppt 50 ppt", "Cannot resize nothing"),
        ("resize shrink height 10 px", "Cannot resize nothing"),
        ("resize shrink width 10 px", "Cannot resize nothing"),
        ("resize invalid", "Cannot resize nothing"),
        ("scratchpad show", "Scratchpad is empty"),
    ] {
        let outcome = crate::command::execute(fixture.niri_state(), command);
        assert_eq!(outcome.len(), 1, "{command}: {outcome:?}");
        assert!(!outcome[0].success, "{command}: {outcome:?}");
        assert_eq!(outcome[0].error.as_deref(), Some(error), "{command}");
    }
}

#[test]
fn empty_workspace_move_and_floating_commands_match_sway_errors() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));

    for (command, parse_error, error) in [
        (
            "move scratchpad",
            true,
            "Can't move an empty workspace to the scratchpad",
        ),
        ("floating toggle", true, "Can't float an empty workspace"),
        ("move left", false, "Cannot move workspaces in a direction"),
        ("move right", false, "Cannot move workspaces in a direction"),
        ("move up", false, "Cannot move workspaces in a direction"),
        ("move down", false, "Cannot move workspaces in a direction"),
        (
            "move container to workspace 2",
            false,
            "Can't move an empty workspace",
        ),
        // Sway rejects the empty workspace before resolving the destination
        // (sway/commands/move.c:430-434), so an unknown output or mark is never looked up.
        (
            "move container to output right",
            false,
            "Can't move an empty workspace",
        ),
        (
            "move container to output HEADLESS-9",
            false,
            "Can't move an empty workspace",
        ),
        (
            "move container to mark oracle",
            false,
            "Can't move an empty workspace",
        ),
    ] {
        assert_eq!(
            crate::command::execute(fixture.niri_state(), command),
            [swayward_ipc::CommandOutcome {
                success: false,
                error: Some(error.into()),
                parse_error: Some(parse_error),
            }],
            "{command}"
        );
    }
}

#[test]
fn focus_floating_succeeds_when_a_floating_window_exists() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    for _ in 0..2 {
        let window = fixture.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        fixture.roundtrip(client);
        let window = fixture.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        fixture.double_roundtrip(client);
    }
    assert!(crate::command::execute(fixture.niri_state(), "floating enable")[0].success);
    assert!(crate::command::execute(fixture.niri_state(), "focus tiling")[0].success);
    assert!(crate::command::execute(fixture.niri_state(), "focus floating")[0].success);
}

#[test]
fn empty_workspace_command_parse_errors_match_sway() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));

    for (command, parse_error, error) in [
        ("border 1pixel", true, "Only views can have borders"),
        ("border none", true, "Only views can have borders"),
        ("resize grow width 10 px", true, "Cannot resize nothing"),
        ("scratchpad show", true, "Scratchpad is empty"),
        ("sticky toggle", false, "No current container"),
        ("mark oracle", true, "Only containers can have marks"),
    ] {
        assert_eq!(
            crate::command::execute(fixture.niri_state(), command),
            [swayward_ipc::CommandOutcome {
                success: false,
                error: Some(error.into()),
                parse_error: Some(parse_error),
            }],
            "{command}"
        );
    }
}

#[test]
fn workspace_root_cannot_be_marked() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    for _ in 0..2 {
        let window = fixture.client(client).create_window();
        window.commit();
        let surface = window.surface.clone();
        fixture.roundtrip(client);
        let window = fixture.client(client).window(&surface);
        window.attach_new_buffer();
        window.ack_last_and_commit();
        fixture.double_roundtrip(client);
    }
    assert!(crate::command::execute(fixture.niri_state(), "focus parent")[0].success);

    assert_eq!(
        crate::command::execute(fixture.niri_state(), "mark oracle"),
        [swayward_ipc::CommandOutcome {
            success: false,
            error: Some("Only containers can have marks".into()),
            parse_error: Some(true),
        }]
    );
}

#[test]
fn criteria_with_no_matches_returns_sway_failure() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));

    assert_eq!(
        crate::command::execute(fixture.niri_state(), r#"[app_id="missing"] nop"#),
        [swayward_ipc::CommandOutcome {
            success: false,
            error: Some("No matching node.".into()),
            parse_error: Some(false),
        }]
    );
}

// differential v3 seeds 40013 40025 40042 40049 40060 40126 40152 40191
// 40226 40268 40356 40358: with nothing focused, `con_id=__focused__`
// resolves to 0, and sway tests the parsed fields for emptiness, so the
// criteria are empty and the command is CMD_INVALID
// (`sway/sway/criteria.c:19-42`, `658-662`, `858-860`).
#[test]
fn focused_con_id_criteria_with_no_focused_container_are_empty() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));

    let empty = swayward_ipc::CommandOutcome {
        success: false,
        error: Some("Criteria is empty".into()),
        parse_error: Some(true),
    };
    assert_eq!(
        crate::command::execute(fixture.niri_state(), "[con_id=__focused__] mark --add z"),
        std::slice::from_ref(&empty)
    );

    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "one");
    assert!(
        crate::command::execute(fixture.niri_state(), "[con_id=__focused__] mark --add z")[0]
            .success
    );
    assert!(crate::command::execute(fixture.niri_state(), "focus parent")[0].success);
    assert_eq!(
        crate::command::execute(fixture.niri_state(), "[con_id=__focused__] mark --add y"),
        [empty]
    );
}

// differential seeds 1277 1360 1403 1534 1539 1604 1673 1856 1987: with
// criteria, `border` runs once per match, so no match is `No matching node.`
// rather than the handler's no-view error (`sway/sway/commands.c:301-303`).
#[test]
fn border_with_unmatched_criteria_and_no_view_is_no_matching_node() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));

    assert_eq!(
        crate::command::execute(fixture.niri_state(), "[floating] border pixel 4"),
        [swayward_ipc::CommandOutcome {
            success: false,
            error: Some("No matching node.".into()),
            parse_error: Some(false),
        }]
    );
}

// differential seed 1963: a hidden scratchpad window is floating to criteria
// (`container_is_floating`, `sway/sway/tree/container.c:1041-1050`).
#[test]
fn hidden_scratchpad_window_is_floating_to_criteria() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "hidden");
    assert!(crate::command::execute(fixture.niri_state(), "move scratchpad")[0].success);

    assert_eq!(
        crate::command::execute(fixture.niri_state(), "[tiling] mark --add tiled"),
        [swayward_ipc::CommandOutcome {
            success: false,
            error: Some("No matching node.".into()),
            parse_error: Some(false),
        }]
    );
    assert!(
        crate::command::execute(fixture.niri_state(), "[floating] mark --add floated")[0].success
    );
}

#[test]
fn portable_security_context_criteria_match_exactly_the_intended_windows() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let sandboxed =
        fixture.add_client_with_security_context(Some(crate::swayward::SecurityContextMetadata {
            sandbox_engine: Some("flatpak".into()),
            app_id: Some("org.example.Sandbox".into()),
            instance_id: Some("instance-1".into()),
        }));
    let other =
        fixture.add_client_with_security_context(Some(crate::swayward::SecurityContextMetadata {
            sandbox_engine: Some("snap".into()),
            app_id: Some("org.example.Other".into()),
            instance_id: Some("instance-2".into()),
        }));
    let unrestricted = fixture.add_client();
    map_test_window(&mut fixture, sandboxed, "same-app-id");
    map_test_window(&mut fixture, other, "same-app-id");
    map_test_window(&mut fixture, unrestricted, "same-app-id");

    for (criterion, expected_marks) in [
        (r#"sandbox_engine="^flatpak$""#, 1),
        (r#"sandbox_app_id="^org\.example\.Sandbox$""#, 1),
        (r#"sandbox_instance_id="^instance-1$""#, 1),
        // Missing metadata is not coerced to an empty string: this must not
        // match the unrestricted window.
        (r#"sandbox_engine="^$""#, 0),
    ] {
        let command = format!(r#"[{criterion}] mark --add portable"#);
        let outcome = crate::command::execute(fixture.niri_state(), &command);
        if expected_marks == 0 {
            assert!(!outcome[0].success, "{criterion}: {outcome:?}");
            assert_eq!(outcome[0].error.as_deref(), Some("No matching node."));
        } else {
            assert!(outcome[0].success, "{criterion}: {outcome:?}");
        }
        assert_eq!(
            fixture
                .swayward()
                .marks_by_window
                .values()
                .filter(|marks| marks.iter().any(|mark| mark == "portable"))
                .count(),
            expected_marks,
            "{criterion}"
        );
        fixture.swayward().marks_by_window.clear();
    }
}

#[test]
fn xdg_toplevel_tags_match_only_the_intended_windows() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let tagged = fixture.add_client();
    let other = fixture.add_client();

    let (tagged_surface, tagged_toplevel) = {
        let window = fixture.client(tagged).create_window();
        window.xdg_toplevel.set_app_id("same-app-id".into());
        (window.surface.clone(), window.xdg_toplevel.clone())
    };
    fixture
        .client(tagged)
        .set_toplevel_tag(&tagged_toplevel, "Editor");
    fixture.client(tagged).window(&tagged_surface).commit();
    fixture.roundtrip(tagged);
    let window = fixture.client(tagged).window(&tagged_surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    fixture.double_roundtrip(tagged);
    map_test_window(&mut fixture, other, "same-app-id");
    let outcome = crate::command::execute(
        fixture.niri_state(),
        r#"for_window [tag="^Other$"] mark --add updated-tag"#,
    );
    assert!(outcome[0].success, "{outcome:?}");
    let other_toplevel = fixture.client(other).state.windows[0].xdg_toplevel.clone();
    fixture
        .client(other)
        .set_toplevel_tag(&other_toplevel, "Other");
    fixture.roundtrip(other);
    assert_eq!(
        fixture
            .swayward()
            .marks_by_window
            .values()
            .filter(|marks| marks.iter().any(|mark| mark == "updated-tag"))
            .count(),
        1
    );

    let outcome = crate::command::execute(
        fixture.niri_state(),
        r#"[tag="^Editor$"] mark --add tagged"#,
    );
    assert!(outcome[0].success, "{outcome:?}");
    assert_eq!(
        fixture
            .swayward()
            .marks_by_window
            .values()
            .filter(|marks| marks.iter().any(|mark| mark == "tagged"))
            .count(),
        1
    );

    for criterion in [r#"tag="^Missing$""#, r#"tag="^$""#] {
        let outcome = crate::command::execute(
            fixture.niri_state(),
            &format!(r#"[{criterion}] mark should-not-appear"#),
        );
        assert!(!outcome[0].success, "{criterion}: {outcome:?}");
        assert_eq!(
            outcome[0].error.as_deref(),
            Some("No matching node."),
            "{criterion}"
        );
    }

    fixture.swayward().marks_by_window.clear();
    let tagged_window = fixture
        .swayward()
        .layout
        .windows()
        .find(|(_, mapped)| mapped.tag().as_deref() == Some("Editor"))
        .unwrap()
        .1
        .window
        .clone();
    fixture.swayward().layout.activate_window(&tagged_window);
    let outcome = crate::command::execute(
        fixture.niri_state(),
        r#"[tag="__focused__"] mark --add focused-tag"#,
    );
    assert!(outcome[0].success, "{outcome:?}");
    assert_eq!(
        fixture
            .swayward()
            .marks_by_window
            .values()
            .filter(|marks| marks.iter().any(|mark| mark == "focused-tag"))
            .count(),
        1
    );
}

#[test]
fn x11_only_criteria_fail_before_matching_wayland_windows() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "same-as-x11-class");

    for (criterion, error) in [
        (
            r#"class="same-as-x11-class""#,
            "X11-only criterion 'class' is unsupported",
        ),
        (
            r#"instance=".*""#,
            "X11-only criterion 'instance' is unsupported",
        ),
        ("id=1", "X11-only criterion 'id' is unsupported"),
        (
            r#"window_role=".*""#,
            "X11-only criterion 'window_role' is unsupported",
        ),
        (
            "window_type=normal",
            "X11-only criterion 'window_type' is unsupported",
        ),
    ] {
        let outcome = crate::command::execute(
            fixture.niri_state(),
            &format!(r#"[{criterion}] mark should-not-appear"#),
        );
        assert!(!outcome[0].success, "{criterion}: {outcome:?}");
        assert_eq!(outcome[0].parse_error, Some(true), "{criterion}");
        assert_eq!(outcome[0].error.as_deref(), Some(error), "{criterion}");
        assert!(fixture.swayward().marks_by_window.is_empty(), "{criterion}");
    }
}

#[test]
fn criteria_global_settings_require_matches_and_run_once_per_match() {
    use swayward_config::layout::{FocusWrapping, SmartBorders};
    use swayward_config::misc::PopupDuringFullscreen;

    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));

    let before = fixture.swayward().config.borrow().layout.focus_wrapping;
    assert_eq!(
        crate::command::execute(
            fixture.niri_state(),
            r#"[app_id="missing"] focus_wrapping toggle"#,
        ),
        [swayward_ipc::CommandOutcome {
            success: false,
            error: Some("No matching node.".into()),
            parse_error: Some(false),
        }]
    );
    assert_eq!(
        fixture.swayward().config.borrow().layout.focus_wrapping,
        before,
        "zero matches must not mutate global state"
    );

    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "matched");
    let command = concat!(
        r#"[app_id="matched"] floating_minimum_size 111 x 77, "#,
        "floating_maximum_size 999 x 777, focus_wrapping toggle, ",
        "force_focus_wrapping toggle, popup_during_fullscreen ignore, ",
        "smart_borders no_gaps, workspace_auto_back_and_forth toggle",
    );
    let outcomes = crate::command::execute(fixture.niri_state(), command);
    assert!(
        outcomes.iter().all(|outcome| outcome.success),
        "{outcomes:?}"
    );
    {
        let config = fixture.swayward().config.borrow();
        assert_eq!(config.layout.floating_minimum_size.width, 111);
        assert_eq!(config.layout.floating_minimum_size.height, 77);
        assert_eq!(config.layout.floating_maximum_size.width, 999);
        assert_eq!(config.layout.floating_maximum_size.height, 777);
        assert_eq!(config.layout.focus_wrapping, FocusWrapping::Force);
        assert_eq!(config.layout.smart_borders, SmartBorders::NoGaps);
        assert!(config.input.workspace_auto_back_and_forth);
        assert_eq!(
            config.popup_during_fullscreen,
            PopupDuringFullscreen::Ignore
        );
    }

    for _ in 0..2 {
        map_test_window(&mut fixture, client, "matched");
    }
    {
        let mut config = fixture.swayward().config.borrow_mut();
        config.layout.focus_wrapping = FocusWrapping::Yes;
        config.layout.smart_borders = SmartBorders::On;
        config.input.workspace_auto_back_and_forth = true;
    }
    crate::command::reset_global_setting_executions();
    for (index, (command, expected_wrapping, expected_smart_borders, expected_back_and_forth)) in [
        (
            r#"[app_id="matched"] focus_wrapping toggle"#,
            FocusWrapping::No,
            SmartBorders::On,
            true,
        ),
        (
            r#"[app_id="matched"] force_focus_wrapping toggle"#,
            FocusWrapping::Force,
            SmartBorders::On,
            true,
        ),
        (
            r#"[app_id="matched"] smart_borders toggle"#,
            FocusWrapping::Force,
            SmartBorders::Off,
            true,
        ),
        (
            r#"[app_id="matched"] workspace_auto_back_and_forth toggle"#,
            FocusWrapping::Force,
            SmartBorders::Off,
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let outcome = crate::command::execute(fixture.niri_state(), command);
        assert!(outcome[0].success, "{command}: {outcome:?}");
        let config = fixture.swayward().config.borrow();
        assert_eq!(config.layout.focus_wrapping, expected_wrapping, "{command}");
        assert_eq!(
            config.layout.smart_borders, expected_smart_borders,
            "{command}"
        );
        assert_eq!(
            config.input.workspace_auto_back_and_forth, expected_back_and_forth,
            "{command}"
        );
        assert_eq!(
            crate::command::global_setting_executions(),
            (index + 1) * 3,
            "{command} must execute once for each of the three retained targets"
        );
    }
}

#[test]
fn layout_and_split_commands_preserve_a_focused_floating_window_and_the_tree() {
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
    fixture.swayward().layout.toggle_window_floating(None);

    let mut stream = UnixStream::connect(socket).unwrap();
    for (command, expected_reply) in [
        (
            "layout tabbed",
            r#"[{"success":false,"error":"Unable to change layout of floating windows","parse_error":false}]"#,
        ),
        (
            "layout toggle split",
            r#"[{"success":false,"error":"Unable to change layout of floating windows","parse_error":false}]"#,
        ),
        ("split v", r#"[{"success":true}]"#),
    ] {
        let before = fixture
            .swayward()
            .layout
            .active_workspace()
            .unwrap()
            .ipc_tiling_tree();

        stream
            .write_all(&swayward_ipc::wire::encode(MessageType::RunCommand, command).unwrap())
            .unwrap();
        let (_, reply) = read_ipc_reply(&mut fixture, &mut stream);
        assert_eq!(reply, expected_reply, "reply for {command}");

        let after = fixture
            .swayward()
            .layout
            .active_workspace()
            .unwrap()
            .ipc_tiling_tree();
        assert_eq!(after, before, "tree changed after {command}");
    }
}

#[test]
fn criteria_lifecycle_commands_fail_without_changing_state() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    add_two_tiled_windows(&mut fixture);
    let before = fixture.swayward().config.borrow().layout.clone();
    let for_window = fixture.swayward().for_window.len();

    for (criteria, matches) in [
        (r#"[app_id="missing"]"#, 0),
        (r#"[app_id="left"]"#, 1),
        ("[all]", 2),
    ] {
        for command in ["exit", "reload"] {
            let input = format!("{criteria} {command}");
            let outcome = crate::command::execute(fixture.niri_state(), &input);
            let expected = if matches == 0 {
                "No matching node.".to_owned()
            } else {
                format!("criteria are not supported for {command}")
            };
            assert_eq!(outcome.len(), 1, "{input}: {outcome:?}");
            assert_eq!(
                outcome[0].error.as_deref(),
                Some(expected.as_str()),
                "{input}"
            );
            assert_eq!(outcome[0].parse_error, Some(false), "{input}");
            assert!(!fixture.swayward().shutdown_requested, "{input}");
            assert_eq!(fixture.swayward().config.borrow().layout, before, "{input}");
            assert_eq!(fixture.swayward().for_window.len(), for_window, "{input}");
        }
    }
}

#[test]
fn moving_a_focused_split_to_scratchpad_preserves_the_subtree() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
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
    assert!(crate::command::execute(fixture.niri_state(), "focus parent")[0].success);

    assert!(crate::command::execute(fixture.niri_state(), "move scratchpad")[0].success);

    let (tree, _) = fixture.swayward().layout.scratchpad_trees().next().unwrap();
    assert!(matches!(
        tree,
        crate::layout::tiling_tree::IpcNode::Split { children, .. } if children.len() == 3
    ));
}

// random seeds 21 step 9 and 127 step 4 (sway-1.12-random): a split command on
// a focused floating view wraps it in a floating split container
// (`container_split`, sway/tree/container.c:1565-1620).
#[test]
fn split_wraps_a_focused_floating_leaf() {
    let mut fixture = Fixture::new();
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
    assert!(crate::command::execute(fixture.niri_state(), "floating enable")[0].success);

    assert!(crate::command::execute(fixture.niri_state(), "split v")[0].success);

    let workspace = fixture.swayward().layout.active_workspace().unwrap();
    let (_, tree, _) = workspace.ipc_floating_trees().next().unwrap();
    assert!(
        matches!(
            tree,
            crate::layout::tiling_tree::IpcNode::Split {
                layout: crate::layout::tiling_tree::Layout::SplitV,
                ref children,
                ..
            } if matches!(children.as_slice(), [crate::layout::tiling_tree::IpcNode::Leaf { .. }])
        ),
        "{tree:?}"
    );
}

/// Every layout option is a sway global handler, and sway runs a handler once
/// per criteria match whether or not it reads the matched container
/// (`sway/sway/commands.c:305-326`). So the settings that do not look at a
/// container change the session value under criteria, rather than failing
/// with a container-shaped error.
#[test]
fn criteria_scoped_layout_options_apply_like_sway() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "matched");

    for command in [
        "hide_edge_borders both",
        "default_border pixel 3",
        "default_floating_border none",
        "focus_follows_mouse no",
        "mouse_warping none",
        "font monospace 13",
        "titlebar_padding 7 3",
        "titlebar_border_thickness 2",
        "floating_modifier none",
    ] {
        let outcome = crate::command::execute(
            fixture.niri_state(),
            &format!(r#"[app_id="matched"] {command}"#),
        );
        assert!(outcome[0].success, "{command}: {outcome:?}");
    }
    let config = fixture.swayward().config.borrow();
    assert_eq!(
        config.layout.hide_edge_borders,
        swayward_config::layout::HideEdgeBorders::Both
    );
    assert_eq!(config.layout.titlebar.font, "monospace 13");
}

// differential seeds 2212 17365 17820 30962 31011 31173 31362 31587 31618
// 31833 32798: `[floating]` and `[tiling]` test `container_is_floating` on the
// view itself, true only for a parentless floater
// (`sway/sway/criteria.c:422-432`, `sway/sway/tree/container.c:1041-1050`).
// A view inside a floating split has a parent, so it is tiling; a fullscreen
// floater is still floating.
#[test]
fn floating_criteria_test_the_view_not_its_floating_ancestor() {
    let no_match = || {
        [swayward_ipc::CommandOutcome {
            success: false,
            error: Some("No matching node.".into()),
            parse_error: Some(false),
        }]
    };
    for setup in [
        &["floating enable", "splitv"][..],
        &["floating toggle", "split h"][..],
        &["floating enable", "split toggle"][..],
        &["focus parent", "floating enable"][..],
    ] {
        let mut fixture = Fixture::new();
        fixture.add_output(1, (1920, 1080));
        let client = fixture.add_client();
        map_test_window(&mut fixture, client, "one");
        for command in setup {
            assert!(
                crate::command::execute(fixture.niri_state(), command)[0].success,
                "{setup:?}: {command}"
            );
        }
        assert_eq!(
            crate::command::execute(fixture.niri_state(), "[floating] border pixel 4"),
            no_match(),
            "{setup:?}"
        );
        assert!(
            crate::command::execute(fixture.niri_state(), "[tiling] mark --add tiled")[0].success,
            "{setup:?}"
        );
    }

    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "one");
    for command in ["floating enable", "fullscreen toggle"] {
        assert!(crate::command::execute(fixture.niri_state(), command)[0].success);
    }
    assert_eq!(
        crate::command::execute(fixture.niri_state(), "[tiling] mark --add tiled"),
        no_match()
    );
    assert!(crate::command::execute(fixture.niri_state(), "[floating] border pixel 4")[0].success);
}

// differential seed 32369, oracle row
// tiling_criteria_skips_fullscreen_hinted_floater: a fixed-size dialog maps
// floating; fullscreen keeps it parentless on the floating list, so
// `[tiling]` skips it and marks only its tiled parent
// (`sway/sway/criteria.c:428-432`, `sway/sway/tree/container.c:1041-1050`).
#[test]
fn tiling_criteria_skip_a_fullscreen_hinted_floater() {
    use std::os::unix::net::UnixStream;

    let (mut f, socket) = ipc_fixture_with_config(swayward_config::Config::default());
    f.add_output(1, (1280, 720));
    let client = f.add_client();

    let parent = f.client(client).create_ssd_window();
    parent.xdg_toplevel.set_app_id("parent".into());
    let parent_surface = parent.surface.clone();
    let parent_toplevel = parent.xdg_toplevel.clone();
    parent.commit();
    f.roundtrip(client);
    let parent = f.client(client).window(&parent_surface);
    parent.attach_new_buffer();
    parent.ack_last_and_commit();
    f.double_roundtrip(client);

    let dialog = f.client(client).create_ssd_window();
    dialog.xdg_toplevel.set_app_id("dialog".into());
    dialog.set_min_size(400, 300);
    dialog.set_max_size(400, 300);
    dialog.set_parent(Some(&parent_toplevel));
    let dialog_surface = dialog.surface.clone();
    dialog.commit();
    f.roundtrip(client);
    let dialog = f.client(client).window(&dialog_surface);
    dialog.attach_new_buffer();
    dialog.ack_last_and_commit();
    f.double_roundtrip(client);

    for command in ["fullscreen toggle", "[tiling] mark --add tiled"] {
        assert!(
            crate::command::execute(f.niri_state(), command)[0].success,
            "{command}"
        );
        f.double_roundtrip(client);
    }

    let mut stream = UnixStream::connect(&socket).unwrap();
    let tree = query_ipc(&mut f, &mut stream, swayward_ipc::MessageType::GetTree);
    let marks = |app_id| find_json_node_with_app_id(&tree, app_id).unwrap()["marks"].clone();
    assert_eq!(marks("parent"), serde_json::json!(["tiled"]));
    assert_eq!(marks("dialog"), serde_json::json!([]));
}

/// Sway tests `view_has_executed_criteria` immediately before it records the
/// criterion and runs it (`view_execute_criteria`, sway/tree/view.c:800-817),
/// so a rule whose command re-enters the walk (`mark` rechecks the marked
/// view, sway/tree/container.c:1582-1600) still runs exactly once. Checking
/// the record only while picking the rules lets the re-entrant walk run a
/// rule the outer walk then runs again.
#[test]
fn a_reentrant_for_window_rule_runs_once() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    for rule in [
        r#"for_window [app_id="^reentrant$"] mark --add first"#,
        // `mark --add --toggle` is its own inverse, so a second execution
        // takes the mark back off.
        r#"for_window [app_id="^reentrant$"] mark --add --toggle second"#,
    ] {
        let outcome = crate::command::execute(fixture.niri_state(), rule);
        assert!(outcome[0].success, "{rule}: {outcome:?}");
    }

    let client = fixture.add_client();
    map_test_window(&mut fixture, client, "reentrant");

    let marks = fixture
        .swayward()
        .marks_by_window
        .values()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(marks, vec![vec!["first".to_owned(), "second".to_owned()]]);
}
