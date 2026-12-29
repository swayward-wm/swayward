//! Input settings and typed actions inherited from niri that sway has no equivalent for.

use std::sync::{Arc, Mutex};

use smithay::reexports::wayland_protocols::wp::pointer_gestures::zv1::client::zwp_pointer_gesture_pinch_v1::{
    self, ZwpPointerGesturePinchV1,
};
use smithay::utils::Point;
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;
use swayward_config::{Action, Config};
use wayland_client::{Connection, Dispatch, QueueHandle};

use super::client::{ClientId, State};
use super::ipc::{active_workspace_name, key_event, pinch, pointer_motion_absolute};
use super::windows::{map_window, WindowSpec};
use super::Fixture;

const X: u32 = 53;

fn fixture(config: &str) -> Fixture {
    let mut config = Config::parse_mem(config).unwrap();
    config.animations.off = true;
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1280, 720));
    f
}

fn map_app(f: &mut Fixture, client: ClientId, app_id: Option<&str>, title: &str) {
    let spec = WindowSpec {
        app_id,
        ..WindowSpec::titled(title)
    };
    map_window(f, client, spec);
}

fn focused_title(f: &mut Fixture) -> String {
    let focus = f.swayward().layout.focus().unwrap();
    with_states(focus.toplevel().wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>().unwrap();
        data.lock().unwrap().title.clone().unwrap()
    })
}

fn run(f: &mut Fixture, command: &str) {
    let outcomes = crate::command::execute(f.niri_state(), command);
    assert!(outcomes.iter().all(|outcome| outcome.success), "{command}");
}

type Pinches = Arc<Mutex<Vec<(f64, f64, f64, f64)>>>;

impl Dispatch<ZwpPointerGesturePinchV1, Pinches> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        pinches: &Pinches,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let zwp_pointer_gesture_pinch_v1::Event::Update {
            dx,
            dy,
            scale,
            rotation,
            ..
        } = event
        {
            pinches.lock().unwrap().push((dx, dy, scale, rotation));
        }
    }
}

/// The scale a window gets for a pinch to `scale`.
fn pinch_scale(config: &str, scale: f64) -> f64 {
    let mut f = fixture(config);
    let client = f.add_client();
    let spec = WindowSpec {
        app_id: Some("viewer"),
        ..WindowSpec::sized(1280, 720)
    };
    map_window(&mut f, client, spec);

    let pinches = Pinches::default();
    let state = &f.client(client).state;
    let pointer = state
        .seat
        .as_ref()
        .unwrap()
        .get_pointer(&state.qh, super::scroll_binds::Scrolled::default());
    state.pointer_gestures.as_ref().unwrap().get_pinch_gesture(
        &pointer,
        &state.qh,
        pinches.clone(),
    );
    f.roundtrip(client);
    f.niri_state().move_cursor(Point::from((640., 360.)));

    pinch(&mut f, scale);
    f.double_roundtrip(client);
    let pinches = pinches.lock().unwrap();
    let [(dx, dy, scale, rotation)] = pinches[..] else {
        panic!("expected one update, got {pinches:?}");
    };
    // Only the scale is affected.
    assert_eq!((dx, dy, rotation), (3., 4., 5.));
    scale
}

#[test]
fn pinch_sensitivity_multiplies_the_touchpad_and_window_settings() {
    let touchpad = "input { touchpad { pinch-sensitivity 2.0; }; }";
    let window = r#"window-rule { match app-id="viewer"; pinch-sensitivity 1.5; }"#;
    let other = r#"window-rule { match app-id="other"; pinch-sensitivity 1.5; }"#;
    let off = "input { touchpad { pinch-sensitivity 0; }; }";
    let both = format!("{touchpad}\n{window}");

    assert_eq!(pinch_scale("", 2.), 2.);
    assert_eq!(pinch_scale(touchpad, 2.), 4.);
    assert_eq!(pinch_scale(window, 4.), 8.);
    assert_eq!(pinch_scale(other, 4.), 4.);
    assert_eq!(pinch_scale(&both, 2.), 8.);
    // Pinching in gets stronger too, not weaker.
    assert_eq!(pinch_scale(&both, 0.5), 0.125);
    assert_eq!(pinch_scale(off, 2.), 1.);
}

/// Two outputs with two windows on the first and none on the second, which is active.
fn two_windows_on_the_other_output(focus_follows_mouse: &str) -> Fixture {
    let mut f = fixture(&format!("input {{ {focus_follows_mouse}; }}"));
    f.add_output(2, (1280, 720));
    f.niri_focus_output(1);
    let client = f.add_client();
    for title in ["left", "right"] {
        map_window(&mut f, client, WindowSpec::titled_size(title, 640, 720));
    }
    assert_eq!(focused_title(&mut f), "right");
    f.niri_state().move_cursor(Point::from((1900., 360.)));
    f.niri_focus_output(2);
    assert!(f.swayward().layout.focus().is_none());
    f
}

/// The window that gets focus when the pointer enters the output over the left window, and then
/// after it leaves and re-enters that window.
fn hover_left_window(f: &mut Fixture) -> [String; 2] {
    let output = f.niri_output(1);
    pointer_motion_absolute(f, 300., 360.);
    assert_eq!(f.swayward().layout.active_output(), Some(&output));
    let entered = focused_title(f);
    pointer_motion_absolute(f, 900., 360.);
    pointer_motion_absolute(f, 300., 360.);
    [entered, focused_title(f)]
}

#[test]
fn focus_follows_mouse_outputs_only_keeps_the_focused_window() {
    let mut f = two_windows_on_the_other_output("focus-follows-mouse");
    assert_eq!(hover_left_window(&mut f), ["left", "left"]);

    let mut f = two_windows_on_the_other_output("focus-follows-mouse outputs-only=true");
    assert_eq!(hover_left_window(&mut f), ["right", "right"]);

    // Sway's command has no such flag, so its modes focus windows again.
    for mode in ["yes", "always"] {
        let mut f = two_windows_on_the_other_output("focus-follows-mouse outputs-only=true");
        run(&mut f, &format!("focus_follows_mouse {mode}"));
        assert_eq!(hover_left_window(&mut f), ["left", "left"], "{mode}");
    }
}

/// The window focused by an action, from a window with `app_id` on workspace "one".
///
/// The other windows, from the least to the most recent, are named for the narrowest scope or
/// filter that reaches them.
fn focus_previous(action: &str, app_id: Option<&str>) -> String {
    let mut f = fixture(&format!(
        "recent-windows {{ debounce-ms 0; }}\nbinds {{ x {{ {action}; }}; }}"
    ));
    f.add_output(2, (1280, 720));
    f.niri_focus_output(1);
    let client = f.add_client();
    run(&mut f, "workspace one");
    map_app(&mut f, client, Some("app"), "app-id");
    map_app(&mut f, client, Some("other"), "workspace");
    map_app(&mut f, client, app_id, "current");
    run(&mut f, "workspace two");
    map_app(&mut f, client, Some("other"), "output");
    f.niri_focus_output(2);
    map_app(&mut f, client, Some("other"), "all");
    run(&mut f, "workspace one");
    f.double_roundtrip(client);
    assert_eq!(focused_title(&mut f), "current");

    key_event(&mut f, X, true);
    key_event(&mut f, X, false);
    focused_title(&mut f)
}

#[test]
fn focus_window_previous_respects_scope_and_filter() {
    let app = Some("app");
    for (action, app_id, expected) in [
        ("focus-window-previous", app, "all"),
        (r#"focus-window-previous scope="all""#, app, "all"),
        (r#"focus-window-previous scope="output""#, app, "output"),
        (
            r#"focus-window-previous scope="workspace""#,
            app,
            "workspace",
        ),
        (r#"focus-window-previous filter="app-id""#, app, "app-id"),
        (
            r#"focus-window-previous scope="workspace" filter="app-id""#,
            Some("other"),
            "workspace",
        ),
        // No match leaves the focus alone.
        (
            r#"focus-window-previous filter="app-id""#,
            Some("unique"),
            "current",
        ),
        // Without an app id, the filter does nothing.
        (r#"focus-window-previous filter="app-id""#, None, "all"),
    ] {
        assert_eq!(
            focus_previous(action, app_id),
            expected,
            "{action} from {app_id:?}"
        );
    }
}

#[test]
fn toggle_touchpad_flips_the_runtime_state() {
    let mut f = fixture("binds { x { toggle-touchpad; }; }");
    assert!(!f.swayward().touchpad_disabled_by_toggle);
    for disabled in [true, false] {
        key_event(&mut f, X, true);
        key_event(&mut f, X, false);
        assert_eq!(f.swayward().touchpad_disabled_by_toggle, disabled);
    }

    // Reloading the config keeps the state, as it isn't part of the config.
    key_event(&mut f, X, true);
    key_event(&mut f, X, false);
    f.niri_state().reload_config(Ok(Config::default()));
    assert!(f.swayward().touchpad_disabled_by_toggle);
}

#[test]
fn change_vt_runs_held_release_binds_once() {
    let mut f = fixture(r#"binds { x release=true { command "rename workspace to fired"; }; }"#);
    key_event(&mut f, X, true);
    assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));

    f.niri_state().do_action(Action::ChangeVt(1), false);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("fired"));

    // The release that arrives anyway runs nothing.
    run(&mut f, "rename workspace to other");
    key_event(&mut f, X, false);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("other"));
}
