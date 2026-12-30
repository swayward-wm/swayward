use std::fs;

use pretty_assertions::assert_eq;

use crate::*;

/// Decode one bind from its KDL node, e.g. `x { command "nop a"; }`.
fn bind(node: &str) -> Bind {
    let mut binds = Config::parse_mem(&format!("binds {{\n{node}\n}}"))
        .unwrap()
        .binds
        .0;
    assert_eq!(binds.len(), 1, "{node}");
    binds.remove(0)
}

fn labels(binds: &Binds) -> Vec<String> {
    binds
        .0
        .iter()
        .map(|bind| match &bind.action {
            Action::SwayCommand(command) => command.strip_prefix("nop ").unwrap().to_owned(),
            Action::Spawn(argv) => argv.join(" "),
            other => panic!("unexpected action {other:?}"),
        })
        .collect()
}

fn merged(old: &[&str], part: &[&str]) -> Binds {
    let mut binds = Binds(old.iter().map(|node| bind(node)).collect());
    binds.merge(Binds(part.iter().map(|node| bind(node)).collect()));
    binds
}

/// The nested scan `merge` replaced, kept as the semantic reference.
fn reference_merge(mut old: Vec<Bind>, part: Vec<Bind>) -> Vec<Bind> {
    old.retain(|bind| !part.iter().any(|new| new.identity() == bind.identity()));
    old.extend(part);
    old
}

#[test]
fn merge_keeps_survivors_in_order_and_moves_replacements_to_the_tail() {
    let binds = merged(
        &[
            r#"a { command "nop a"; }"#,
            r#"b { command "nop b"; }"#,
            r#"c { command "nop c"; }"#,
            r#"d { command "nop d"; }"#,
        ],
        &[
            r#"c { command "nop c2"; }"#,
            r#"e { command "nop e"; }"#,
            r#"a { command "nop a2"; }"#,
        ],
    );
    assert_eq!(labels(&binds), ["b", "d", "c2", "e", "a2"]);
}

#[test]
fn merge_keeps_duplicate_incoming_binds() {
    let binds = merged(
        &[r#"a { command "nop a"; }"#, r#"b { command "nop b"; }"#],
        &[
            r#"a { command "nop a2"; }"#,
            r#"a { command "nop a3"; }"#,
            r#"c { command "nop c"; }"#,
            r#"c { command "nop c2"; }"#,
        ],
    );
    assert_eq!(labels(&binds), ["b", "a2", "a3", "c", "c2"]);
}

#[test]
fn merge_into_and_from_empty_binds() {
    assert_eq!(labels(&merged(&[], &[r#"a { command "nop a"; }"#])), ["a"]);
    assert_eq!(labels(&merged(&[r#"a { command "nop a"; }"#], &[])), ["a"]);
}

#[test]
fn merge_replaces_only_binds_with_an_equal_identity() {
    // Each pair differs in exactly one identity field, so neither replaces
    // the other.
    for (old, new) in [
        (
            r#"x { command "nop old"; }"#,
            r#"x input-device="1:1:keyboard" { command "nop new"; }"#,
        ),
        (
            r#"x input-device="1:1:keyboard" { command "nop old"; }"#,
            r#"x input-device="1:1:Keyboard" { command "nop new"; }"#,
        ),
        // `*` in a device is literal, not a pattern.
        (
            r#"x input-device="1:1:*" { command "nop old"; }"#,
            r#"x input-device="1:1:keyboard" { command "nop new"; }"#,
        ),
        (
            r#"x { command "nop old"; }"#,
            r#"Group2+x { command "nop new"; }"#,
        ),
        (
            r#"Group2+x { command "nop old"; }"#,
            r#"Group3+x { command "nop new"; }"#,
        ),
        (
            r#"MouseLeft mouse-regions="titlebar" { command "nop old"; }"#,
            r#"MouseLeft mouse-regions="border" { command "nop new"; }"#,
        ),
        (
            r#"MouseLeft mouse-regions="titlebar" { command "nop old"; }"#,
            r#"MouseLeft mouse-regions="titlebar+border" { command "nop new"; }"#,
        ),
        (
            r#"x { command "nop old"; }"#,
            r#"x release=true { command "nop new"; }"#,
        ),
        (
            r#"x { spawn "old"; }"#,
            r#"x allow-when-locked=true { spawn "new"; }"#,
        ),
        (
            r#"x { command "nop old"; }"#,
            r#"x allow-inhibiting=false { command "nop new"; }"#,
        ),
        (
            r#"Mod+x { command "nop old"; }"#,
            r#"Mod+Shift+x { command "nop new"; }"#,
        ),
    ] {
        assert_eq!(labels(&merged(&[old], &[new])), ["old", "new"], "{new}");
        assert_eq!(labels(&merged(&[new], &[old])), ["new", "old"], "{old}");
    }

    // Fields outside the identity do not stop a replacement.
    for (old, new) in [
        (
            r#"x input-device="1:1:keyboard" { command "nop old"; }"#,
            r#"x input-device="1:1:keyboard" repeat=false cooldown-ms=5 { command "nop new"; }"#,
        ),
        (
            r#"Group2+x { command "nop old"; }"#,
            r#"Mode_switch+x hotkey-overlay-title="t" { command "nop new"; }"#,
        ),
        (
            r#"MouseLeft mouse-regions="titlebar+border" { command "nop old"; }"#,
            r#"MouseLeft mouse-regions="border+titlebar" { command "nop new"; }"#,
        ),
        (
            r#"x release=true allow-inhibiting=false { command "nop old"; }"#,
            r#"x release=true allow-inhibiting=false { command "nop new"; }"#,
        ),
        (
            r#"x allow-when-locked=true { spawn "old"; }"#,
            r#"x allow-when-locked=true { spawn "new"; }"#,
        ),
    ] {
        assert_eq!(labels(&merged(&[old], &[new])), ["new"], "{new}");
    }
}

#[test]
fn merge_matches_the_nested_scan_on_mixed_identities() {
    let mut pool = Vec::new();
    for key in ["x", "Group2+x", "Mod+x", "y"] {
        for device in ["", r#"input-device="*""#, r#"input-device="1:1:kbd""#] {
            for release in ["", "release=true"] {
                for inhibit in ["", "allow-inhibiting=false"] {
                    pool.push(bind(&format!(
                        r#"{key} {device} {release} {inhibit} {{ command "nop p"; }}"#
                    )));
                }
            }
        }
    }
    for regions in ["titlebar", "border", "titlebar+border"] {
        pool.push(bind(&format!(
            r#"MouseLeft mouse-regions="{regions}" {{ command "nop p"; }}"#
        )));
    }
    for locked in ["", "allow-when-locked=true"] {
        pool.push(bind(&format!(r#"x {locked} {{ spawn "p"; }}"#)));
    }

    // A fixed LCG keeps the case list reproducible without a dependency.
    let mut state = 0x2545_f491_u64;
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % bound
    };
    let mut label = 0;
    let mut pick = || -> Vec<Bind> {
        let len = next(12);
        (0..len)
            .map(|_| {
                let mut bind = pool[next(pool.len())].clone();
                label += 1;
                bind.action = Action::SwayCommand(format!("nop {label}"));
                bind
            })
            .collect()
    };
    for _ in 0..500 {
        let old = pick();
        let part = pick();

        let expected = reference_merge(old.clone(), part.clone());
        let mut binds = Binds(old);
        binds.merge(Binds(part));
        assert_eq!(binds.0, expected);
    }
}

#[test]
fn repeated_mode_blocks_replace_conflicting_binds() {
    let config = Config::parse_mem(
        r#"binds {
                a { command "nop a"; }
                b input-device="1:1:kbd" { command "nop b"; }
                c { command "nop c"; }
            }
            mode "resize" { Left { command "nop left"; }; Right { command "nop right"; }; }
            mode "default" {
                b input-device="1:1:kbd" { command "nop b2"; }
                b { command "nop b-any"; }
            }
            mode "resize" { Left { command "nop left2"; }; }
            mode "default" { a { command "nop a2"; }; }"#,
    )
    .unwrap();

    assert_eq!(labels(&config.binds), ["c", "b2", "b-any", "a2"]);
    assert_eq!(config.binding_modes.len(), 1);
    assert_eq!(labels(&config.binding_modes[0].binds), ["right", "left2"]);
}

#[test]
fn included_files_replace_conflicting_binds_in_include_order() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("config.kdl");
    fs::write(
        &main,
        r#"binds {
                a { command "nop main-a"; }
                Group2+a { command "nop main-group"; }
            }
            include "one.kdl"
            include "two.kdl"
            mode "resize" { Up { command "nop main-up"; }; }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("one.kdl"),
        r#"binds {
                a { command "nop one-a"; }
                b release=true { command "nop one-b"; }
            }
            mode "resize" { Up { command "nop one-up"; }; Down { command "nop one-down"; }; }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("two.kdl"),
        r#"binds {
                b { command "nop two-b"; }
                b release=true { command "nop two-b-release"; }
            }"#,
    )
    .unwrap();

    let config = Config::load(&main).config.unwrap();
    assert_eq!(
        labels(&config.binds),
        ["main-group", "one-a", "two-b", "two-b-release"]
    );
    assert_eq!(
        labels(&config.binding_modes[0].binds),
        ["one-down", "main-up"]
    );
}
