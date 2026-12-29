use std::fs;

use crate::input::XkbFile;
use crate::{Config, ConfigPath};

#[test]
fn resolved_reports_the_path_that_load_reads() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user.kdl");
    let system = dir.path().join("system.kdl");

    // Explicit always wins, even when the file is absent.
    let missing = dir.path().join("nope.kdl");
    assert_eq!(
        ConfigPath::Explicit(missing.clone()).resolved(),
        Some(missing.as_path())
    );

    let regular = ConfigPath::Regular {
        user_path: user.clone(),
        system_path: system.clone(),
    };
    // Nothing on disk: load_or_create decides, so there is no path yet.
    assert_eq!(regular.resolved(), None);

    fs::write(&system, "").unwrap();
    assert_eq!(regular.resolved(), Some(system.as_path()));

    // The user path takes priority once it exists.
    fs::write(&user, "").unwrap();
    assert_eq!(regular.resolved(), Some(user.as_path()));
}

#[test]
fn custom_shaders_load_from_a_path_relative_to_their_file() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let main = dir.path().join("config.kdl");
    let included = sub.join("animations.kdl");
    let shader = sub.join("open.frag");
    fs::write(&main, r#"include "sub/animations.kdl""#).unwrap();
    fs::write(
        &included,
        r#"animations {
            window-open { custom-shader path="./open.frag"; }
            window-close { custom-shader path="open.frag"; }
            window-resize { custom-shader "inline"; }
        }"#,
    )
    .unwrap();
    fs::write(&shader, "from a file").unwrap();

    let result = Config::load(&main);
    let animations = result.config.unwrap().animations;
    let open = animations.window_open.custom_shader.as_deref();
    let close = animations.window_close.custom_shader.as_deref();
    let resize = animations.window_resize.custom_shader.as_deref();
    assert_eq!(open, Some("from a file"));
    assert_eq!(close, Some("from a file"));
    assert_eq!(resize, Some("inline"));
    // The watcher follows the shader files along with the included configs.
    assert_eq!(result.includes, [included, shader.clone(), shader]);
}

#[test]
fn unreadable_custom_shader_is_an_error_but_stays_watched() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("config.kdl");
    let source = r#"animations { window-resize { custom-shader path="missing.frag"; }; }"#;
    fs::write(&main, source).unwrap();

    let result = Config::load(&main);
    let error = format!("{:?}", result.config.unwrap_err());
    assert!(error.contains("failed to read custom shader"), "{error}");
    assert_eq!(result.includes, [dir.path().join("missing.frag")]);
}

#[test]
fn custom_shader_path_takes_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("config.kdl");
    fs::write(dir.path().join("a.frag"), "").unwrap();
    for shader in [
        r#"custom-shader "inline" path="a.frag""#,
        r#"custom-shader path="a.frag" other=1"#,
        r#"custom-shader path="a.frag" { child; }"#,
        "custom-shader path=1",
        "custom-shader",
    ] {
        fs::write(
            &main,
            format!("animations {{ window-open {{ {shader}; }}; }}"),
        )
        .unwrap();
        assert!(Config::load(&main).config.is_err(), "accepted {shader}");
    }
}

#[test]
fn xkb_file_is_read_and_watched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.kdl");
    let keymap = dir.path().join("keymap.xkb");
    // Relative to the config file.
    let text = r#"input { keyboard { xkb { file "keymap.xkb"; }; }; }"#;
    let parse = || {
        let res = Config::parse(&path, text);
        // Watched even while missing, so that it's picked up when it appears.
        assert_eq!(res.includes, std::slice::from_ref(&keymap));
        res.config.unwrap().input.keyboard.xkb.file
    };

    assert_eq!(parse(), Some(XkbFile(None)));
    fs::write(&keymap, "one").unwrap();
    assert_eq!(parse(), Some(XkbFile(Some("one".into()))));
    fs::write(&keymap, "two").unwrap();
    assert_eq!(parse(), Some(XkbFile(Some("two".into()))));
}
