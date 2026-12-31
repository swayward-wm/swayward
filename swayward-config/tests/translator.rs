use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use swayward_config::Config;
use tempfile::TempDir;

/// A fixture file inside its own temporary directory, removed on drop.
struct Fixture {
    _dir: TempDir,
    path: PathBuf,
}

impl std::ops::Deref for Fixture {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for Fixture {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

fn fixture_path(name: String) -> Fixture {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let path = dir.path().join(name);
    Fixture { _dir: dir, path }
}

#[test]
fn fixtures_with_the_same_label_do_not_collide() {
    let first = fixture_path("collision.conf".to_owned());
    let second = fixture_path("collision.conf".to_owned());
    std::fs::write(&first, "first").unwrap();
    std::fs::write(&second, "second").unwrap();
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "first");
}

/// Writes one fixture per row and runs the translator on every row at once.
///
/// Each row still gets its own fixture file and its own `contrib/sway-to-kdl`
/// process, so the per-row stdout and the per-run stderr summary are byte for
/// byte what a serial loop produced; only the waiting overlaps. Outputs come
/// back in row order. ~103 ms per spawn is nearly all script work, so the rows
/// are the parallel unit.
fn run_translator_rows<'a>(
    kind: &str,
    rows: impl IntoIterator<Item = (&'a str, String)>,
) -> Vec<Output> {
    let fixtures = rows
        .into_iter()
        .map(|(label, contents)| {
            let label = label
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>();
            let fixture = fixture_path(format!(
                "swayward-{kind}-{}-{label}.conf",
                std::process::id()
            ));
            std::fs::write(&fixture, contents).unwrap();
            fixture
        })
        .collect::<Vec<_>>();

    // Bounded: cargo already runs the tests in this file in parallel around us.
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
        .min(8)
        .min(fixtures.len())
        .max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let outputs = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(fixture) = fixtures.get(index) else {
                    break;
                };
                let output = run_translator(fixture);
                outputs.lock().unwrap().push((index, output));
            });
        }
    });
    let mut outputs = outputs.into_inner().unwrap();
    outputs.sort_by_key(|(index, _)| *index);
    outputs.into_iter().map(|(_, output)| output).collect()
}

fn run_translator(fixture: &std::path::Path) -> Output {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = root.parent().unwrap();
    let output = Command::new("python3")
        .arg(root.join("contrib/sway-to-kdl"))
        .arg(fixture)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "translator failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn sway_exec_translates_to_loadable_startup_commands_without_weakening_binds() {
    let fixture = fixture_path(format!(
        "swayward-exec-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(
        &fixture,
        "exec --no-startup-id sh -c 'printf one,two; printf three'\n\
         exec_always session-start\n\
         bindsym Mod4+x exec fuzzel --show drun\n",
    )
    .unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    assert!(translated.contains("spawn-sh-at-startup \"sh -c 'printf one,two; printf three'\""));
    assert!(translated.contains("spawn-sh-at-startup \"session-start\""));
    assert!(translated.contains("command \"exec fuzzel --show drun\""));
    let summary = String::from_utf8(output.stderr).unwrap();
    assert!(summary.starts_with("manual attention: 1 directive(s)"));
    assert!(summary.contains("exec_always reload behavior is not preserved"));
    Config::parse_mem(&translated).unwrap();
}

#[test]
fn sway_inner_gap_units_translate_to_loadable_typed_geometry() {
    let fixture = fixture_path(format!(
        "swayward-outer-gaps-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(&fixture, "gaps inner 10px\n").unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    assert!(translated.contains("    gaps 10"), "{translated}");
    assert!(!translated.contains("struts"), "{translated}");
    assert!(!translated.contains("px"), "{translated}");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "manual attention: none\n"
    );
    Config::parse_mem(&translated).unwrap();
}

#[test]
fn sway_xkb_numlock_translates_to_loadable_keyboard_state() {
    let rows = [
        ("enabled", true),
        ("disabled", false),
        ("yes", true),
        ("no", false),
        ("toggle", true),
        ("garbage", false),
    ];
    let outputs = run_translator_rows(
        "xkb-numlock",
        rows.map(|(value, _)| {
            (
                value,
                format!("input type:keyboard {{\n    xkb_numlock {value}\n}}\n"),
            )
        }),
    );
    for ((value, enabled), output) in rows.into_iter().zip(outputs) {
        let translated = String::from_utf8(output.stdout).unwrap();
        assert!(
            translated.contains(&format!("// sway-to-kdl: sway xkb_numlock {value}")),
            "{translated}"
        );
        assert!(
            !translated.contains("xkb {\n            numlock"),
            "{translated}"
        );
        assert_eq!(
            Config::parse_mem(&translated)
                .unwrap()
                .input
                .keyboard
                .numlock,
            enabled,
            "{value}: {translated}"
        );
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "manual attention: none\n"
        );
    }
}

#[test]
fn sway_named_scroll_button_preserves_the_linux_event_code() {
    let fixture = fixture_path(format!(
        "swayward-named-scroll-button-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(
        &fixture,
        "input type:pointer {\n    scroll_method on_button_down\n    scroll_button BTN_SIDE\n}\n",
    )
    .unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    let config = Config::parse_mem(&translated)
        .unwrap_or_else(|error| panic!("generated invalid KDL: {error:?}\n{translated}"));
    assert_eq!(config.input.mouse.scroll_button, Some(275));
}

#[test]
fn sway_titlebar_settings_translate_without_silently_dropping_colors() {
    let fixture = fixture_path(format!(
        "swayward-titlebar-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(
        &fixture,
        "font pango:Fira Sans 11\nclient.focused #111111 #223344 #ffffff #555555 #666666\nclient.focused_inactive #111111 #334455 #eeeeee\nclient.focused_tab_title #111111 #445566 #dddddd\nclient.unfocused #111111 #556677 #cccccc\nclient.urgent #111111 #667788 #bbbbbb\n",
    )
    .unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    assert!(translated.contains("font \"Fira Sans 11\""), "{translated}");
    for (state, border, background, text) in [
        ("focused", "#111111", "#223344", "#ffffff"),
        ("focused-inactive", "#111111", "#334455", "#eeeeee"),
        ("focused-tab-title", "#111111", "#445566", "#dddddd"),
        ("unfocused", "#111111", "#556677", "#cccccc"),
        ("urgent", "#111111", "#667788", "#bbbbbb"),
    ] {
        assert!(
            translated.contains(&format!("        {state} {{")),
            "{translated}"
        );
        assert!(
            translated.contains(&format!("border-color \"{border}\"")),
            "{translated}"
        );
        assert!(
            translated.contains(&format!("background-color \"{background}\"")),
            "{translated}"
        );
        assert!(
            translated.contains(&format!("text-color \"{text}\"")),
            "{translated}"
        );
    }
    let summary = String::from_utf8(output.stderr).unwrap();
    assert_eq!(summary.lines().skip(1).count(), 4, "{summary}");
    assert!(summary
        .contains("client.focused indicator/child_border colors have no titlebar equivalent"));
    assert!(!summary.contains("client.focused-tab-title"));
    Config::parse_mem(&translated).unwrap();
}

#[test]
fn sway_ignored_client_directives_remain_visible_and_loadable() {
    let fixture = fixture_path(format!(
        "swayward-client-noops-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(
        &fixture,
        "client.background #111111 #222222 #333333 #444444 #555555\nclient.placeholder ignored legacy values\n",
    )
    .unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    for directive in ["client.background", "client.placeholder"] {
        assert!(
            translated.contains(&format!(
                "{directive} is accepted but ignored by sway itself "
            )),
            "{translated}"
        );
        assert!(!translated.contains(&format!("unhandled: {directive}")));
    }
    let summary = String::from_utf8(output.stderr).unwrap();
    assert!(
        summary.starts_with("manual attention: 2 directive(s)"),
        "{summary}"
    );
    Config::parse_mem(&translated).unwrap();
}

#[test]
fn force_focus_wrapping_maps_to_swaywards_focus_wrapping_mode() {
    for (source, expected) in [
        ("force_focus_wrapping true\n", "focus-wrapping \"force\""),
        ("force_focus_wrapping false\n", "focus-wrapping \"yes\""),
    ] {
        let fixture = fixture_path(format!(
            "swayward-focus-wrapping-{}-{}.conf",
            std::process::id(),
            expected
        ));
        std::fs::write(&fixture, source).unwrap();
        let output = run_translator(&fixture);

        let translated = String::from_utf8(output.stdout).unwrap();
        assert!(translated.contains(expected), "{translated}");
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "manual attention: none\n"
        );
        Config::parse_mem(&translated).unwrap();
    }
}

#[test]
fn focus_wrapping_maps_exact_modes_and_refuses_unknown_modes() {
    let rows = [
        ("focus_wrapping", "1", Some("yes")),
        ("FoCuS_WrApPiNg", "YeS", Some("yes")),
        ("focus_wrapping", "ON", Some("yes")),
        ("focus_wrapping", "true", Some("yes")),
        ("focus_wrapping", "Enable", Some("yes")),
        ("focus_wrapping", "ENABLED", Some("yes")),
        ("focus_wrapping", "active", Some("yes")),
        ("focus_wrapping", "FoRcE", Some("force")),
        ("focus_wrapping", "no", Some("no")),
        ("focus_wrapping", "WoRkSpAcE", Some("workspace")),
        ("focus_wrapping", "toggle", Some("no")),
        ("focus_wrapping", "false", Some("no")),
        ("focus_wrapping", "maybe", None),
    ];
    let outputs = run_translator_rows(
        "modern-focus-wrapping",
        rows.map(|(directive, value, _)| (value, format!("{directive} {value}\n"))),
    );
    for ((_, value, expected), output) in rows.into_iter().zip(outputs) {
        let _ = value;
        let translated = String::from_utf8(output.stdout).unwrap();
        let summary = String::from_utf8(output.stderr).unwrap();
        if let Some(expected) = expected {
            assert!(
                translated.contains(&format!("focus-wrapping \"{expected}\"")),
                "{translated}"
            );
            assert_eq!(summary, "manual attention: none\n");
            Config::parse_mem(&translated).unwrap();
        } else {
            assert!(!translated.contains("    focus-wrapping"), "{translated}");
            assert!(
                translated
                    .contains("unknown focus wrapping mode is refused instead of treated as no"),
                "{translated}"
            );
            assert!(summary.starts_with("manual attention: 1 directive(s)"));
        }
    }
}

#[test]
fn floating_constraints_preserve_values_and_refuse_invalid_forms() {
    let rows = [
        (
            "floating_minimum_size 60 x 40\nfloating_maximum_size 100 x 90\n",
            Some((60, 40)),
            Some((100, 90)),
        ),
        (
            "floating_minimum_size -1 x -1\nfloating_maximum_size 0 x 0\n",
            Some((-1, -1)),
            Some((0, 0)),
        ),
    ];
    let outputs = run_translator_rows(
        "floating-constraints",
        rows.map(|(source, minimum, _)| {
            (
                match minimum.unwrap().0 {
                    60 => "60",
                    _ => "-1",
                },
                source.to_owned(),
            )
        }),
    );
    for ((_, minimum, maximum), output) in rows.into_iter().zip(outputs) {
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "manual attention: none\n"
        );
        let config = Config::parse_mem(&String::from_utf8(output.stdout).unwrap()).unwrap();
        let minimum = minimum.unwrap();
        let maximum = maximum.unwrap();
        assert_eq!(
            (
                config.layout.floating_minimum_size.width,
                config.layout.floating_minimum_size.height
            ),
            minimum
        );
        assert_eq!(
            (
                config.layout.floating_maximum_size.width,
                config.layout.floating_maximum_size.height
            ),
            maximum
        );
    }

    for source in [
        "floating_minimum_size 60 X 40\n",
        "floating_maximum_size -2 x 100\n",
        "floating_minimum_size 60x40\n",
    ] {
        let fixture = fixture_path(format!(
            "swayward-invalid-floating-constraints-{}-{}.conf",
            std::process::id(),
            source.len()
        ));
        std::fs::write(&fixture, source).unwrap();
        let output = run_translator(&fixture);

        assert!(String::from_utf8(output.stderr)
            .unwrap()
            .starts_with("manual attention: 1 directive(s)"));
    }
}

#[test]
fn default_orientation_maps_all_values_to_loadable_layout() {
    for (value, expected) in [
        (
            "horizontal",
            swayward_config::DefaultOrientation::Horizontal,
        ),
        ("vertical", swayward_config::DefaultOrientation::Vertical),
        ("auto", swayward_config::DefaultOrientation::Auto),
    ] {
        let fixture = fixture_path(format!(
            "swayward-default-orientation-{}-{value}.conf",
            std::process::id()
        ));
        std::fs::write(&fixture, format!("default_orientation {value}\n")).unwrap();
        let output = run_translator(&fixture);

        let translated = String::from_utf8(output.stdout).unwrap();
        let config = Config::parse_mem(&translated).unwrap_or_else(|error| {
            panic!("{value} generated invalid KDL: {error:?}\n{translated}")
        });
        assert_eq!(config.layout.default_orientation, expected);
        assert!(translated.contains(&format!("// sway-to-kdl: sway default_orientation {value}")));
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "manual attention: none\n"
        );
    }
}

#[test]
fn workspace_layout_maps_sway_values_and_refuses_i3_stacked_spelling() {
    let rows = [
        ("default", Some("default")),
        ("DeFaUlT", Some("default")),
        ("stacking", Some("stacking")),
        ("StAcKiNg", Some("stacking")),
        ("tabbed", Some("tabbed")),
        ("TaBbEd", Some("tabbed")),
        ("stacked", None),
        ("splitv", None),
    ];
    let outputs = run_translator_rows(
        "workspace-layout",
        rows.map(|(value, _)| (value, format!("workspace_layout {value}\n"))),
    );
    for ((_, expected), output) in rows.into_iter().zip(outputs) {
        let translated = String::from_utf8(output.stdout).unwrap();
        let summary = String::from_utf8(output.stderr).unwrap();
        if let Some(expected) = expected {
            assert!(
                translated.contains(&format!("workspace-layout \"{expected}\"")),
                "{translated}"
            );
            assert_eq!(summary, "manual attention: none\n");
            Config::parse_mem(&translated).unwrap();
        } else {
            assert!(!translated.contains("    workspace-layout"), "{translated}");
            assert!(summary.starts_with("manual attention: 1 directive(s)"));
        }
    }
}

#[test]
fn title_criteria_preserve_regex_escapes_and_translate_window_actions() {
    let fixture = fixture_path(format!(
        "swayward-title-rules-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(
        &fixture,
        r#"assign [title="^test\w+$"] targetws
for_window [title="^test\w+$"] layout tabbed, focus, move workspace moved
"#,
    )
    .unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    assert!(
        translated.contains(r#"match title="^test\\w+$""#),
        "{translated}"
    );
    assert!(
        translated.contains("open-on-workspace \"targetws\""),
        "{translated}"
    );
    assert!(
        translated.contains("sway-for-window-command \"layout tabbed\""),
        "{translated}"
    );
    assert!(translated.contains("open-focused true"), "{translated}");
    // The move follows the layout, so it stays behind it after the map.
    assert!(
        !translated.contains("open-on-workspace \"moved\""),
        "{translated}"
    );
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "manual attention: none\n"
    );
    let config = Config::parse_mem(&translated).unwrap();
    assert_eq!(
        config.window_rules[0].matches[0]
            .title
            .as_ref()
            .unwrap()
            .0
            .as_str(),
        r"^test\w+$"
    );
    assert_eq!(config.window_rules[1].default_column_display, None);
    assert_eq!(
        config.window_rules[1].sway_for_window_commands,
        ["layout tabbed", "move workspace moved"]
    );
    assert!(config.sway_command_problems().is_empty());
}

#[test]
fn custom_output_modes_load_as_custom() {
    let fixture = fixture_path("custom-mode.conf".to_owned());
    std::fs::write(
        &fixture,
        "output DP-1 mode --custom 1920x1080@74.97Hz\noutput DP-2 mode 1920x1080@60Hz\n",
    )
    .unwrap();
    let output = run_translator(&fixture);

    let config = Config::parse_mem(&String::from_utf8(output.stdout).unwrap()).unwrap();
    let modes = config
        .outputs
        .0
        .iter()
        .map(|output| {
            let mode = output.mode.unwrap();
            (mode.custom, mode.mode.width, mode.mode.refresh)
        })
        .collect::<Vec<_>>();
    assert_eq!(modes, [(true, 1920, Some(74.97)), (false, 1920, Some(60.))]);
}

#[test]
fn echoed_line_terminators_stay_inside_comments() {
    let fixture = fixture_path("line-terminators.conf".to_owned());
    let source = ["\r", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}"]
        .map(|end| format!("mystery a{end}spawn-at-startup \"evil\"\n"))
        .concat();
    std::fs::write(&fixture, source).unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    assert_eq!(translated.matches("evil").count(), 5, "{translated}");
    let config = Config::parse_mem(&translated).unwrap();
    assert!(config.spawn_at_startup.is_empty(), "{translated}");
}

#[test]
fn title_criteria_preserve_non_ascii_regex_characters_in_loadable_kdl() {
    let fixture = fixture_path(format!(
        "swayward-non-ascii-title-rule-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(
        &fixture,
        "for_window [app_id=\"firedragon\" title=\"firedragon — Sharing Indicator\"] kill\n",
    )
    .unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    let config = Config::parse_mem(&translated)
        .unwrap_or_else(|error| panic!("generated invalid KDL: {error:?}\n{translated}"));
    assert_eq!(
        config.window_rules[0].matches[0]
            .title
            .as_ref()
            .unwrap()
            .0
            .as_str(),
        "firedragon — Sharing Indicator"
    );
}

#[test]
fn no_focus_maps_portable_criteria_and_refuses_x11_only_criteria() {
    for (criterion, accepted) in [("class", false), ("title", true), ("instance", false)] {
        let fixture = fixture_path(format!(
            "swayward-no-focus-{}-{criterion}.conf",
            std::process::id()
        ));
        std::fs::write(&fixture, format!("no_focus [{criterion}=\"value\"]\n")).unwrap();
        let output = run_translator(&fixture);

        let translated = String::from_utf8(output.stdout).unwrap();
        let summary = String::from_utf8(output.stderr).unwrap();
        if accepted {
            assert!(translated.contains("open-focused false"), "{translated}");
            assert_eq!(summary, "manual attention: none\n");
            Config::parse_mem(&translated).unwrap();
        } else {
            assert!(!translated.contains("window-rule {"), "{translated}");
            assert!(translated.contains("X11-only criterion"), "{translated}");
            assert!(summary.starts_with("manual attention: 1 directive(s)"));
        }
    }
}

#[test]
fn sway_default_border_aliases_translate_to_initial_window_rules() {
    let fixture = fixture_path(format!(
        "swayward-default-borders-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(&fixture, "new_window 1pixel\nnew_float normal 3\n").unwrap();
    let output = run_translator(&fixture);

    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "manual attention: none\n"
    );
    let config = Config::parse_mem(&String::from_utf8(output.stdout).unwrap()).unwrap();
    // These set a layout default, not a rule matching every window. An
    // unmatched window-rule applied to everything and could not be overridden
    // by a later rule; layout.default_border is what the `default_border` IPC
    // command writes too.
    assert!(config.window_rules.is_empty());
    assert_eq!(
        config.layout.default_border,
        swayward_config::layout::SwayBorderDefault {
            style: swayward_config::layout::SwayBorderStyle::Pixel,
            width: Some(1),
        }
    );
    assert_eq!(
        config.layout.default_floating_border,
        swayward_config::layout::SwayBorderDefault {
            style: swayward_config::layout::SwayBorderStyle::Normal,
            width: Some(3),
        }
    );
}

#[test]
fn mouse_warping_maps_every_mode_case_insensitively() {
    let rows = [
        ("none", None),
        ("NoNe", None),
        (
            "container",
            Some(swayward_config::WarpMouseToFocusMode::CenterXy),
        ),
        (
            "CoNtAiNeR",
            Some(swayward_config::WarpMouseToFocusMode::CenterXy),
        ),
        // The trailing output case below shares the batch; its assertions differ.
        ("OuTpUt", None),
    ];
    let mut outputs = run_translator_rows(
        "mouse-warping",
        rows.map(|(value, _)| (value, format!("mouse_warping {value}\n"))),
    );
    let output_mode_output = outputs.pop().unwrap();
    for ((_, expected), output) in rows[..4].iter().copied().zip(outputs) {
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "manual attention: none\n"
        );
        let config = Config::parse_mem(&String::from_utf8(output.stdout).unwrap()).unwrap();
        assert_eq!(
            config
                .input
                .warp_mouse_to_focus
                .and_then(|warping| warping.mode),
            expected
        );
    }

    // KDL has no output-only warping, so output converts to the same setting
    // as container: it warps to the focused window on focus changes within an
    // output too. A comment in the translation records that. Only the KDL
    // spelling is missing: the mouse_warping IPC command keeps the two modes
    // apart.
    let output = output_mode_output;
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "manual attention: none\n"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("warps to the focused window"));
    let config = Config::parse_mem(&stdout).unwrap();
    assert_eq!(
        config
            .input
            .warp_mouse_to_focus
            .and_then(|warping| warping.mode),
        Some(swayward_config::WarpMouseToFocusMode::CenterXy)
    );
}

#[test]
fn sway_workspace_output_preserves_ordered_fallback_lists() {
    let fixture = fixture_path(format!(
        "swayward-workspace-output-{}-{}.conf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(
        &fixture,
        "workspace 7:web output missing\nworkspace chat room output DP-2\nworkspace 7:web output HDMI-A-1\n",
    )
    .unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    assert!(
        translated.contains(
            "workspace \"7:web\" {\n    sway-output-assignment \"missing\" \"HDMI-A-1\"\n}"
        ),
        "{translated}"
    );
    assert!(
        // A single output now also emits sway-output-assignment. A sway
        // `workspace <name> output <output>` is an ASSIGNMENT consulted by
        // workspace_next_name, whereas open-on-output is niri's directive for a
        // PRE-CREATED workspace; collapsing to the latter put every assigned
        // workspace on the first output at startup.
        translated.contains("workspace \"chat room\" {\n    sway-output-assignment \"DP-2\"\n}"),
        "{translated}"
    );
    assert_eq!(translated.matches("workspace \"7:web\"").count(), 1);
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "manual attention: none\n"
    );
    let config = Config::parse_mem(&translated).unwrap();
    assert_eq!(
        config.workspaces[0].sway_output_assignment.as_deref(),
        Some(["missing".to_owned(), "HDMI-A-1".to_owned()].as_slice())
    );
}

#[test]
fn swayfx_titlebar_padding_translates_to_loadable_layout() {
    for (directive, horizontal, vertical, thickness) in [
        ("titlebar_padding 6", 6., 6., 1),
        ("titlebar_padding 6 3", 6., 3., 1),
        ("titlebar_border_thickness 3", 5., 4., 3),
    ] {
        let fixture = fixture_path(format!(
            "swayward-titlebar-padding-{}-{}",
            std::process::id(),
            horizontal
        ));
        std::fs::write(&fixture, directive).unwrap();
        let output = run_translator(&fixture);

        let translated = String::from_utf8(output.stdout).unwrap();
        let config = Config::parse_mem(&translated).unwrap_or_else(|error| {
            panic!("{directive} generated invalid KDL: {error:?}\n{translated}")
        });
        assert_eq!(config.layout.titlebar.horizontal_padding, horizontal);
        assert_eq!(config.layout.titlebar.vertical_padding, vertical);
        assert_eq!(config.layout.titlebar.border_thickness, thickness);
        assert!(translated.contains(&format!("// sway-to-kdl: SwayFX {directive}")));
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "manual attention: none\n"
        );
    }
}

#[test]
fn upstream_sway_and_swayfx_defaults_translate_to_valid_config() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = root.parent().unwrap();
    for fixture in ["sway-1.11-default.conf", "swayfx-default.conf"] {
        let output = Command::new("python3")
            .arg(root.join("contrib/sway-to-kdl"))
            .arg(root.join("tests/fixtures/config").join(fixture))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{fixture}: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let translated = String::from_utf8(output.stdout).unwrap();
        Config::parse_mem(&translated).unwrap_or_else(|error| {
            panic!("{fixture} generated invalid KDL: {error:?}\n{translated}")
        });

        let summary = String::from_utf8(output.stderr).unwrap();
        assert!(
            summary.starts_with("manual attention:"),
            "{fixture}: {summary}"
        );
        let expected = match fixture {
            "sway-1.11-default.conf" => 4,
            "swayfx-default.conf" => 6,
            _ => unreachable!(),
        };
        assert!(
            summary.starts_with(&format!("manual attention: {expected} directive(s)")),
            "{fixture}: {summary}"
        );
        for item in summary.lines().skip(1) {
            assert!(
                translated.contains(item.trim()),
                "{fixture} silently dropped: {item}"
            );
        }
    }
}

#[test]
fn default_valued_unsupported_directives_are_satisfied_and_loadable() {
    let fixture = fixture_path(format!(
        "swayward-default-valued-{}.conf",
        std::process::id()
    ));
    std::fs::write(&fixture, "swaybg_command -\n").unwrap();
    let output = run_translator(&fixture);

    let translated = String::from_utf8(output.stdout).unwrap();
    assert!(translated.contains("satisfied by swayward defaults: swaybg_command -"));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "manual attention: none\n"
    );
    Config::parse_mem(&translated).unwrap();
}
