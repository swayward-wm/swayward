//! Parser tests moved from the compositor crate: they call only `parse`.

use super::*;

fn command(input: &str) -> Command {
    parse(input).into_iter().next().unwrap().unwrap().command
}

#[test]
fn parses_all_title_format_placeholders() {
    let format = "%title %app_id %class %instance %shell %sandbox_engine %sandbox_app_id %sandbox_instance_id";
    assert_eq!(
        command(&format!("title_format {format}")),
        Command::TitleFormat(format.into())
    );
}

/// Sway keeps an empty quoted argument (`sway/common/stringop.c:92-142`)
/// and joins arguments with spaces (`sway/common/stringop.c:236-253`).
#[test]
fn empty_quoted_arguments_are_kept_like_sway() {
    assert_eq!(
        command("title_format \"\""),
        Command::TitleFormat(String::new())
    );
    assert_eq!(
        command("title_format '' \"\""),
        Command::TitleFormat(" ".into())
    );
    assert_eq!(
        command("set $empty \"\""),
        Command::Set {
            name: "$empty".into(),
            value: String::new(),
        }
    );
    let variables = [("$x".to_owned(), "1".to_owned())];
    let parsed = parse_with_variables("title_format \"\" \"\"", &variables)
        .into_iter()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(parsed.command, Command::TitleFormat(" ".into()));
}

#[test]
fn border_pixel_with_an_empty_width_sets_no_width() {
    assert_eq!(
        command("border pixel \"\""),
        Command::Border(crate::command::Border {
            style: BorderStyle::Pixel,
            width: None
        })
    );
}

/// Sway looks input subcommands up with `strcasecmp`
/// (`sway/sway/commands.c:145-149`, `sway/sway/commands/input.c:42`).
#[test]
fn input_subcommand_is_matched_case_insensitively() {
    assert_eq!(
        command("input * XKB_SWITCH_LAYOUT next"),
        Command::InputSwitchLayout {
            identifier: "*".into(),
            target: XkbLayoutTarget::Next,
        }
    );
}

/// A bad layout is CMD_FAILURE, so the rest of the list still runs
/// (`sway/sway/commands/input/xkb_switch_layout.c:66-71`,
/// `sway/sway/commands.c:295-299`).
#[test]
fn bad_xkb_switch_layout_targets_fail_without_stopping_the_list() {
    for (input, error) in [
        ("input * XKB_SWITCH_LAYOUT bogus; nop", "Invalid argument."),
        ("input * xkb_switch_layout bogus; nop", "Invalid argument."),
        ("input * xkb_switch_layout -1; nop", "Invalid layout index."),
    ] {
        let parsed = parse(input);
        assert_eq!(parsed.len(), 2, "{input}");
        let outcome = parsed[0].as_ref().unwrap_err();
        assert_eq!(outcome.error.as_deref(), Some(error), "{input}");
        assert_eq!(outcome.parse_error, Some(false), "{input}");
        assert_eq!(parsed[1].as_ref().unwrap().command, Command::Nop, "{input}");
    }
}

#[test]
fn parses_workspace_rename_forms() {
    assert_eq!(
        command("rename workspace number 5 to 7: web"),
        Command::RenameWorkspace {
            old: Some(WorkspaceTarget::Number("5".into())),
            new_name: "7: web".into(),
        }
    );
    assert_eq!(
        command("rename workspace 5 to 5: foo"),
        Command::RenameWorkspace {
            old: Some(WorkspaceTarget::Name("5".into())),
            new_name: "5: foo".into(),
        }
    );
    assert_eq!(
        command("rename workspace to mail"),
        Command::RenameWorkspace {
            old: None,
            new_name: "mail".into(),
        }
    );
}

#[test]
fn parses_focus_output_with_multi_word_name() {
    assert_eq!(
        parse("focus output left monitor")[0]
            .as_ref()
            .unwrap()
            .command,
        Command::FocusOutput("left monitor".into())
    );
    assert_eq!(
        parse("focus output")[0]
            .as_ref()
            .unwrap_err()
            .error
            .as_deref(),
        Some("Expected 'focus output <direction|name>'.")
    );
}

#[test]
fn parses_sway_focus_modes() {
    for input in ["focus tiling", "focus floating", "focus mode_toggle"] {
        assert!(parse(input)[0].is_ok(), "{input}");
    }
    assert_eq!(command("focus next"), Command::FocusNext);
    assert_eq!(command("focus prev"), Command::FocusPrev);
    assert_eq!(command("focus next sibling"), Command::FocusNextSibling);
    assert_eq!(command("focus prev sibling"), Command::FocusPrevSibling);
}

#[test]
fn parses_shortcuts_inhibitor_view_policy_only() {
    assert_eq!(
        command("shortcuts_inhibitor enable"),
        Command::ShortcutsInhibitor(true)
    );
    assert_eq!(
        command("shortcuts_inhibitor disable"),
        Command::ShortcutsInhibitor(false)
    );
    for input in [
        "shortcuts_inhibitor toggle",
        "shortcuts_inhibitor activate",
        "shortcuts_inhibitor deactivate",
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some("Expected `shortcuts_inhibitor enable|disable`"),
            "{input}"
        );
    }
}

#[test]
fn output_without_subcommands_is_a_successful_no_op() {
    assert_eq!(
        command("output λ-日本語-🙂"),
        Command::Output {
            target: "λ-日本語-🙂".into(),
            actions: Vec::new(),
        }
    );
}

#[test]
fn parses_standalone_split_aliases_with_no_arguments() {
    for (alias, layout) in [
        ("splith", Layout::SplitH),
        ("splitv", Layout::SplitV),
        ("splitt", Layout::ToggleSplit),
    ] {
        assert_eq!(command(alias), Command::Split(Some(layout)));
        assert!(parse(&format!("{alias} extra"))[0].is_err());
    }
}

#[test]
fn command_arity_failures_match_sway() {
    for (input, expected) in [
        (
            "default_border",
            "Invalid default_border command (expected at least 1 argument, got 0)",
        ),
        (
            "new_window",
            "Invalid default_border command (expected at least 1 argument, got 0)",
        ),
        (
            "focus_wrapping yes extra",
            "Invalid focus_wrapping command (expected 1 argument, got 2)",
        ),
        (
            "focus_follows_mouse",
            "Invalid focus_follows_mouse command (expected 1 argument, got 0)",
        ),
        (
            "for_window",
            "Invalid for_window command (expected at least 2 arguments, got 0)",
        ),
        (
            "reload extra",
            "Invalid reload command (expected 0 arguments, got 1)",
        ),
        (
            "floating_maximum_size 1",
            "Invalid floating_maximum_size command (expected 3 arguments, got 1)",
        ),
        (
            "splith extra",
            "Invalid splith command (expected 0 arguments, got 1)",
        ),
        (
            "swap",
            "Invalid swap command (expected at least 4 arguments, got 0)",
        ),
        (
            "tiling_drag_threshold 9 extra",
            "Invalid tiling_drag_threshold command (expected 1 argument, got 2)",
        ),
        (
            "unbindsym",
            "Invalid unbindsym command (expected at least 1 argument, got 0)",
        ),
        (
            "unbindswitch",
            "Invalid unbindswitch command (expected at least 1 argument, got 0)",
        ),
        (
            "input type:keyboard xkb_switch_layout next extra",
            "Invalid xkb_switch_layout command (expected 1 argument, got 2)",
        ),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(expected),
            "{input}"
        );
    }

    for (input, expected) in [
        (
            "floating_maximum_size \"unterminated",
            "Invalid floating_maximum_size command (expected 3 arguments, got 1)",
        ),
        (
            "reload \"unterminated",
            "Invalid reload command (expected 0 arguments, got 1)",
        ),
        (
            "splith \"unterminated",
            "Invalid splith command (expected 0 arguments, got 1)",
        ),
        (
            "swap \"unterminated",
            "Invalid swap command (expected at least 4 arguments, got 1)",
        ),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(expected),
            "{input}"
        );
    }

    assert!(parse("focus left extra")[0].is_ok());
    assert!(parse("force_display_urgency_hint 500 ms extra")[0].is_ok());
    assert!(parse("hide_edge_borders none extra")[0].is_ok());
    assert!(parse("exec \"\"")[0].is_ok());
}

/// Oracle: command-fuzz family-*-missing and family-*-extra rows for each
/// handler whose first statement is sway's checkarg.
#[test]
fn leading_checkarg_failures_match_sway() {
    for (input, expected) in [
        (
            "assign",
            "Invalid assign command (expected at least 2 arguments, got 0)",
        ),
        (
            "assign oracle_invalid",
            "Invalid assign command (expected at least 2 arguments, got 1)",
        ),
        (
            "assign \"unterminated",
            "Invalid assign command (expected at least 2 arguments, got 1)",
        ),
        (
            "assign [app_id=\"unterminated] workspace 2",
            "Invalid assign command (expected at least 2 arguments, got 1)",
        ),
        (
            "assign [app_id=\"a b\"]",
            "Invalid assign command (expected at least 2 arguments, got 1)",
        ),
        (
            "exec",
            "Invalid exec command (expected at least 1 argument, got 0)",
        ),
        (
            "exec_always",
            "Invalid exec_always command (expected at least 1 argument, got 0)",
        ),
        (
            "exec --no-startup-id",
            "Invalid --no-startup-id command (expected at least 1 argument, got 0)",
        ),
        (
            "force_display_urgency_hint",
            "Invalid force_display_urgency_hint command (expected at least 1 argument, got 0)",
        ),
        (
            "hide_edge_borders",
            "Invalid hide_edge_borders command (expected at least 1 argument, got 0)",
        ),
        (
            "mouse_warping",
            "Invalid mouse_warping command (expected 1 argument, got 0)",
        ),
        (
            "mouse_warping output oracle_extra",
            "Invalid mouse_warping command (expected 1 argument, got 2)",
        ),
        (
            "move",
            "Invalid move command (expected at least 1 argument, got 0)",
        ),
        (
            "no_focus",
            "Invalid no_focus command (expected at least 1 argument, got 0)",
        ),
        (
            "scratchpad",
            "Invalid scratchpad command (expected 1 argument, got 0)",
        ),
        (
            "scratchpad show oracle_extra",
            "Invalid scratchpad command (expected 1 argument, got 2)",
        ),
        (
            "shortcuts_inhibitor",
            "Invalid shortcuts_inhibitor command (expected 1 argument, got 0)",
        ),
        (
            "shortcuts_inhibitor enable oracle_extra",
            "Invalid shortcuts_inhibitor command (expected 1 argument, got 2)",
        ),
        (
            "show_marks",
            "Invalid show_marks command (expected at least 1 argument, got 0)",
        ),
        (
            "smart_borders",
            "Invalid smart_borders command (expected 1 argument, got 0)",
        ),
        (
            "smart_borders on oracle_extra",
            "Invalid smart_borders command (expected 1 argument, got 2)",
        ),
        (
            "smart_gaps",
            "Invalid smart_gaps command (expected at least 1 argument, got 0)",
        ),
        (
            "split",
            "Invalid split command (expected 1 argument, got 0)",
        ),
        (
            "split h oracle_extra",
            "Invalid split command (expected 1 argument, got 2)",
        ),
        (
            "title_format",
            "Invalid title_format command (expected at least 1 argument, got 0)",
        ),
        (
            "titlebar_padding",
            "Invalid titlebar_padding command (expected at least 1 argument, got 0)",
        ),
        (
            "workspace_auto_back_and_forth",
            "Invalid workspace_auto_back_and_forth command (expected 1 argument, got 0)",
        ),
        (
            "workspace_auto_back_and_forth yes oracle_extra",
            "Invalid workspace_auto_back_and_forth command (expected 1 argument, got 2)",
        ),
    ] {
        let outcome = parse(input).remove(0).unwrap_err();
        assert_eq!(outcome.error.as_deref(), Some(expected), "{input}");
        assert_eq!(outcome.parse_error, Some(true), "{input}");
    }
    // The criteria stay one token, and the target makes two.
    assert!(parse("assign [app_id=\"a b\"] 2")[0].is_ok());
}

#[test]
fn no_focus_reports_sways_criteria_error() {
    // Oracle: command-fuzz family-no_focus-criteria-quote.
    let outcome = parse("no_focus [app_id=\"unterminated]")
        .remove(0)
        .unwrap_err();
    assert_eq!(outcome.error.as_deref(), Some("Quote mismatch in criteria"));
    assert_eq!(outcome.parse_error, Some(true));
}

#[test]
fn move_distance_is_a_command_failure() {
    // Oracle: command-fuzz family-move-extra. Sway's move_in_direction
    // reports a bad distance as CMD_FAILURE (`sway/sway/commands/move.c:674-680`).
    let outcome = parse("move left oracle_extra").remove(0).unwrap_err();
    assert_eq!(outcome.error.as_deref(), Some("Invalid distance specified"));
    assert_eq!(outcome.parse_error, Some(false));
}

#[test]
fn invalid_setting_values_parse_like_sway() {
    // Sway stores atoi("-1") and then aborts in wlr_scene_rect_set_size when
    // the next window maps, so a negative width has no sway behaviour to
    // copy; swayward clamps it to 0 instead of wrapping it to 65535.
    assert_eq!(
        command("default_floating_border pixel -1"),
        Command::SetLayoutOption(crate::command::LayoutOption::DefaultBorder {
            floating: true,
            border: crate::command::Border {
                style: crate::command::DefaultBorderStyle::Pixel,
                width: Some(0),
            },
        })
    );
    for (input, expected) in [
        (
            "new_float oracle_invalid",
            "Expected 'default_floating_border <none|normal|pixel>' or 'default_floating_border <normal|pixel> <px>'",
        ),
        (
            "new_window oracle_invalid",
            "Expected 'default_border <none|normal|pixel>' or 'default_border <normal|pixel> <px>'",
        ),
        (
            "title_align oracle_invalid",
            "Expected 'title_align left|center|right'",
        ),
        ("no_focus oracle_invalid", "No criteria"),
        (
            "input oracle_invalid",
            "Invalid input command (expected at least 2 arguments, got 1)",
        ),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(expected),
            "{input}"
        );
    }
}

#[test]
fn parses_exit_and_rejects_arguments() {
    assert_eq!(command("exit"), Command::Exit);
    assert_eq!(
        parse("exit now")[0].as_ref().unwrap_err().error.as_deref(),
        Some("Invalid exit command (expected 0 arguments, got 1)")
    );
}

#[test]
fn parses_opacity_modes_and_sway_errors() {
    assert_eq!(command("opacity 0.5"), Command::Opacity(0.5));
    assert_eq!(command("opacity set 0.75"), Command::Opacity(0.75));
    assert_eq!(command("opacity plus 0.1"), Command::OpacityRelative(0.1));
    assert_eq!(command("opacity minus 0.2"), Command::OpacityRelative(-0.2));

    for (input, error) in [
        (
            "opacity",
            "Invalid opacity command (expected at least 1 argument, got 0)",
        ),
        ("opacity nope", "opacity float invalid"),
        (
            "opacity multiply 0.5",
            "Expected: set|plus|minus <0..1>: multiply",
        ),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(error),
            "{input}"
        );
    }
}

#[test]
fn inhibit_idle_parses_sway_modes_and_errors() {
    for (value, mode) in [
        ("focus", InhibitIdleMode::Focus),
        ("fullscreen", InhibitIdleMode::Fullscreen),
        ("open", InhibitIdleMode::Open),
        ("none", InhibitIdleMode::None),
        ("visible", InhibitIdleMode::Visible),
    ] {
        assert_eq!(
            command(&format!("inhibit_idle {value}")),
            Command::InhibitIdle(mode)
        );
    }
    assert_eq!(
        parse("inhibit_idle always")[0]
            .as_ref()
            .unwrap_err()
            .error
            .as_deref(),
        Some("Expected `inhibit_idle focus|fullscreen|open|none|visible`")
    );
}

#[test]
fn per_view_render_commands_parse_sway_values() {
    assert_eq!(command("allow_tearing yes"), Command::AllowTearing(true));
    assert_eq!(command("allow_tearing no"), Command::AllowTearing(false));
    assert_eq!(
        command("allow_tearing toggle"),
        Command::AllowTearing(false)
    );
    assert_eq!(command("max_render_time 1"), Command::MaxRenderTime(1));
    assert_eq!(command("max_render_time off"), Command::MaxRenderTime(0));
    for (input, error) in [
        ("max_render_time", "Missing max render time argument."),
        ("max_render_time 0", "Invalid max render time."),
        ("max_render_time -3", "Invalid max render time."),
        ("max_render_time OFF", "Invalid max render time."),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(error),
            "{input}"
        );
    }
}

#[test]
fn parses_create_output_and_ignores_arguments_like_sway() {
    assert_eq!(command("create_output"), Command::CreateOutput);
    assert_eq!(command("create_output unterminated"), Command::CreateOutput);
}

#[test]
fn parses_urgent_boolean_modes_and_refuses_request_policy_modes() {
    for mode in [
        "1", "yes", "on", "true", "enable", "enabled", "active", "toggle", "0", "no", "off",
        "false", "disable", "disabled", "inactive", "invalid",
    ] {
        assert_eq!(
            command(&format!("urgent {mode}")),
            Command::Urgent(mode.into()),
            "{mode}"
        );
    }
    for mode in ["allow", "deny"] {
        assert_eq!(
            parse(&format!("urgent {mode}"))[0]
                .as_ref()
                .unwrap_err()
                .error
                .as_deref(),
            Some("urgent allow|deny requires client urgency-request policy support")
        );
    }
}

#[test]
fn parses_sticky_with_exactly_one_argument() {
    assert_eq!(command("sticky enabled"), Command::Sticky("enabled".into()));
    for (input, expected) in [
        (
            "sticky",
            "Invalid sticky command (expected 1 argument, got 0)",
        ),
        (
            "sticky enable extra",
            "Invalid sticky command (expected 1 argument, got 2)",
        ),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(expected)
        );
    }
}

#[test]
fn move_output_uses_the_first_target_and_ignores_extra_names() {
    assert_eq!(
        command("move window to output fake-1 fake-2"),
        Command::MoveToOutput(OutputTarget::Name("fake-1".into()))
    );
}

#[test]
fn parses_fullscreen_with_sway_boolean_vocabulary() {
    for value in ["1", "yes", "on", "true", "enable", "enabled", "active"] {
        assert_eq!(
            command(&format!("fullscreen {value}")),
            Command::Fullscreen {
                mode: Toggle::Enable,
                global: false,
            }
        );
    }
    for value in [
        "0", "no", "off", "false", "disable", "disabled", "inactive", "nope",
    ] {
        assert_eq!(
            command(&format!("fullscreen {value}")),
            Command::Fullscreen {
                mode: Toggle::Disable,
                global: false,
            }
        );
    }
    assert_eq!(
        command("fullscreen global"),
        Command::Fullscreen {
            mode: Toggle::Toggle,
            global: true,
        }
    );
    assert_eq!(
        command("fullscreen yes global"),
        Command::Fullscreen {
            mode: Toggle::Enable,
            global: true,
        }
    );
    assert_eq!(
        command("fullscreen toggle nope"),
        Command::Fullscreen {
            mode: Toggle::Toggle,
            global: false,
        }
    );
}

#[test]
fn parses_focus_and_mode_command_families() {
    assert_eq!(command("focus"), Command::Focus);
    assert_eq!(command("focus workspace"), Command::FocusWorkspace);
    assert_eq!(
        command("focus left"),
        Command::FocusDirection(Direction::Left)
    );
    assert_eq!(command("focus parent"), Command::FocusParent);
    assert_eq!(command("focus floating"), Command::FocusFloating);
    assert_eq!(command("focus tiling"), Command::FocusTiling);
    assert_eq!(command("focus mode_toggle"), Command::FocusModeToggle);
    assert_eq!(
        command("mode --pango_markup created SET $destination workspace-7"),
        Command::Mode {
            name: "created".into(),
            pango_markup: true,
            subcommand: Some(Box::new(Command::Set {
                name: "$destination".into(),
                value: "workspace-7".into(),
            })),
        }
    );
    assert_eq!(
        parse("mode --pango_markup")[0]
            .as_ref()
            .unwrap_err()
            .error
            .as_deref(),
        Some("Mode name is missing")
    );
}

#[test]
fn parses_move_and_swap_command_families() {
    assert_eq!(
        command("move right 12 px"),
        Command::MoveDirection {
            direction: Direction::Right,
            pixels: Some(12)
        }
    );
    assert_eq!(
        command("move to workspace number 3:web"),
        Command::MoveToWorkspace {
            target: WorkspaceTarget::Number("3:web".into()),
            auto_back_and_forth: true,
        }
    );
    assert_eq!(
        command("move window to output left"),
        Command::MoveToOutput(OutputTarget::Direction(Direction::Left))
    );
    assert_eq!(
        command("move container output HDMI-A-1"),
        Command::MoveToOutput(OutputTarget::Name("HDMI-A-1".into()))
    );
    for input in [
        "move mark target",
        "move to mark target",
        "move window mark target",
        "move window to mark target",
        "move container mark target",
        "move container to mark target",
    ] {
        assert_eq!(
            command(input),
            Command::MoveToMark("target".into()),
            "{input}"
        );
    }
    assert_eq!(
        command("move workspace to output right"),
        Command::MoveWorkspaceToOutput(OutputTarget::Direction(Direction::Right))
    );
    assert_eq!(
        command("move workspace output DP-1"),
        Command::MoveWorkspaceToOutput(OutputTarget::Name("DP-1".into()))
    );
    assert_eq!(command("move scratchpad"), Command::MoveScratchpad);
    assert_eq!(command("move to scratchpad"), Command::MoveScratchpad);
    assert_eq!(command("scratchpad show"), Command::ScratchpadShow);
    assert_eq!(
        command("swap container with con_id 42"),
        Command::Swap(SwapTarget::ConId("42".into()))
    );
    let parsed = parse("swap container with id 42");
    let id = parsed[0].as_ref().unwrap_err();
    assert_eq!(id.parse_error, Some(true));
    assert_eq!(
        id.error.as_deref(),
        Some("swap container with id is unsupported because X11 window IDs are unavailable")
    );
    assert_eq!(
        parse("swap")[0].as_ref().unwrap_err().error.as_deref(),
        Some("Invalid swap command (expected at least 4 arguments, got 0)")
    );
    for input in [
        "swap window with con_id 42",
        "swap container to con_id 42",
        "swap container with nope 42",
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some("Expected 'swap container with id|con_id|mark <arg>'"),
            "{input}"
        );
    }
}

#[test]
fn parses_layout_and_window_command_families() {
    let stacked = parse("layout stacked");
    assert_eq!(
            stacked[0].as_ref().unwrap_err().error.as_deref(),
            Some("Expected 'layout default|tabbed|stacking|splitv|splith' or 'layout toggle [split|all]' or 'layout toggle [split|tabbed|stacking|splitv|splith] [split|tabbed|stacking|splitv|splith]...'")
        );
    assert_eq!(command("layout default"), Command::LayoutDefault);
    // Sway matches argv[0] and ignores the rest unless it is `toggle`
    // (`sway/sway/commands/layout.c:107-123`). Oracle: command-fuzz
    // family-layout-extra.
    assert_eq!(
        command("layout tabbed oracle_extra"),
        Command::Layout(Layout::Tabbed)
    );
    assert_eq!(command("layout default extra"), Command::LayoutDefault);
    for input in ["layout toggle stacked", "layout toggle garbage junk"] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(LAYOUT_USAGE),
            "{input}"
        );
    }
    assert_eq!(
        command("layout toggle split"),
        Command::LayoutToggle(LayoutToggle::Split)
    );
    assert_eq!(
        command("layout toggle"),
        Command::LayoutToggle(LayoutToggle::Default)
    );
    assert_eq!(
        command("layout toggle all"),
        Command::LayoutToggle(LayoutToggle::All)
    );
    assert_eq!(
        command("layout toggle splitv garbage stacking tabbed"),
        Command::LayoutToggle(LayoutToggle::Cycle(vec![
            LayoutToggleEntry::Layout(Layout::SplitV),
            LayoutToggleEntry::Layout(Layout::Stacked),
            LayoutToggleEntry::Layout(Layout::Tabbed),
        ]))
    );
    assert!(parse("layout toggle stacked")[0].is_err());
    assert_eq!(
        command("layout toggle stacking splitv garbage tabbed"),
        Command::LayoutToggle(LayoutToggle::Cycle(vec![
            LayoutToggleEntry::Layout(Layout::Stacked),
            LayoutToggleEntry::Layout(Layout::SplitV),
            LayoutToggleEntry::Layout(Layout::Tabbed),
        ]))
    );
    assert_eq!(command("split none"), Command::Split(None));
    assert_eq!(
        command("fullscreen enable global"),
        Command::Fullscreen {
            mode: Toggle::Enable,
            global: true
        }
    );
    assert_eq!(
        command("floating toggle"),
        Command::Floating(Toggle::Toggle)
    );
    assert_eq!(
        command("border toggle 10"),
        Command::Border(crate::command::Border {
            style: BorderStyle::Toggle,
            width: Some(10)
        })
    );
}

#[test]
fn parses_workspace_resize_and_reload_command_families() {
    assert_eq!(
        command("workspace next_on_output"),
        Command::Workspace {
            target: WorkspaceTarget::NextOnOutput,
            auto_back_and_forth: true,
        }
    );
    assert_eq!(
        command("workspace number 2:chat"),
        Command::Workspace {
            target: WorkspaceTarget::Number("2:chat".into()),
            auto_back_and_forth: true,
        }
    );
    assert_eq!(command("kill"), Command::Kill);
    assert_eq!(command("kill window"), Command::Kill);
    assert_eq!(command("kill client extra arguments"), Command::Kill);
    assert_eq!(
        command("resize shrink height 10 ppt"),
        Command::Resize {
            grow: false,
            axis: ResizeAxis::Height,
            first: ResizeAmount {
                amount: 10,
                unit: ResizeUnit::PercentagePoints,
            },
            second: None,
        }
    );
    assert_eq!(command("reload"), Command::Reload);
    assert_eq!(
        command("gaps outer all set -10px"),
        Command::Gaps {
            inner: false,
            sides: Sides::ALL,
            all: true,
            operation: crate::command::GapOperation::Set,
            amount: -10,
        }
    );
}

#[test]
fn parses_nop_and_exec_command_families() {
    assert_eq!(command("nop anything is ignored"), Command::Nop);
    assert_eq!(
        command("exec --no-startup-id notify-send 'hello; world'"),
        Command::Exec {
            command: "notify-send 'hello; world'".into(),
            no_startup_id: true,
        }
    );
    assert_eq!(
        command("exec_always echo hi"),
        Command::Exec {
            command: "echo hi".into(),
            no_startup_id: false,
        }
    );
    assert_eq!(
        command("exec --no-startup-identity"),
        Command::Exec {
            command: "--no-startup-identity".into(),
            no_startup_id: false,
        }
    );
}

#[test]
fn splits_chains_outside_quotes() {
    let parsed = parse("focus left, move right; exec echo 'a,b;c'");
    assert_eq!(parsed.len(), 3);
    assert_eq!(
        parsed[0].as_ref().unwrap().command,
        Command::FocusDirection(Direction::Left)
    );
    assert_eq!(
        parsed[1].as_ref().unwrap().command,
        Command::MoveDirection {
            direction: Direction::Right,
            pixels: None
        }
    );
    assert_eq!(
        parsed[2].as_ref().unwrap().command,
        Command::Exec {
            command: "echo 'a,b;c'".into(),
            no_startup_id: false,
        }
    );
}

#[test]
fn comma_keeps_criteria_and_semicolon_starts_a_new_scope() {
    let parsed = parse(r#"[app_id="foo,bar"] focus left, focus right; [app_id="baz"] focus up"#);
    assert_eq!(parsed.len(), 3);
    let criteria = |index: usize| {
        parsed[index]
            .as_ref()
            .unwrap()
            .criteria
            .as_ref()
            .map(crate::criteria::Criteria::raw)
    };
    assert_eq!(criteria(0), Some(r#"[app_id="foo,bar"]"#));
    assert!(parsed[0].as_ref().unwrap().criteria_start);
    assert_eq!(criteria(1), Some(r#"[app_id="foo,bar"]"#));
    assert!(!parsed[1].as_ref().unwrap().criteria_start);
    assert_eq!(criteria(2), Some(r#"[app_id="baz"]"#));
    assert!(parsed[2].as_ref().unwrap().criteria_start);
}

#[test]
fn malformed_criteria_after_semicolon_uses_the_criteria_error() {
    let parsed = parse(r#"[app_id="foo"] nop; [con_id=nope] nop"#);
    assert_eq!(parsed.len(), 2);
    let error = parsed[1].as_ref().unwrap_err();
    assert_eq!(error.parse_error, Some(true));
    assert_eq!(
        error.error.as_deref(),
        Some("The value for 'con_id' should be '__focused__' or numeric")
    );
}

#[test]
fn rejects_invalid_criteria_before_executing_commands() {
    for input in [r#"[bogus=\"x\"] nop"#, r#"[app_id=\"(\"] nop"#, "[] nop"] {
        let error = parse(input).into_iter().next().unwrap().unwrap_err();
        assert_eq!(error.parse_error, Some(true), "{input}");
    }
}

#[test]
fn parses_sway_move_positions() {
    let px = |amount| ResizeAmount {
        amount,
        unit: ResizeUnit::Pixels,
    };
    let ppt = |amount| ResizeAmount {
        amount,
        unit: ResizeUnit::PercentagePoints,
    };
    assert_eq!(
        command("move position 5 px 15px"),
        Command::MovePosition(MovePosition::Coordinates {
            x: px(5),
            y: px(15),
            absolute: false,
        })
    );
    assert_eq!(
        command("move position 20 ppt 30ppt"),
        Command::MovePosition(MovePosition::Coordinates {
            x: ppt(20),
            y: ppt(30),
            absolute: false,
        })
    );
    assert_eq!(
        command("move absolute position center"),
        Command::MovePosition(MovePosition::Center { absolute: true })
    );
    for pointer in ["cursor", "mouse", "pointer"] {
        assert_eq!(
            command(&format!("move position {pointer}")),
            Command::MovePosition(MovePosition::Pointer)
        );
    }
}

#[test]
fn parses_move_no_auto_back_and_forth_only_for_workspace_targets() {
    for input in [
        "move --no-auto-back-and-forth workspace 3",
        "move --no-auto-back-and-forth window to workspace 3",
        "move --NO-AUTO-BACK-AND-FORTH CONTAINER workspace 3",
    ] {
        assert_eq!(
            command(input),
            Command::MoveToWorkspace {
                target: WorkspaceTarget::Name("3".into()),
                auto_back_and_forth: false,
            },
            "{input}"
        );
    }
    for input in [
        "move --no-auto-back-and-forth output right",
        "move --no-auto-back-and-forth mark target",
    ] {
        assert!(parse(input)[0].is_err(), "{input}");
    }
}

#[test]
fn parses_sway_move_distances() {
    for (input, pixels) in [
        ("move left", None),
        ("move left 20", Some(20)),
        ("move left 20 px", Some(20)),
        ("move left 20 PX", Some(20)),
        ("move left 20px", Some(20)),
        ("move left px", Some(0)),
        ("move left -20px", Some(-20)),
        ("move left 25 ppt", Some(25)),
    ] {
        assert_eq!(
            command(input),
            Command::MoveDirection {
                direction: Direction::Left,
                pixels,
            },
            "{input}"
        );
    }
    for input in ["move left 20ppt", "move left 20wat"] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some("Invalid distance specified"),
            "{input}"
        );
    }
}

#[test]
fn parses_sway_resize_set_forms_and_rejects_trailing_junk() {
    let amount = |amount, unit| ResizeAmount { amount, unit };
    for (input, width, height) in [
        (
            "resize set 201 131",
            Some(amount(201, ResizeUnit::Default)),
            Some(amount(131, ResizeUnit::Default)),
        ),
        (
            "resize set width 80 ppt",
            Some(amount(80, ResizeUnit::PercentagePoints)),
            None,
        ),
        (
            "resize set height 200 px",
            None,
            Some(amount(200, ResizeUnit::Pixels)),
        ),
        (
            "resize set 75 ppt 200 px",
            Some(amount(75, ResizeUnit::PercentagePoints)),
            Some(amount(200, ResizeUnit::Pixels)),
        ),
        (
            "resize set 0 ppt 75 ppt",
            Some(amount(0, ResizeUnit::PercentagePoints)),
            Some(amount(75, ResizeUnit::PercentagePoints)),
        ),
        (
            "resize set 75 ppt 0 ppt",
            Some(amount(75, ResizeUnit::PercentagePoints)),
            Some(amount(0, ResizeUnit::PercentagePoints)),
        ),
        (
            "resize set -1 px -2 ppt",
            Some(amount(-1, ResizeUnit::Pixels)),
            Some(amount(-2, ResizeUnit::PercentagePoints)),
        ),
    ] {
        assert_eq!(
            command(input),
            Command::ResizeSet { width, height },
            "{input}"
        );
    }
    for input in [
        "resize set width height 10",
        "resize set 100 px height 200 px junk",
    ] {
        assert!(parse(input)[0].is_err(), "{input}");
    }
}

#[test]
fn parses_sway_resize_adjust_forms() {
    assert_eq!(
        command("resize grow up 10 px or 25 ppt"),
        Command::Resize {
            grow: true,
            axis: ResizeAxis::Up,
            first: ResizeAmount {
                amount: 10,
                unit: ResizeUnit::Pixels,
            },
            second: Some(ResizeAmount {
                amount: 25,
                unit: ResizeUnit::PercentagePoints,
            }),
        }
    );
    assert_eq!(
        command("resize shrink left 10px"),
        Command::Resize {
            grow: false,
            axis: ResizeAxis::Left,
            first: ResizeAmount {
                amount: 10,
                unit: ResizeUnit::Pixels,
            },
            second: None,
        }
    );
    assert_eq!(
        command("resize grow right"),
        Command::Resize {
            grow: true,
            axis: ResizeAxis::Right,
            first: ResizeAmount {
                amount: 10,
                unit: ResizeUnit::Default,
            },
            second: None,
        }
    );
    assert_eq!(
        command("resize grow width 10px or 10ppt"),
        Command::Resize {
            grow: true,
            axis: ResizeAxis::Width,
            first: ResizeAmount {
                amount: 10,
                unit: ResizeUnit::Pixels,
            },
            second: Some(ResizeAmount {
                amount: 10,
                unit: ResizeUnit::PercentagePoints,
            }),
        }
    );
}

#[test]
fn parser_is_case_insensitive() {
    assert_eq!(
        command("FOCUS LEFT"),
        Command::FocusDirection(Direction::Left)
    );
    assert_eq!(
        command("resize GROW width 5 PPT"),
        Command::Resize {
            grow: true,
            axis: ResizeAxis::Width,
            first: ResizeAmount {
                amount: 5,
                unit: ResizeUnit::PercentagePoints,
            },
            second: None,
        }
    );
}

#[test]
fn parses_workspace_names_with_spaces() {
    assert_eq!(
        command("workspace number 3: web browser"),
        Command::Workspace {
            target: WorkspaceTarget::Number("3: web browser".into()),
            auto_back_and_forth: true,
        }
    );
    assert_eq!(
        command("workspace 'mail and chat'"),
        Command::Workspace {
            target: WorkspaceTarget::Name("mail and chat".into()),
            auto_back_and_forth: true,
        }
    );
}

#[test]
fn malformed_and_unknown_commands_are_parse_errors() {
    for input in [
        "focus sideways",
        "resize grow width nope px",
        "frobnicate",
        "[app_id=foo focus left",
        "fullscreen enable global extra",
        "exec",
    ] {
        let error = parse(input).into_iter().next().unwrap().unwrap_err();
        assert!(!error.success, "{input}");
        assert_eq!(error.parse_error, Some(true), "{input}");
        assert!(error.error.is_some(), "{input}");
    }
}

/// Sway dispatches a `mode` subcommand through `mode_handlers` and reports an
/// unknown one as CMD_INVALID (`sway/sway/commands/mode.c:80-84`,
/// `sway/sway/commands.c:175-186`). Only argv[0] of the whole command is
/// never substituted, so a variable may name the subcommand and the refusal
/// without one must not be marked as a refusal of the command name.
#[test]
fn a_mode_subcommand_can_come_from_a_variable() {
    let variables = [("$op".to_owned(), "bindsym".to_owned())];
    let parsed = parse_with_variables("mode resize $op x nop", &variables)
        .remove(0)
        .unwrap()
        .command;
    let Command::Mode {
        name,
        subcommand: Some(subcommand),
        ..
    } = parsed
    else {
        panic!("{parsed:?} is not a mode with a subcommand");
    };
    assert_eq!(name, "resize");
    assert_eq!(
        *subcommand,
        Command::Bind {
            key: "x".into(),
            command: Some("nop".into()),
            keycode: false,
            release: false,
            locked: false,
            inhibited: false,
            no_repeat: false,
            input_device: "*".into(),
        }
    );

    let failure = parse_with_variables("mode resize $op x nop", &[])
        .remove(0)
        .unwrap_err();
    assert!(
        failure.references_variable(),
        "a mode subcommand reads a variable like any other argument"
    );
    assert_eq!(
        failure.resolve(FocusedNode::View).error.as_deref(),
        Some("Unknown/invalid command '$op'")
    );
    // The command name itself is still never substituted.
    let failure = parse_with_variables("$op resize", &[])
        .remove(0)
        .unwrap_err();
    assert!(!failure.references_variable());
}

/// swayward refuses gesture bindings, but sway's `checkarg` runs before its
/// handler (`sway/sway/commands/gesture.c:99-109`), so a short one gets
/// sway's arity error. The names and counts are in the command table only.
#[test]
fn gesture_bindings_report_sways_arity_before_their_refusal() {
    for (input, expected) in [
        (
            "bindgesture",
            "Invalid bindgesture command (expected at least 2 arguments, got 0)",
        ),
        (
            "bindgesture swipe:3:left",
            "Invalid bindgesture command (expected at least 2 arguments, got 1)",
        ),
        (
            "mode resize bindgesture swipe:3:left",
            "Invalid bindgesture command (expected at least 2 arguments, got 1)",
        ),
        (
            "unbindgesture",
            "Invalid unbindgesture command (expected at least 1 argument, got 0)",
        ),
        ("bindgesture swipe:3:left nop", GESTURE_BINDINGS),
        ("unbindgesture swipe:3:left", GESTURE_BINDINGS),
        ("mode resize unbindgesture swipe:3:left", GESTURE_BINDINGS),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(expected),
            "{input}"
        );
    }
}

/// A `mode` subcommand sway's `mode_handlers` lacks is refused even when the
/// top level has it (`sway/sway/commands/mode.c:11-21`).
#[test]
fn only_sways_mode_handlers_are_mode_subcommands() {
    assert_eq!(
        parse("mode resize kill")[0]
            .as_ref()
            .unwrap_err()
            .error
            .as_deref(),
        Some("Unknown/invalid command 'kill'")
    );
    assert!(parse("mode resize SET $a b")[0].is_ok());
}

/// `sway/sway/commands/smart_borders.c:16` compares with `strcmp`, so only
/// sway's own lowercase spelling selects no_gaps; every other value goes
/// through parse_boolean, which means off. The KDL `no-gaps` alias is not a
/// sway command word.
#[test]
fn smart_borders_takes_sways_exact_no_gaps_spelling() {
    assert_eq!(
        command("smart_borders no_gaps"),
        Command::SetLayoutOption(LayoutOption::SmartBorders(SmartBorders::NoGaps))
    );
    for value in ["NO_GAPS", "No_Gaps", "no-gaps", "off", "toggle", "sideways"] {
        assert_eq!(
            command(&format!("smart_borders {value}")),
            Command::SetLayoutOption(LayoutOption::SmartBorders(SmartBorders::Off)),
            "{value}"
        );
    }
    for value in ["on", "yes", "ENABLE"] {
        assert_eq!(
            command(&format!("smart_borders {value}")),
            Command::SetLayoutOption(LayoutOption::SmartBorders(SmartBorders::On)),
            "{value}"
        );
    }
}

/// `get_modifier_mask_by_name` is sway's whole modifier table
/// (`sway/sway/input/keyboard.c:24-50`). swayward's extra KDL aliases are not
/// in it, so a sway command must not take them.
#[test]
fn floating_modifier_takes_sways_modifier_names_only() {
    for (value, modifier) in [
        ("Mod4", Modifier::Super),
        ("super", Modifier::Super),
        ("SUPER", Modifier::Super),
        ("mod1", Modifier::Alt),
        ("Alt", Modifier::Alt),
        ("control", Modifier::Ctrl),
        ("ctrl", Modifier::Ctrl),
        ("shift", Modifier::Shift),
        ("mod3", Modifier::IsoLevel5Shift),
        ("mod5", Modifier::IsoLevel3Shift),
    ] {
        assert_eq!(
            command(&format!("floating_modifier {value}")),
            Command::SetLayoutOption(LayoutOption::FloatingModifier {
                modifier: Some(modifier),
                inverse: false,
            }),
            "{value}"
        );
    }
    // KDL-only aliases, which sway answers as it answers any other word.
    for value in ["logo", "win", "num", "iso_level3_shift", "iso_level5_shift"] {
        assert_eq!(
            parse(&format!("floating_modifier {value}"))[0]
                .as_ref()
                .unwrap_err()
                .error
                .as_deref(),
            Some("Invalid modifier"),
            "{value}"
        );
    }
    // Sway's own names for the two modifiers swayward has no mod key for.
    for value in ["lock", "mod2"] {
        assert!(
            parse(&format!("floating_modifier {value}"))[0]
                .as_ref()
                .unwrap_err()
                .error
                .as_deref()
                .is_some_and(|error| error.contains("lock-modifier mod key")),
            "{value}"
        );
    }
}

/// `force_display_urgency_hint` reads its timeout with strtol, which skips
/// leading whitespace, before sway casts the long to int; but unlike the
/// settings that only test `end`, this one also rejects `errno` and an
/// argument that consumed no digits
/// (`sway/sway/commands/force_display_urgency_hint.c:12-23`).
#[test]
fn urgency_hint_timeout_is_read_with_strtol() {
    for (input, expected) in [
        ("force_display_urgency_hint 500", 500),
        ("force_display_urgency_hint 500ms", 500),
        ("force_display_urgency_hint ' 500'", 500),
        // Negative timeouts are stored as 0.
        ("force_display_urgency_hint -5", 0),
        // In the long range, so no ERANGE; the low 32 bits of the cast are 0.
        ("force_display_urgency_hint 4294967296", 0),
        // The int cast keeps the low 32 bits, as it does on sway's platforms.
        ("force_display_urgency_hint 4294968296", 1000),
    ] {
        assert_eq!(
            command(input),
            Command::SetLayoutOption(LayoutOption::ForceDisplayUrgencyHint(expected)),
            "{input}"
        );
    }

    for input in [
        // Trailing text that is not the "ms" unit.
        "force_display_urgency_hint 500msms",
        // ERANGE: strtol saturates at LONG_MAX and sets errno, which sway tests.
        "force_display_urgency_hint 99999999999999999999",
        "force_display_urgency_hint -99999999999999999999",
        // No digits: strtol leaves `end` at the start, which sway tests.
        "force_display_urgency_hint ms",
        "force_display_urgency_hint nope",
    ] {
        assert!(
            parse(input)[0]
                .as_ref()
                .unwrap_err()
                .error
                .as_deref()
                .is_some_and(|error| error == "timeout integer invalid"),
            "{input}"
        );
    }
}
