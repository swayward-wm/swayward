use super::settings::atoi;
use super::*;

#[test]
fn toggle_maps_to_off_like_sway() {
    assert_eq!(
        parse_one("smart_borders toggle"),
        Ok(Command::SetLayoutOption(LayoutOption::SmartBorders(
            SmartBorders::Off
        )))
    );
}

#[test]
fn workspace_numbers_must_start_with_a_digit() {
    for input in [
        "workspace number named",
        "move to workspace number named",
        "rename workspace number named to 2",
    ] {
        assert_eq!(
            parse_one(input),
            Err("Invalid workspace number 'named'".into()),
            "{input}"
        );
    }
    assert_eq!(
        parse_one("workspace number"),
        Err("Expected workspace number".into())
    );
    assert_eq!(
        parse_one(r#"workspace number "3:third""#),
        Ok(Command::Workspace {
            target: WorkspaceTarget::Number("3:third".into()),
            auto_back_and_forth: true,
        })
    );
}

#[test]
fn malformed_command_errors_match_sway() {
    for (input, expected) in [
        (r#"[app_id="foot" focus"#, "Token 'focus' is not recognized"),
        (
            "workspace",
            "Invalid workspace command (expected at least 1 argument, got 0)",
        ),
        (
            "layout",
            "Invalid layout command (expected at least 1 argument, got 0)",
        ),
        ("layout invalid", LAYOUT_USAGE),
        ("focus invalid", FOCUS_USAGE),
        ("move invalid", MOVE_USAGE),
    ] {
        assert_eq!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some(expected),
            "{input}"
        );
    }
}

#[test]
fn nul_starts_a_new_command_like_sway() {
    let parsed = parse("nop before\0after");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].as_ref().unwrap().command, Command::Nop);
    assert_eq!(
        parsed[1].as_ref().unwrap_err().error.as_deref(),
        Some("Unknown/invalid command 'after'")
    );
}

#[test]
fn unterminated_nop_argument_is_ignored_like_sway() {
    let parsed = parse("nop \"unterminated");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].as_ref().unwrap().command, Command::Nop);
}

#[test]
fn unterminated_quotes_are_tokenized_like_sway() {
    assert_eq!(words("reload \"unterminated"), ["reload", "unterminated"]);
    assert_eq!(
        words("set 'unterminated value"),
        ["set", "unterminated value"]
    );
    assert_eq!(words("focus \\"), ["focus", "\\"]);

    for input in [
        "reload \"unterminated",
        "floating_maximum_size \"unterminated",
        "set \"unterminated",
    ] {
        assert_ne!(
            parse(input)[0].as_ref().unwrap_err().error.as_deref(),
            Some("unterminated quote"),
            "{input}"
        );
    }
}

#[test]
fn comma_does_not_start_new_criteria() {
    for (input, command) in [
        ("floating enable, [title=x] kill", "[title=x]"),
        ("[app_id=x] kill, [app_id=y] kill", "[app_id=y]"),
    ] {
        let parsed = parse(input);
        assert_eq!(parsed.len(), 2, "{input}");
        assert_eq!(
            parsed[1],
            Err(parse_error(format!("Unknown/invalid command '{command}'"))),
            "{input}"
        );
    }
}

#[test]
fn strips_outer_quotes_from_a_single_exec_argument() {
    for (input, expected) in [
        (r#"exec "foot -e htop""#, "foot -e htop"),
        ("exec 'a b'", "a b"),
        (r#"exec foo "bar baz""#, r#"foo "bar baz""#),
    ] {
        assert_eq!(
            parse_one(input),
            Ok(Command::Exec {
                command: expected.into(),
                no_startup_id: false,
            }),
            "{input}"
        );
    }
}

#[test]
fn assign_parses_sway_targets() {
    for (input, expected) in [
        (
            r#"assign [app_id="^term$"] workspace 7: target"#,
            AssignmentTarget::Workspace("7: target".into()),
        ),
        (
            r#"assign [app_id="^term$"] → number 7: target"#,
            AssignmentTarget::WorkspaceNumber("7: target".into()),
        ),
        (
            r#"assign [app_id="^term$"] output HDMI-A-1"#,
            AssignmentTarget::Output("HDMI-A-1".into()),
        ),
    ] {
        let Command::Assign { criteria, target } = parse_one(input).unwrap() else {
            panic!("expected assign command");
        };
        assert_eq!(criteria, r#"[app_id="^term$"]"#);
        assert_eq!(target, expected);
    }
}

#[test]
fn no_focus_parses_native_wayland_criteria() {
    assert!(matches!(
        parse_one(r#"no_focus [app_id="^term$" title="dialog"]"#),
        Ok(Command::NoFocus { criteria }) if criteria == r#"[app_id="^term$" title="dialog"]"#
    ));
}

#[test]
fn runtime_map_rules_reject_x11_only_criteria() {
    for (field, value) in [
        ("class", "value"),
        ("instance", "value"),
        ("id", "42"),
        ("window_role", "value"),
        ("window_type", "dialog"),
    ] {
        for command in [
            format!("assign [{field}={value}] workspace 2"),
            format!("no_focus [{field}={value}]"),
        ] {
            // `Criteria::parse` rejects these selectors itself and names
            // the offending field, so a rule command inherits that error
            // rather than restating it less precisely.
            assert_eq!(
                parse_one(&command).unwrap_err(),
                format!("X11-only criterion '{field}' is unsupported"),
                "{command}"
            );
        }
    }
}

#[test]
fn runtime_map_rules_reject_missing_or_invalid_arguments() {
    assert!(parse_one("assign [app_id=term]").is_err());
    assert!(parse_one("assign [app_id=term] number named").is_err());
    // Sway's no_focus reads argv[0] only (`sway/sway/commands/no_focus.c`).
    assert!(matches!(
        parse_one("no_focus [app_id=term] trailing"),
        Ok(Command::NoFocus { criteria }) if criteria == "[app_id=term]"
    ));
}

#[test]
fn output_parses_chained_core_actions_and_power() {
    let parsed = parse_output_command(&[
        "HDMI-A-1",
        "scale",
        "1.5",
        "transform",
        "90",
        "position",
        "10,20",
        "mode",
        "1920",
        "1080",
    ])
    .unwrap();
    let Command::Output { target, actions } = parsed else {
        panic!("expected output command")
    };
    assert_eq!(target, "HDMI-A-1");
    assert_eq!(
        actions,
        [
            crate::OutputAction::Scale {
                scale: crate::ScaleToSet::Specific(1.5),
            },
            crate::OutputAction::Transform {
                transform: crate::Transform::_270,
            },
            crate::OutputAction::Position {
                position: crate::PositionToSet::Specific(crate::ConfiguredPosition {
                    x: 10,
                    y: 20,
                }),
            },
            crate::OutputAction::Mode {
                mode: crate::ModeToSet::Specific(crate::ConfiguredMode {
                    width: 1920,
                    height: 1080,
                    refresh: None,
                }),
            },
        ]
    );
    assert!(matches!(
        parse_output_command(&["*", "power", "off"]),
        Ok(Command::Output { actions, .. })
            if actions == [crate::OutputAction::Power { power: Toggle::Disable }]
    ));
    assert_eq!(
        parse_output_command(&["*", "dpms", "toggle"]),
        Err("Cannot apply toggle to all outputs".into())
    );
    assert!(matches!(
        parse_output_command(&["HDMI-A-1", "toggle", "scale", "2"]),
        Ok(Command::Output { actions, .. })
            if actions == [
                crate::OutputAction::Toggle,
                crate::OutputAction::Scale { scale: crate::ScaleToSet::Specific(2.) },
            ]
    ));
    // `sway/sway/commands/output/toggle.c:12-15`; the full stop is sway's.
    assert_eq!(
        parse_output_command(&["*", "toggle"]),
        Err("Cannot apply toggle to all outputs.".into())
    );
    // Sway stores whatever strtof reads; -1 is its unset sentinel and any
    // other value that is not positive selects the default scale
    // (`sway/sway/commands/output/scale.c`, `sway/sway/config/output.c`).
    for value in ["NaN", "0", "-2"] {
        assert!(matches!(
            parse_output_command(&["HDMI-A-1", "scale", value]),
            Ok(Command::Output { actions, .. })
                if actions == [crate::OutputAction::Scale { scale: crate::ScaleToSet::Automatic }]
        ));
    }
    assert!(matches!(
        parse_output_command(&["*", "scale", "-1"]),
        Ok(Command::Output { actions, .. }) if actions.is_empty()
    ));
    for value in ["inf", "1x"] {
        assert_eq!(
            parse_output_command(&["HDMI-A-1", "scale", value]),
            Err("Invalid scale.".into())
        );
    }
    assert!(matches!(
        parse_output_command(&["HDMI-A-1", "mode", "1920x1080@60hz"]),
        Ok(Command::Output { .. })
    ));
}

/// Sway accepts `t` as the toggle alias and `n` as the none alias, and
/// compares every split argument case-insensitively with `strcasecmp`
/// (`sway/sway/commands/split.c:54-82`). The rejection text is sway's too.
#[test]
fn split_accepts_sways_aliases_and_rejects_with_sways_message() {
    for (argument, expected) in [
        ("t", Some(Layout::ToggleSplit)),
        ("T", Some(Layout::ToggleSplit)),
        ("toggle", Some(Layout::ToggleSplit)),
        ("h", Some(Layout::SplitH)),
        ("vertical", Some(Layout::SplitV)),
        ("n", None),
        ("none", None),
    ] {
        assert_eq!(
            parse_split(&[argument]),
            Ok(Command::Split(expected)),
            "split {argument} must parse like sway"
        );
    }

    assert_eq!(
        parse_split(&["sideways"]),
        Err(ParseError::failure(
            "Invalid split command (expected either horizontal or vertical)."
        )),
        "sway reports this exact text for an unknown split argument"
    );
}

fn parse_ok(input: &str) -> Command {
    match parse_one(input) {
        Ok(command) => command,
        Err(error) => panic!("{input:?} rejected: {error}"),
    }
}

/// Sway dispatches on argument count: two arguments are the defaults form,
/// four are the runtime form (`sway/sway/commands/gaps.c:205-223`). They
/// must produce different commands, because they write different state.
#[test]
fn gaps_argument_count_selects_the_form() {
    assert_eq!(
        parse_ok("gaps inner 10"),
        Command::GapsDefaults {
            inner: true,
            sides: Sides::NONE,
            amount: 10,
        }
    );
    assert_eq!(
        parse_ok("gaps inner all set 10"),
        Command::Gaps {
            inner: true,
            sides: Sides::NONE,
            all: true,
            operation: GapOperation::Set,
            amount: 10,
        }
    );
}

/// Every kind spelling sway accepts, in both forms. `horizontal` and
/// `vertical` select side pairs (`sway/sway/commands/gaps.c:62-84`).
#[test]
fn gaps_accepts_every_sway_kind_in_both_forms() {
    // [left, right, top, bottom]
    for (kind, expected_inner, expected_sides) in [
        ("inner", true, [false; 4]),
        ("outer", false, [true; 4]),
        ("horizontal", false, [true, true, false, false]),
        ("vertical", false, [false, false, true, true]),
        ("left", false, [true, false, false, false]),
        ("right", false, [false, true, false, false]),
        ("top", false, [false, false, true, false]),
        ("bottom", false, [false, false, false, true]),
    ] {
        let Command::GapsDefaults {
            inner,
            sides,
            amount,
        } = parse_ok(&format!("gaps {kind} 5"))
        else {
            panic!("expected defaults form: {kind}");
        };
        assert_eq!(inner, expected_inner, "defaults form: {kind}");
        assert_eq!(amount, 5, "defaults form: {kind}");
        assert_eq!(
            [sides.left(), sides.right(), sides.top(), sides.bottom()],
            expected_sides,
            "defaults form: {kind}"
        );
        assert_eq!(
            parse_ok(&format!("gaps {kind} current set 5")),
            Command::Gaps {
                inner,
                sides,
                all: false,
                operation: GapOperation::Set,
                amount: 5,
            },
            "runtime form: {kind}"
        );
        // Sway compares with strcasecmp throughout.
        assert_eq!(
            parse_ok(&format!("gaps {} 5", kind.to_uppercase())),
            Command::GapsDefaults {
                inner,
                sides,
                amount: 5
            },
            "case-insensitive: {kind}"
        );
    }
}

/// Sway parses the amount with `strtol` and permits a `px` suffix in
/// `cmd_gaps` (`sway/sway/commands/gaps.c:55-58`), including negatives for
/// outer gaps.
#[test]
fn gaps_amount_accepts_px_suffix_negatives_and_sway_overflow() {
    assert_eq!(
        parse_ok("gaps outer -3"),
        Command::GapsDefaults {
            inner: false,
            sides: Sides::ALL,
            amount: -3,
        }
    );
    assert_eq!(
        parse_ok("gaps inner 12px"),
        Command::GapsDefaults {
            inner: true,
            sides: Sides::NONE,
            amount: 12,
        }
    );
    assert_eq!(
        parse_ok("gaps inner current set 2147483648"),
        Command::Gaps {
            inner: true,
            sides: Sides::NONE,
            all: false,
            operation: GapOperation::Set,
            amount: i32::MIN,
        }
    );
    assert!(parse_one("gaps inner 12em").is_err());
    // Oracle: state/settings_gaps_amount_parse. strtol with no digits is
    // 0 and leaves the whole input, so a bare `px` is accepted; a sign is
    // allowed; past the long range strtol saturates, and the int
    // conversion keeps the low 32 bits (`sway/sway/commands/gaps.c:55-58`).
    for (input, amount) in [
        ("gaps inner px", 0),
        ("gaps outer +7PX", 7),
        ("gaps inner 99999999999999999999", -1),
    ] {
        let Command::GapsDefaults { amount: parsed, .. } = parse_ok(input) else {
            panic!("{input} did not parse as gaps defaults");
        };
        assert_eq!(parsed, amount, "{input}");
    }
}

/// Sway names the expectation it was testing, and names both when the
/// argument count matches neither form
/// (`sway/sway/commands/gaps.c:205-223`).
#[test]
fn gaps_rejections_use_sways_text() {
    assert_eq!(
        parse_one("gaps inner").unwrap_err(),
        "Invalid gaps command (expected at least 2 arguments, got 1)"
    );
    assert_eq!(
        parse_one("gaps bogus 10").unwrap_err(),
        format!("Expected {GAPS_EXPECTED_DEFAULTS}")
    );
    assert_eq!(
        parse_one("gaps inner sometimes set 10").unwrap_err(),
        format!("Expected {GAPS_EXPECTED_RUNTIME}")
    );
    assert_eq!(
        parse_one("gaps inner all set 10 extra").unwrap_err(),
        format!("Expected {GAPS_EXPECTED_RUNTIME} or {GAPS_EXPECTED_DEFAULTS}")
    );
}

/// `workspace <name> gaps <kind> <px>`
/// (`sway/sway/commands/workspace.c:57-117`).
#[test]
fn workspace_gaps_parses_with_the_name_before_the_keyword() {
    assert_eq!(
        parse_ok("workspace roomy gaps inner 45"),
        Command::WorkspaceGaps {
            name: "roomy".into(),
            inner: true,
            sides: Sides::NONE,
            amount: 45,
        }
    );
    // Sway joins everything before the keyword into the name.
    assert_eq!(
        parse_ok("workspace my space gaps outer 3"),
        Command::WorkspaceGaps {
            name: "my space".into(),
            inner: false,
            sides: Sides::ALL,
            amount: 3,
        }
    );
    // A leading `gaps` is the top-level command, not a workspace name.
    assert!(matches!(
        parse_ok("gaps inner 10"),
        Command::GapsDefaults { .. }
    ));
    // Sway's workspace-gaps amount takes no suffix
    // (`sway/sway/commands/workspace.c:76-80`).
    assert!(parse_one("workspace roomy gaps inner 45px").is_err());
}

/// Sway collects every word after `output` as a separate entry
/// (`sway/sway/commands/workspace.c:153-155`).
#[test]
fn workspace_output_assignment_keeps_the_output_list() {
    assert_eq!(
        parse_ok("workspace 7 output DP-1 HDMI-A-1"),
        Command::AssignWorkspace {
            target: WorkspaceTarget::Name("7".into()),
            outputs: vec!["DP-1".into(), "HDMI-A-1".into()],
        }
    );
    assert_eq!(
        parse_ok("workspace 7 output DP-1"),
        Command::AssignWorkspace {
            target: WorkspaceTarget::Name("7".into()),
            outputs: vec!["DP-1".into()],
        }
    );
}

#[test]
fn raw_tail_parsers_survive_multibyte_whitespace_after_empty_quotes() {
    for input in [
        "''\u{3000}exec foo",
        "''''''''''\u{3000}exec_always foo",
        "''''''\u{3000}no_focus [app_id=x]",
        "''\u{3000}for_window [app_id=x] kill",
        "''\u{3000}assign [app_id=x] 1",
    ] {
        let results = parse(input);
        assert!(
            results.iter().all(Result::is_err),
            "{input:?} must not dispatch through a mangled raw tail: {results:?}"
        );
    }
    // Sway splits argv on ASCII whitespace only and never unquotes argv[0]
    // (sway/common/stringop.c:92-140, sway/sway/commands.c:264-277).
    assert_eq!(
        parse("''\u{3000}exec foo"),
        vec![Err(parse_error("Unknown/invalid command '''\u{3000}exec'"))]
    );
}

/// Deterministic sweep over short strings from an alphabet that mixes command
/// names, quotes, separators and multibyte whitespace. Untrusted IPC input
/// must never panic the parser.
#[test]
fn mixed_multibyte_command_text_never_panics() {
    const PIECES: &[&str] = &[
        "exec",
        "exec_always",
        "for_window",
        "assign",
        "no_focus",
        "move",
        "resize",
        "opacity",
        "client.focused",
        "gaps",
        "output",
        "workspace",
        "mark",
        "set",
        "$a",
        "'",
        "\"",
        "''",
        " ",
        "\u{3000}",
        "\u{a0}",
        "\u{2003}",
        "é",
        "日",
        "[",
        "]",
        "=",
        "app_id",
        ";",
        ",",
        "\\",
        "px",
        "ppt",
        "1",
        "-",
        "x",
    ];
    let variables = [("$a".to_owned(), "x".to_owned())];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..200_000 {
        let mut input = String::new();
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let len = (state % 7) as usize + 1;
        for _ in 0..len {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            input.push_str(PIECES[(state % PIECES.len() as u64) as usize]);
        }
        let _ = parse(&input);
        let _ = parse_with_variables(&input, &variables);
    }
}

/// Oracle: command-fuzz argv0-single-quoted-focus,
/// argv0-double-quoted-workspace, argv0-quoted-kill, argv0-quoted-nop,
/// argv0-quoted-mode and argv0-quoted-set. Sway strips quotes from argv[1..]
/// only and looks argv[0] up verbatim (sway/sway/commands.c:264-277).
#[test]
fn quoted_command_names_are_unknown_commands() {
    for (input, name) in [
        ("'focus' left", "'focus'"),
        ("\"workspace\" oracle-quoted", "\"workspace\""),
        ("\"kill\"", "\"kill\""),
        ("'nop' oracle", "'nop'"),
        ("\"mode\" default", "\"mode\""),
        ("\"set\" $oracle value", "\"set\""),
        ("\"exec\" true", "\"exec\""),
    ] {
        assert_eq!(
            parse(input),
            vec![Err(parse_error(format!(
                "Unknown/invalid command '{name}'"
            )))],
            "{input}"
        );
        assert_eq!(
            parse_with_variables(input, &[("$oracle".into(), "x".into())]),
            vec![Err(ParseError::unknown_command(format!(
                "Unknown/invalid command '{name}'"
            ))
            .into_failure_reply())],
            "{input} with variables"
        );
    }
    // Quotes inside later arguments are still stripped.
    assert_eq!(
        parse("workspace \"oracle quoted\""),
        parse("workspace 'oracle quoted'")
    );
}

#[test]
fn atoi_reads_a_leading_signed_integer_like_c() {
    for (input, expected) in [
        ("7", 7),
        ("7px", 7),
        ("  -3", -3),
        ("+4", 4),
        ("abc", 0),
        ("", 0),
        ("-", 0),
        ("99999999999", i32::MAX),
        ("-99999999999", i32::MIN),
    ] {
        assert_eq!(atoi(input), expected, "{input:?}");
    }
}

/// Every command in the table has a handler: none falls through to the
/// unknown-command error, whatever its arguments.
#[test]
fn every_listed_command_has_a_handler() {
    for name in super::spec::names() {
        for args in [&[][..], &["oracle"], &["oracle", "oracle", "oracle"]] {
            let input = format!("{name} {}", args.join(" "));
            if let Err(error) = parse_one(&input) {
                assert!(
                    !error.starts_with(&format!("Unknown/invalid command '{name}'")),
                    "{input}: {error}"
                );
            }
        }
    }
}

/// Oracle: random-v2 seeds 1018, 1144, 1188. With a variable defined, `exec`
/// keeps its raw quoted arguments, which sway expands one by one and joins with
/// spaces (`sway/sway/commands.c:265-285`,
/// `sway/sway/commands/exec_always.c:40-44`).
#[test]
fn exec_keeps_quotes_when_variables_are_defined() {
    let variables = [("$oracle".to_owned(), "value".to_owned())];
    for (input, expected) in [
        (
            "exec foot --app-id=x sh -c 'sleep 300'",
            "foot --app-id=x sh -c 'sleep 300'",
        ),
        ("exec sh -c 'echo $oracle'", "sh -c 'echo value'"),
        ("exec_always   a  \"b  c\" $oracle", "a \"b  c\" value"),
        ("exec '$oracle -x'", "value -x"),
    ] {
        let parsed = parse_with_variables(input, &variables);
        let Some(Ok(ParsedCommand {
            command: Command::Exec { command, .. },
            ..
        })) = parsed.first()
        else {
            panic!("{input}: {parsed:?}");
        };
        assert_eq!(command, expected, "{input}");
    }
}

/// A rejection whose kind depends on the focus does not end the list at
/// parse time. Sway stops only on CMD_INVALID (`sway/sway/commands.c:295-299`),
/// and `opacity bogus` is CMD_FAILURE without a container, so the command
/// after it must still be there for dispatch to run.
#[test]
fn a_focus_dependent_rejection_keeps_the_rest_of_the_list() {
    let parsed = parse_with_variables("opacity bogus; focus child", &[]);
    let [Err(failure), Ok(next)] = parsed.as_slice() else {
        panic!("expected a rejection followed by a command: {parsed:?}");
    };
    assert_eq!(next.command, parse_one("focus child").unwrap());
    let no_container = failure.clone().resolve(FocusedNode::Nothing);
    assert_eq!(no_container.error.as_deref(), Some("No current container"));
    assert_eq!(no_container.parse_error, Some(false));
    let view = failure.clone().resolve(FocusedNode::View);
    assert_eq!(view.parse_error, Some(true));

    // `parse` resolves as if a view were focused, so it stops there.
    assert_eq!(parse("opacity bogus; focus child").len(), 1);
}

/// Sway strips the quotes of an argument that starts with one and leaves any
/// other alone (`sway/sway/commands.c:264-273`).
#[test]
fn only_arguments_that_start_with_a_quote_lose_their_quotes() {
    for (input, expected) in [
        (
            r#"a [title="Foo Bar"] b"#,
            &["a", r#"[title="Foo Bar"]"#, "b"][..],
        ),
        (r#"a --title="a b""#, &["a", r#"--title="a b""#]),
        (r#"a "b c" 'd e'"#, &["a", "b c", "d e"]),
        (r#"a "'x'""#, &["a", "'x'"]),
        (r#"a "x"'y'z"#, &["a", "xyz"]),
        (r#"a "" ''"#, &["a", "", ""]),
        (r#"a "\"x\"""#, &["a", r#"\"x\""#]),
    ] {
        assert_eq!(sway_argv(input), expected, "{input}");
    }
}

fn title_format(input: &str, variables: &[(String, String)]) -> String {
    match parse_with_variables(input, variables).as_slice() {
        [Ok(ParsedCommand {
            command: Command::TitleFormat(format),
            ..
        })] => format.clone(),
        parsed => panic!("{input}: {parsed:?}"),
    }
}

#[test]
fn quotes_inside_an_argument_are_data() {
    let variables = [("$x".to_owned(), "y".to_owned())];
    for variables in [&[][..], &variables] {
        assert_eq!(
            title_format(r#"title_format <span color="red">%title</span>"#, variables),
            r#"<span color="red">%title</span>"#
        );
        assert_eq!(
            title_format(
                r#"title_format "<span color='red'>%title</span>""#,
                variables
            ),
            // `strip_quotes` drops only the quotes that delimit.
            "<span color='red'>%title</span>"
        );
        let parsed = parse_with_variables(r#"mark "'x'""#, variables);
        assert_eq!(
            parsed[0].as_ref().unwrap().command,
            Command::Mark {
                add: false,
                toggle: false,
                identifier: "'x'".into(),
            }
        );
    }
}

fn bound_command(input: &str, variables: &[(String, String)]) -> String {
    match parse_with_variables(input, variables).as_slice() {
        [Ok(ParsedCommand {
            command:
                Command::Bind {
                    command: Some(command),
                    ..
                },
            ..
        })] => command.clone(),
        parsed => panic!("{input}: {parsed:?}"),
    }
}

/// A runtime `bindsym` stores `join_args` of an argv sway already stripped, so
/// quotes around a whole argument go and quotes inside one stay
/// (`sway/sway/commands.c:264-273`, `sway/sway/commands/bind.c:488`).
#[test]
fn runtime_bindsym_keeps_only_quotes_inside_an_argument() {
    let variables = [("$x".to_owned(), "y".to_owned())];
    for variables in [&[][..], &variables] {
        for (input, expected) in [
            (
                r#"bindsym Mod4+a [title="a b"] focus"#,
                r#"[title="a b"] focus"#,
            ),
            (
                r#"bindsym Mod4+a exec foot --title="a b""#,
                r#"exec foot --title="a b""#,
            ),
            (
                r#"bindsym Mod4+a '[title="a b"] focus'"#,
                r#"[title="a b"] focus"#,
            ),
            (r#"bindsym Mod4+a exec "a b""#, "exec a b"),
            (r#"bindsym Mod4+a "exec a; kill""#, "exec a; kill"),
        ] {
            assert_eq!(bound_command(input, variables), expected, "{input}");
        }
    }
    let parsed = parse(r#"bindsym --input-device="1:2:a b" Mod4+a kill"#);
    assert!(
        matches!(
            &parsed[0],
            Ok(ParsedCommand {
                command: Command::Bind { input_device, .. },
                ..
            }) if input_device == "1:2:a b"
        ),
        "{parsed:?}"
    );
}

/// A defined variable must not change what a rule command that does not use
/// it means.
#[test]
fn rule_commands_keep_quoted_criteria_when_variables_are_defined() {
    let variables = [
        ("$name".to_owned(), "Foo Bar".to_owned()),
        ("$ws".to_owned(), "3: web".to_owned()),
    ];
    for (input, literal) in [
        (
            r#"for_window [title="Foo Bar"] exec sh -c 'sleep 300'"#,
            r#"for_window [title="Foo Bar"] exec sh -c 'sleep 300'"#,
        ),
        (
            r#"for_window [title="$name"] mark "$name""#,
            r#"for_window [title="Foo Bar"] mark "Foo Bar""#,
        ),
        (
            r#"FOR_WINDOW [title="$name"] floating enable"#,
            r#"for_window [title="Foo Bar"] floating enable"#,
        ),
        (
            r#"assign [title="Foo Bar"] workspace "$ws""#,
            r#"assign [title="Foo Bar"] workspace 3: web"#,
        ),
        (
            r#"assign [title="$name"] → number $ws"#,
            r#"assign [title="Foo Bar"] → number 3: web"#,
        ),
        (
            r#"no_focus [title="$name" app_id="a b"]"#,
            r#"no_focus [title="Foo Bar" app_id="a b"]"#,
        ),
    ] {
        let expanded = parse_with_variables(input, &variables);
        assert!(expanded[0].is_ok(), "{input}: {expanded:?}");
        assert_eq!(expanded, parse_with_variables(literal, &[]), "{input}");
    }
}

/// The command that first runs under a new criteria block reports the start
/// of that block, even when a rejected command sits between them.
#[test]
fn a_rejected_command_does_not_hide_the_start_of_its_criteria_block() {
    let starts = |input: &str| {
        parse_with_variables(input, &[])
            .into_iter()
            .map(|parsed| parsed.ok().map(|parsed| parsed.criteria_start))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        starts("[app_id=a] nop; [app_id=b] split bogus, kill, kill"),
        [Some(true), None, Some(true), Some(false)]
    );
    // A rejection inside a block is not a new block.
    assert_eq!(
        starts("[app_id=a] nop, split bogus, kill"),
        [Some(true), None, Some(false)]
    );
    // The block ends with its list.
    assert_eq!(starts("[app_id=a] split bogus; kill"), [None, Some(false)]);
}

#[test]
fn split_commands_iter_yields_each_command_with_its_delimiter() {
    for (input, expected) in [
        ("", &[("", None)][..]),
        ("a", &[("a", None)]),
        (
            "a;b,c\0d",
            &[
                ("a", Some(';')),
                ("b", Some(',')),
                ("c", Some('\0')),
                ("d", None),
            ],
        ),
        ("a;", &[("a", Some(';')), ("", None)]),
        (
            r#"exec "x;y"; b"#,
            &[(r#"exec "x;y""#, Some(';')), (" b", None)],
        ),
        (r"exec x\;y; b", &[(r"exec x\;y", Some(';')), (" b", None)]),
        (
            "[title=\"a;b\" app_id=c,d] kill, e",
            &[("[title=\"a;b\" app_id=c,d] kill", Some(',')), (" e", None)],
        ),
        ("a ] ; b", &[("a ] ", Some(';')), (" b", None)]),
        ("é;ü", &[("é", Some(';')), ("ü", None)]),
    ] {
        assert_eq!(
            split_commands_iter(input).collect::<Vec<_>>(),
            expected,
            "{input:?}"
        );
        assert_eq!(split_commands(input), expected, "{input:?}");
    }
}

#[test]
fn lazy_parsers_match_explicit_expectations_and_collected_wrappers() {
    let variables = [("$x".to_owned(), "left".to_owned())];
    for input in [
        "",
        "focus $x; set $y right; focus $y",
        "[app_id=a] kill, focus left; focus right",
        "[app_id=a kill; focus left",
        "opacity bogus; focus child",
        "bogus_cmd; nop; focus left",
        "nop;;,focus left\0nop",
    ] {
        assert_eq!(
            parse_with_variables_iter(input, &variables).collect::<Vec<_>>(),
            parse_with_variables(input, &variables),
            "{input:?}"
        );
        assert_eq!(
            parse_with_variables_iter(input, &[]).collect::<Vec<_>>(),
            parse_with_variables(input, &[]),
            "{input:?}"
        );
        assert_eq!(
            parse_iter(input).collect::<Vec<_>>(),
            parse(input),
            "{input:?}"
        );
    }

    // Explicit checks for variable carry-forward, criteria boundaries, and
    // raw vs resolved failure handling (independent of the collecting wrappers).
    let set_list: Vec<_> =
        parse_with_variables_iter("focus $x; set $y right; focus $y", &variables)
            .map(|r| r.unwrap().command)
            .collect();
    assert_eq!(
        set_list,
        vec![
            parse_one("focus left").unwrap(),
            parse_one("set $y right").unwrap(),
            parse_one("focus right").unwrap(),
        ]
    );

    let criteria_list: Vec<_> = parse_iter("[app_id=a] kill, focus left; focus right")
        .map(Result::unwrap)
        .collect();
    assert_eq!(criteria_list.len(), 3);
    assert!(criteria_list[0].criteria.is_some());
    assert_eq!(criteria_list[0].criteria, criteria_list[1].criteria);
    assert!(criteria_list[2].criteria.is_none());

    // Raw iterator continues past a command failure, whereas `parse_iter`
    // stops at the first resolved CMD_INVALID.
    let raw_after_err: Vec<_> =
        parse_with_variables_iter("bogus_cmd; nop; focus left", &[]).collect();
    assert_eq!(raw_after_err.len(), 3);
    assert!(raw_after_err[0].is_err());
    assert_eq!(
        raw_after_err[1].as_ref().unwrap().command,
        parse_one("nop").unwrap()
    );
    assert_eq!(
        raw_after_err[2].as_ref().unwrap().command,
        parse_one("focus left").unwrap()
    );
    assert_eq!(parse_iter("bogus_cmd; nop; focus left").count(), 1);

    // Malformed criteria terminates the raw iterator immediately.
    let bad_criteria: Vec<_> =
        parse_with_variables_iter("[app_id=a kill; focus left", &[]).collect();
    assert_eq!(bad_criteria.len(), 1);
    assert!(bad_criteria[0].is_err());
}

/// The iterator owns its copy of the variables, so the caller may change the
/// table while it runs, as dispatch does when a `set` executes.
#[test]
fn parse_with_variables_iter_does_not_borrow_the_variables() {
    let mut variables = vec![("$x".to_owned(), "left".to_owned())];
    let mut parsed = parse_with_variables_iter("focus $x; focus $x", &variables);
    variables.clear();
    let first = parsed.next().unwrap().unwrap().command;
    assert_eq!(first, parse_one("focus left").unwrap());
    assert_eq!(parsed.next().unwrap().unwrap().command, first);
    assert!(parsed.next().is_none());
}

#[test]
fn shared_variable_iterator_carries_set_without_changing_the_source() {
    let variables = Rc::new(vec![("$x".to_owned(), "left".to_owned())]);
    let mut parsed =
        parse_with_shared_variables_iter("set $x right; focus $x", Rc::clone(&variables));

    assert!(parsed.next().unwrap().is_ok());
    assert_eq!(
        parsed.next().unwrap().unwrap().command,
        Command::FocusDirection(Direction::Right)
    );
    assert_eq!(variables.as_slice(), [("$x".to_owned(), "left".to_owned())]);
}

/// A list cut short by CMD_INVALID leaves its tail unsplit and unparsed, so a
/// huge payload behind an unknown command costs nothing.
#[test]
fn lazy_parsing_stops_before_the_tail_after_cmd_invalid() {
    let tail = "nop;".repeat(500_000);
    let input = format!("bogus_cmd;{tail}");

    // Deterministic proof that the lexer does not scan past the first `;`.
    let mut splits = split_commands_iter(&input);
    assert_eq!(splits.next(), Some(("bogus_cmd", Some(';'))));
    assert_eq!(splits.remaining().len(), tail.len());

    let parsed = parse_iter(&input).collect::<Vec<_>>();
    let mut raw = parse_with_variables_iter(&input, &[]);
    let first = raw.next().unwrap().unwrap_err().resolve(FocusedNode::View);
    let [Err(error)] = parsed.as_slice() else {
        panic!("expected one rejection: {}", parsed.len());
    };
    assert_eq!(error.parse_error, Some(true));
    assert_eq!(
        error.error.as_deref(),
        Some("Unknown/invalid command 'bogus_cmd'")
    );
    assert_eq!(&first, error);
}
