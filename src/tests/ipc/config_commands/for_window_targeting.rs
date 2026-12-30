fn for_window_target_run(f: &mut Fixture, command: &str) {
    let outcome = crate::command::execute(f.niri_state(), command);
    assert!(
        outcome.iter().all(|outcome| outcome.success),
        "{command}: {outcome:?}"
    );
}

fn for_window_target_id(f: &mut Fixture, app_id: &str) -> crate::window::mapped::MappedId {
    f.swayward()
        .layout
        .windows()
        .map(|(_, mapped)| mapped)
        .find(|mapped| {
            crate::utils::with_toplevel_role(mapped.toplevel(), |role| {
                role.app_id.as_deref() == Some(app_id)
            })
        })
        .unwrap_or_else(|| panic!("no window {app_id}"))
        .id()
}

const FOR_WINDOW_TARGET_APP_IDS: [&str; 11] = [
    "tiled-a", "tiled-b", "float", "grp-a", "grp-b", "tiled-c", "fs", "scratch", "sg-a", "sg-b",
    "sg-c",
];

/// One of every placement criteria tell apart: tiled views on two
/// workspaces, a standalone floater, the views of a floating split, a
/// fullscreen floater, a hidden scratchpad singleton and a hidden
/// scratchpad group marked `grp`, with `tiled-b` and then `grp-a` urgent.
fn for_window_target_fixture() -> Fixture {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let map = |f: &mut Fixture, app_id: &str| {
        map_test_window(f, client, app_id);
    };
    map(&mut f, "tiled-a");
    map(&mut f, "tiled-b");
    map(&mut f, "float");
    for_window_target_run(&mut f, "floating enable");
    map(&mut f, "grp-a");
    for_window_target_run(&mut f, "floating enable");
    for_window_target_run(&mut f, "split toggle");
    map(&mut f, "grp-b");
    for_window_target_run(&mut f, "workspace 2");
    map(&mut f, "tiled-c");
    map(&mut f, "scratch");
    for_window_target_run(&mut f, "move scratchpad");
    map(&mut f, "fs");
    for_window_target_run(&mut f, "floating enable");
    for_window_target_run(&mut f, "fullscreen enable");
    for_window_target_run(&mut f, "workspace 3");
    for app_id in ["sg-a", "sg-b", "sg-c"] {
        map(&mut f, app_id);
    }
    f.swayward().layout.nest_or_unnest_window_left(None);
    for command in ["focus parent", "mark grp", "move scratchpad"] {
        for_window_target_run(&mut f, command);
    }
    for_window_target_run(&mut f, r#"[app_id="^tiled-b$"] mark --add tb"#);
    for (app_id, secs) in [("tiled-b", 1), ("grp-a", 2)] {
        let id = for_window_target_id(&mut f, app_id);
        f.swayward().layout.with_windows_mut(|mapped, _| {
            if mapped.id() == id {
                mapped.set_urgent_for_test(true, Duration::from_secs(secs));
            }
        });
    }
    f.swayward().layout.verify_invariants();
    f
}

/// The single-window `for_window` path must select the rules a full
/// criteria walk would, for every placement and focus.
#[test]
fn for_window_single_target_matches_the_full_walk() {
    let mut f = for_window_target_fixture();
    let tiled_b = crate::ipc::tree::window_id(for_window_target_id(&mut f, "tiled-b"));
    let rules = [
        r#"[app_id="^tiled-"]"#.to_owned(),
        "[tiling]".to_owned(),
        "[floating]".to_owned(),
        r#"[workspace="^1$"]"#.to_owned(),
        "[workspace=__focused__]".to_owned(),
        "[app_id=__focused__]".to_owned(),
        "[con_id=__focused__]".to_owned(),
        r#"[con_mark="^tb$"]"#.to_owned(),
        r#"[con_mark="^grp$"]"#.to_owned(),
        "[urgent=latest]".to_owned(),
        "[urgent=oldest]".to_owned(),
        r#"[urgent=latest app_id="^tiled-"]"#.to_owned(),
        r#"[title=".*"]"#.to_owned(),
        r#"[floating app_id="^grp-"]"#.to_owned(),
        r#"[tiling app_id="^grp-"]"#.to_owned(),
        format!("[con_id={tiled_b}]"),
        r#"[floating app_id="^fs$"]"#.to_owned(),
        r#"[tiling app_id="^sg-"]"#.to_owned(),
        r#"[floating app_id="^scratch$"]"#.to_owned(),
        r#"[floating app_id="^float$"]"#.to_owned(),
    ];
    f.swayward().for_window = rules
        .iter()
        .map(|rule| {
            (
                crate::criteria::Criteria::parse(rule).unwrap(),
                "nop".to_owned(),
            )
        })
        .collect();

    let mut representative_hits = 0;
    for focused in ["tiled-a", "float", "grp-b", "tiled-c"] {
        for_window_target_run(&mut f, &format!(r#"[app_id="^{focused}$"] focus"#));
        for app_id in FOR_WINDOW_TARGET_APP_IDS {
            let id = for_window_target_id(&mut f, app_id);
            let state = f.niri_state();
            let fast = crate::command::matching_for_window_rules(state, id);
            let walk = crate::command::matching_for_window_rules_by_walk(state, id);
            assert_eq!(fast, walk, "{app_id} with {focused} focused");
            let hit = |rule: &str| fast.contains(&rules.iter().position(|r| r == rule).unwrap());
            match app_id {
                "grp-a" | "grp-b" => {
                    assert!(hit(r#"[tiling app_id="^grp-"]"#), "{app_id}");
                    assert!(!hit(r#"[floating app_id="^grp-"]"#), "{app_id}");
                    assert_eq!(hit("[urgent=latest]"), app_id == "grp-a");
                    assert!(!hit("[urgent=oldest]"), "{app_id}");
                }
                "fs" => assert!(hit(r#"[floating app_id="^fs$"]"#)),
                "scratch" => assert!(hit(r#"[floating app_id="^scratch$"]"#)),
                "float" => assert!(hit(r#"[floating app_id="^float$"]"#)),
                "tiled-b" => {
                    assert!(hit("[urgent=oldest]"));
                    assert!(!hit("[urgent=latest]"));
                    assert!(hit(r#"[urgent=latest app_id="^tiled-"]"#));
                    assert!(hit(r#"[con_mark="^tb$"]"#));
                    assert!(hit(&format!("[con_id={tiled_b}]")));
                }
                "sg-b" | "sg-c" => {
                    assert!(hit(r#"[tiling app_id="^sg-"]"#), "{app_id}");
                    if hit(r#"[con_mark="^grp$"]"#) {
                        representative_hits += 1;
                    }
                }
                _ => {}
            }
            if app_id == focused {
                for rule in [
                    "[workspace=__focused__]",
                    "[app_id=__focused__]",
                    "[con_id=__focused__]",
                ] {
                    assert!(hit(rule), "{rule} on focused {app_id}");
                }
            }
        }
    }
    // The group's marked split targets the group through its representative
    // only, once per focus.
    assert_eq!(representative_hits, 4);
}

/// An `urgent` rule ranks every urgent view, so it falls back to the full
/// walk and runs only on the view it selects.
#[test]
fn for_window_urgent_rule_runs_on_the_view_the_ranking_selects() {
    let mut f = for_window_target_fixture();
    for_window_target_run(&mut f, "for_window [urgent=oldest] mark --add oldest");
    for_window_target_run(&mut f, "for_window [urgent=latest] mark --add latest");
    for app_id in ["tiled-a", "tiled-b", "grp-a"] {
        for_window_target_run(
            &mut f,
            &format!(r#"[app_id="^{app_id}$"] mark --add poke-{app_id}"#),
        );
    }
    let marks = |f: &mut Fixture, app_id: &str| {
        let id = for_window_target_id(f, app_id);
        f.swayward()
            .marks_by_window
            .get(&id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(marks(&mut f, "tiled-a"), ["poke-tiled-a"]);
    assert_eq!(marks(&mut f, "tiled-b"), ["tb", "poke-tiled-b", "oldest"]);
    assert_eq!(marks(&mut f, "grp-a"), ["poke-grp-a", "latest"]);
}

/// A hidden scratchpad group's marked split selects the group through its
/// representative, so a `con_mark` rule runs on that view alone.
#[test]
fn for_window_con_mark_on_a_hidden_group_runs_on_its_representative() {
    let mut f = for_window_target_fixture();
    for_window_target_run(&mut f, r#"for_window [con_mark="^grp$"] mark --add rep"#);
    for app_id in ["sg-b", "sg-c"] {
        for_window_target_run(
            &mut f,
            &format!(r#"[app_id="^{app_id}$"] mark --add poke-{app_id}"#),
        );
    }
    let hits = ["sg-b", "sg-c"]
        .into_iter()
        .filter(|app_id| {
            let id = for_window_target_id(&mut f, app_id);
            f.swayward()
                .marks_by_window
                .get(&id)
                .is_some_and(|marks| marks.iter().any(|mark| mark == "rep"))
        })
        .count();
    assert_eq!(hits, 1);
}

/// The outer walk selects every matching rule before running any, and a
/// rule a nested `mark` already ran is not run again: `trigger` makes the
/// `con_mark` rule match inside the nested walk, and the toggle shows it ran
/// once.
#[test]
fn for_window_nested_mark_runs_a_newly_matching_rule_once() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    for rule in [
        r#"for_window [app_id="^nested$"] mark --add trigger"#,
        r#"for_window [con_mark="^trigger$"] mark --add --toggle toggled"#,
        r#"for_window [app_id="^nested$" con_mark="^toggled$"] mark --add --toggle last"#,
    ] {
        for_window_target_run(&mut f, rule);
    }
    let client = f.add_client();
    map_test_window(&mut f, client, "nested");
    let marks = f
        .swayward()
        .marks_by_window
        .values()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        marks,
        vec![vec![
            "trigger".to_owned(),
            "toggled".to_owned(),
            "last".to_owned()
        ]]
    );
}

/// The matching rules are chosen before any runs: earlier rules make the
/// view floating and move it off workspace 1 without re-entering the walk,
/// so the last rule's `[tiling workspace="^1$"]` no longer holds when it
/// runs, and it still runs.
#[test]
fn for_window_rules_are_chosen_before_any_runs() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    for rule in [
        r#"for_window [app_id="^pre$" tiling] floating enable"#,
        r#"for_window [app_id="^pre$" workspace="^1$"] move container to workspace 2"#,
        r#"for_window [app_id="^pre$" tiling workspace="^1$"] mark --add preselected"#,
    ] {
        for_window_target_run(&mut f, rule);
    }
    let client = f.add_client();
    map_test_window(&mut f, client, "pre");
    let id = for_window_target_id(&mut f, "pre");
    let window = f
        .swayward()
        .layout
        .windows()
        .find(|(_, mapped)| mapped.id() == id)
        .unwrap()
        .1
        .window
        .clone();
    let workspace = f
        .swayward()
        .layout
        .workspaces()
        .find(|(_, _, workspace)| workspace.has_window(&window))
        .map(|(_, _, workspace)| {
            (
                workspace.sway_name(),
                workspace.is_floating_for_ipc(&window),
            )
        });
    assert_eq!(workspace, Some((Some("2".to_owned()), true)));
    assert_eq!(
        crate::command::matching_for_window_rules(f.niri_state(), id),
        Vec::<usize>::new()
    );
    assert_eq!(
        f.swayward().marks_by_window.get(&id).cloned(),
        Some(vec!["preselected".to_owned()])
    );
}
