//! What input may do while the session is locked, the screenshot UI is open, or the overview is
//! open. These are niri behaviors that sway has no equivalent for.

use std::time::{Duration, Instant};

use smithay::input::keyboard::keysyms;
use smithay::input::pointer::{Focus, GrabStartData};
use smithay::utils::{Logical, Point, SERIAL_COUNTER};
use swayward_config::Config;
use wayland_client::{Connection, Dispatch, QueueHandle};

use super::client::{ClientId, State};
use super::ipc::{
    active_workspace_name, finger_scroll, key_event, pointer_axis, pointer_button,
    pointer_motion_absolute, stylus_button, swipe_begin, touch_swipe,
};
use super::windows::{map_window, WindowSpec};
use super::Fixture;
use crate::input::pick_color_grab::PickColorGrab;
use crate::input::resize_grab::ResizeGrab;
use crate::input::spatial_movement_grab::SpatialMovementGrab;
use crate::protocols::raw::xx_hotkey::v1::client::xx_hotkey_manager_v1::Modifiers;
use crate::protocols::raw::xx_hotkey::v1::client::xx_hotkey_v1::{self, XxHotkeyV1};

const SUPER: u32 = 133;
const Q: u32 = 24;
const X: u32 = 53;
const ALT: u32 = 64;
const TAB: u32 = 23;
const RETURN: u32 = 36;
const NUM_LOCK: u32 = 77;
const BTN_LEFT: u32 = 0x110;
const BTN_MIDDLE: u32 = 0x112;
const BTN_STYLUS: u32 = 0x14b;

thread_local! {
    static HOTKEY_EVENTS: std::cell::RefCell<Vec<&'static str>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

impl Dispatch<XxHotkeyV1, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &XxHotkeyV1,
        event: xx_hotkey_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let event = match event {
            xx_hotkey_v1::Event::Bound => "bound",
            xx_hotkey_v1::Event::Denied { .. } => "denied",
            xx_hotkey_v1::Event::Revoked { .. } => "revoked",
            xx_hotkey_v1::Event::Triggered { .. } => "triggered",
            xx_hotkey_v1::Event::Released { .. } => "released",
        };
        HOTKEY_EVENTS.with_borrow_mut(|events| events.push(event));
    }
}

/// Hotkey events the client got since the last call.
fn hotkey_events(f: &mut Fixture, client: ClientId) -> Vec<&'static str> {
    f.double_roundtrip(client);
    HOTKEY_EVENTS.take()
}

fn bind_hotkey(f: &mut Fixture, client: ClientId, keysym: u32, modifiers: Modifiers) -> XxHotkeyV1 {
    let state = &f.client(client).state;
    let hotkey = state
        .hotkey_manager
        .as_ref()
        .unwrap()
        .create_hotkey(&state.qh, ());
    hotkey.set_key_trigger(keysym, modifiers);
    hotkey.commit();
    assert_eq!(hotkey_events(f, client), ["bound"]);
    hotkey
}

fn fixture(config: &str) -> Fixture {
    let mut config = Config::parse_mem(config).unwrap();
    config.animations.off = true;
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1280, 720));
    f
}

fn begin_lock(f: &mut Fixture) {
    f.swayward()
        .set_test_lock_deadline(Duration::from_millis(1));
    let client = f.add_client();
    let state = &f.client(client).state;
    let manager = state.session_lock_manager.as_ref().unwrap();
    let _lock = manager.lock(&state.qh, ());
    f.roundtrip(client);
}

fn lock(f: &mut Fixture) {
    begin_lock(f);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !f.swayward().is_locked() {
        assert!(Instant::now() < deadline, "timed out waiting for the lock");
        f.state.server.dispatch();
    }
    f.niri_state().update_keyboard_focus();
}

fn open_screenshot_ui(f: &mut Fixture) {
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.niri_state().open_screenshot_ui(false, true, None);
    assert!(f.swayward().screenshot_ui.is_open());
    f.niri_state().update_keyboard_focus();
}

fn check_swipes(f: &mut Fixture, expected: bool) {
    swipe_begin(f, 3);
    let three_finger = f.swayward().gesture_swipe_3f_cumulative.take().is_some();
    assert_eq!(three_finger, expected);
    swipe_begin(f, 4);
    assert_eq!(f.swayward().layout.overview_gesture_end(), expected);
}

#[test]
fn swipe_gestures_are_blocked_when_locked() {
    let mut f = fixture("");
    check_swipes(&mut f, true);

    let mut f = fixture("");
    lock(&mut f);
    check_swipes(&mut f, false);
}

#[test]
fn swipe_gestures_are_blocked_in_screenshot_ui() {
    let mut f = fixture("");
    open_screenshot_ui(&mut f);
    check_swipes(&mut f, false);
}

fn mod_middle_click_starts_gesture(f: &mut Fixture) -> bool {
    key_event(f, SUPER, true);
    pointer_button(f, BTN_MIDDLE, true);
    let pointer = f.swayward().seat.get_pointer().unwrap();
    pointer
        .with_grab(|_, grab| grab.is::<SpatialMovementGrab>())
        .unwrap_or(false)
}

#[test]
fn mod_middle_click_is_blocked_when_locked_and_in_screenshot_ui() {
    let mut f = fixture("");
    assert!(mod_middle_click_starts_gesture(&mut f));

    let mut f = fixture("");
    lock(&mut f);
    assert!(!mod_middle_click_starts_gesture(&mut f));

    let mut f = fixture("");
    open_screenshot_ui(&mut f);
    assert!(!mod_middle_click_starts_gesture(&mut f));
}

fn overview_scroll_switches_workspace(block: impl FnOnce(&mut Fixture)) -> bool {
    let mut f = fixture(r#"workspace "one"; workspace "two""#);
    f.niri_state().move_cursor(Point::from((640., 360.)));
    f.swayward().layout.toggle_overview();
    f.swayward().advance_animations();
    block(&mut f);

    let before = active_workspace_name(&mut f);
    pointer_axis(&mut f, 0., 120.);
    let overview = f
        .swayward()
        .contents_under(Point::from((640., 360.)))
        .overview;
    let switched = active_workspace_name(&mut f) != before;
    assert_eq!(overview, switched);
    switched
}

#[test]
fn overview_scroll_is_blocked_when_locked_and_in_screenshot_ui() {
    assert!(overview_scroll_switches_workspace(|_| ()));
    assert!(!overview_scroll_switches_workspace(lock));
    assert!(!overview_scroll_switches_workspace(open_screenshot_ui));
}

fn enable_num_lock(f: &mut Fixture) {
    key_event(f, NUM_LOCK, true);
    key_event(f, NUM_LOCK, false);
    assert!(f.niri_state().modifier_state().num_lock);
}

#[test]
fn overview_scroll_works_with_num_lock() {
    assert!(overview_scroll_switches_workspace(enable_num_lock));

    let mut f = fixture("");
    f.niri_state().move_cursor(Point::from((640., 360.)));
    enable_num_lock(&mut f);
    f.swayward().layout.toggle_overview();
    f.swayward().advance_animations();
    finger_scroll(&mut f, 0., 5.);
    assert!(f.swayward().overview_scroll_swipe_gesture.reset());
}

#[test]
fn only_a_tap_in_the_overview_activates_a_workspace() {
    // (moves, whether the overview stays open)
    let up = [(0., -0.05); 4];
    let there_and_back = [(0., -0.05), (0., 0.05)];
    let jitter = [(0., -0.01)];
    let cases: [(&[_], _); 4] = [
        (&[], false),
        (&jitter, false),
        (&up, true),
        (&there_and_back, true),
    ];
    for (moves, stays_open) in cases {
        let mut f = fixture("");
        f.swayward().layout.toggle_overview();
        f.swayward().advance_animations();
        touch_swipe(&mut f, (0.5, 0.5), moves);
        assert_eq!(
            f.swayward().layout.is_overview_open(),
            stays_open,
            "{moves:?}"
        );
        assert!(!f.swayward().seat.get_touch().unwrap().is_grabbed());
    }
}

/// Whether the gap between two windows acts as a resize handle.
fn gap_is_a_resize_handle(block: impl FnOnce(&mut Fixture)) -> bool {
    let mut f = fixture(
        r#"
input { gap-resize true; }
layout {
    gaps 10
    default-border "none"
    border { off; }
}
"#,
    );
    let client = f.add_client();
    for _ in 0..2 {
        map_window(&mut f, client, WindowSpec::sized(625, 700));
    }
    block(&mut f);

    pointer_motion_absolute(&mut f, 640., 360.);
    let resize_cursor = f.swayward().border_resize_cursor;
    pointer_button(&mut f, BTN_LEFT, true);
    let pointer = f.swayward().seat.get_pointer().unwrap();
    let resizing = pointer
        .with_grab(|_, grab| grab.is::<ResizeGrab>())
        .unwrap_or(false);
    assert_eq!(resize_cursor, resizing);
    resizing
}

fn open_mru(f: &mut Fixture) {
    key_event(f, ALT, true);
    key_event(f, TAB, true);
    key_event(f, TAB, false);
    assert!(f.swayward().window_mru_ui.is_open());
}

#[test]
fn gap_resize_is_blocked_by_everything_that_covers_the_layout() {
    assert!(gap_is_a_resize_handle(|_| ()));
    assert!(!gap_is_a_resize_handle(lock));
    assert!(!gap_is_a_resize_handle(open_screenshot_ui));
    assert!(!gap_is_a_resize_handle(open_mru));
    assert!(!gap_is_a_resize_handle(|f| {
        assert!(f.swayward().exit_confirm_dialog.show());
    }));
}

#[test]
fn releasing_alt_confirms_the_recent_windows_switcher() {
    for num_lock in [false, true] {
        let mut f = fixture("");
        let client = f.add_client();
        map_window(&mut f, client, WindowSpec::default());
        map_window(&mut f, client, WindowSpec::default());
        if num_lock {
            enable_num_lock(&mut f);
        }
        let focus = |f: &mut Fixture| f.swayward().layout.focus().map(|mapped| mapped.id());
        let before = focus(&mut f);

        // Releasing Tab keeps it open, since Alt is still held.
        open_mru(&mut f);
        assert_eq!(focus(&mut f), before);

        key_event(&mut f, ALT, false);
        assert!(!f.swayward().window_mru_ui.is_open(), "{num_lock}");
        assert_ne!(focus(&mut f), before, "{num_lock}");
    }
}

#[test]
fn locking_closes_the_exit_dialog() {
    let mut f = fixture("");
    assert!(f.swayward().exit_confirm_dialog.show());
    lock(&mut f);
    assert!(!f.swayward().exit_confirm_dialog.is_open());
    key_event(&mut f, RETURN, true);
    assert!(!f.swayward().shutdown_requested);
}

const RELEASE_BINDS: &str = r#"
binds {
    x release=true { command "rename workspace to fired"; }
    MouseLeft release=true { command "rename workspace to fired"; }
    Mod+TabletStylusButton1 release=true { command "rename workspace to fired"; }
}
"#;

#[test]
fn release_binds_do_not_fire_in_screenshot_ui() {
    // Pressed while the UI is open.
    let mut f = fixture(RELEASE_BINDS);
    open_screenshot_ui(&mut f);
    key_event(&mut f, X, true);
    assert!(f.swayward().held_release_bind.is_none());
    key_event(&mut f, X, false);
    assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));

    // Pressed before the UI opened.
    let mut f = fixture(RELEASE_BINDS);
    key_event(&mut f, X, true);
    open_screenshot_ui(&mut f);
    key_event(&mut f, X, false);
    assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));

    let mut f = fixture(RELEASE_BINDS);
    pointer_button(&mut f, BTN_LEFT, true);
    open_screenshot_ui(&mut f);
    pointer_button(&mut f, BTN_LEFT, false);
    assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));
}

#[test]
fn stylus_release_bind_fires_only_on_release() {
    let mut f = fixture(RELEASE_BINDS);
    key_event(&mut f, SUPER, true);
    stylus_button(&mut f, BTN_STYLUS, true);
    assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));

    // The modifier only has to be held for the press.
    key_event(&mut f, SUPER, false);
    stylus_button(&mut f, BTN_STYLUS, false);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("fired"));
    assert!(f.swayward().held_release_buttons.is_empty());
}

#[test]
fn hotkey_is_released_after_locking() {
    let mut f = fixture("");
    let client = f.add_client();
    let _hotkey = bind_hotkey(&mut f, client, keysyms::KEY_q, Modifiers::Super);

    key_event(&mut f, SUPER, true);
    key_event(&mut f, Q, true);
    assert_eq!(hotkey_events(&mut f, client), ["triggered"]);

    lock(&mut f);
    key_event(&mut f, Q, false);
    assert_eq!(hotkey_events(&mut f, client), ["released"]);

    // Nothing new can start on the lock screen.
    key_event(&mut f, Q, true);
    key_event(&mut f, Q, false);
    assert!(hotkey_events(&mut f, client).is_empty());
}

#[test]
fn hotkey_is_released_in_screenshot_ui() {
    let mut f = fixture("");
    let client = f.add_client();
    let _hotkey = bind_hotkey(&mut f, client, keysyms::KEY_q, Modifiers::Super);

    key_event(&mut f, SUPER, true);
    key_event(&mut f, Q, true);
    assert_eq!(hotkey_events(&mut f, client), ["triggered"]);

    open_screenshot_ui(&mut f);
    key_event(&mut f, Q, false);
    assert_eq!(hotkey_events(&mut f, client), ["released"]);
}

#[test]
fn hotkey_modifier_tap_is_forwarded_and_cancelled_by_other_input() {
    let mut f = fixture("");
    let client = f.add_client();
    map_window(&mut f, client, WindowSpec::default());
    let _hotkey = bind_hotkey(&mut f, client, keysyms::KEY_Super_L, Modifiers::empty());
    f.client(client).state.keyboard_key_events.clear();

    // The tap fires on release, and the client still sees both key events.
    key_event(&mut f, SUPER, true);
    assert!(hotkey_events(&mut f, client).is_empty());
    key_event(&mut f, SUPER, false);
    assert_eq!(hotkey_events(&mut f, client), ["triggered", "released"]);
    let evdev = SUPER - 8;
    assert_eq!(
        f.client(client).state.keyboard_key_events,
        [evdev, evdev],
        "the tapped modifier must be passed through"
    );

    key_event(&mut f, SUPER, true);
    key_event(&mut f, Q, true);
    key_event(&mut f, Q, false);
    key_event(&mut f, SUPER, false);
    assert!(hotkey_events(&mut f, client).is_empty(), "key press");

    key_event(&mut f, SUPER, true);
    pointer_button(&mut f, BTN_LEFT, true);
    pointer_button(&mut f, BTN_LEFT, false);
    key_event(&mut f, SUPER, false);
    assert!(hotkey_events(&mut f, client).is_empty(), "click");

    key_event(&mut f, SUPER, true);
    pointer_axis(&mut f, 0., 120.);
    key_event(&mut f, SUPER, false);
    assert!(hotkey_events(&mut f, client).is_empty(), "scroll");

    // A tap has no press to undo, so it doesn't fire once the session is locked.
    key_event(&mut f, SUPER, true);
    lock(&mut f);
    key_event(&mut f, SUPER, false);
    assert!(hotkey_events(&mut f, client).is_empty(), "locked");
}

#[test]
fn locking_without_outputs_cancels_pointer_grabs() {
    let mut f = fixture("");
    let output = f.niri_output(1);
    f.swayward().remove_output(&output);

    let pointer = f.swayward().seat.get_pointer().unwrap();
    let start_data = GrabStartData {
        focus: None,
        button: 0,
        location: pointer.current_location(),
    };
    pointer.set_grab(
        f.niri_state(),
        PickColorGrab::new(start_data),
        SERIAL_COUNTER.next_serial(),
        Focus::Clear,
    );
    assert!(pointer.is_grabbed());

    begin_lock(&mut f);
    assert!(f.swayward().is_locked());
    f.dispatch();
    assert!(!pointer.is_grabbed());
}

#[test]
fn programmatic_cursor_moves_stay_in_the_window_grabbing_the_mouse() {
    let mut f = fixture(
        r#"
layout { gaps 100; }
window-rule {
    match app-id="game"
    grab-mouse-when-focused true
}
"#,
    );
    let client = f.add_client();
    let spec = WindowSpec {
        app_id: Some("game"),
        ..Default::default()
    };
    map_window(&mut f, client, spec);

    let output = f.niri_output(1);
    let monitor = f.swayward().layout.monitor_for_output(&output).unwrap();
    let rect = monitor.active_window_visual_rectangle().unwrap();
    assert!(rect.loc.x > 0. && rect.loc.y > 0.);

    f.niri_state().move_cursor(Point::from((0., 0.)));
    let location: Point<f64, Logical> = f.swayward().seat.get_pointer().unwrap().current_location();
    assert_eq!(location, rect.loc);
}
