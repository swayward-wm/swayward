//! Scroll and stylus binds through the real input path.

use std::sync::{Arc, Mutex};

use smithay::utils::Point;
use swayward_config::Config;
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::{Connection, Dispatch, QueueHandle};

use super::client::{ClientId, State};
use super::ipc::{active_workspace_name, finger_scroll, key_event, pointer_axis, stylus_button};
use super::windows::{map_window, WindowSpec};
use super::Fixture;

const NUM_LOCK: u32 = 77;
const CAPS_LOCK: u32 = 66;
const SUPER: u32 = 133;
const BTN_STYLUS: u32 = 0x14b;

pub(super) type Scrolled = Arc<Mutex<Vec<f64>>>;

impl Dispatch<WlPointer, Scrolled> for State {
    fn event(
        _state: &mut Self,
        _proxy: &WlPointer,
        event: wl_pointer::Event,
        scrolled: &Scrolled,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_pointer::Event::Axis { value, .. } = event {
            scrolled.lock().unwrap().push(value);
        }
    }
}

fn fixture(config: &str) -> Fixture {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1280, 720));
    f
}

/// A window under the pointer, along with the scroll events that reach it.
fn window_under_pointer(f: &mut Fixture) -> (ClientId, Scrolled) {
    let client = f.add_client();
    map_window(f, client, WindowSpec::sized(1280, 720));
    let scrolled = Scrolled::default();
    let state = &f.client(client).state;
    let seat = state.seat.as_ref().unwrap();
    seat.get_pointer(&state.qh, scrolled.clone());
    f.roundtrip(client);
    f.niri_state().move_cursor(Point::from((640., 360.)));
    assert!(f.swayward().pointer_contents.surface.is_some());
    (client, scrolled)
}

fn tap(f: &mut Fixture, key: u32) {
    key_event(f, key, true);
    key_event(f, key, false);
}

#[test]
fn scroll_and_stylus_binds_work_with_locks_on() {
    let config = r#"binds {
        Mod+WheelScrollDown { command "rename workspace to wheel"; }
        Mod+TouchpadScrollDown { command "rename workspace to touchpad"; }
        Mod+TabletStylusButton1 { command "rename workspace to stylus"; }
    }"#;
    for locks in [&[][..], &[NUM_LOCK], &[CAPS_LOCK], &[NUM_LOCK, CAPS_LOCK]] {
        let mut f = fixture(config);
        for lock in locks {
            tap(&mut f, *lock);
        }
        key_event(&mut f, SUPER, true);

        pointer_axis(&mut f, 0., 120.);
        assert_eq!(active_workspace_name(&mut f).as_deref(), Some("wheel"));
        finger_scroll(&mut f, 0., 20.);
        assert_eq!(active_workspace_name(&mut f).as_deref(), Some("touchpad"));
        stylus_button(&mut f, BTN_STYLUS, true);
        assert_eq!(active_workspace_name(&mut f).as_deref(), Some("stylus"));
    }
}

/// `Mod2` alone would otherwise look like a bind for every unmodified scroll.
#[test]
fn a_num_lock_scroll_bind_leaves_scrolling_alone_with_num_lock_off() {
    let mut f = fixture(
        r#"binds {
            Num+TouchpadScrollDown { command "rename workspace to fired"; }
        }"#,
    );
    let (client, scrolled) = window_under_pointer(&mut f);

    finger_scroll(&mut f, 0., 20.);
    f.double_roundtrip(client);
    assert_eq!(*scrolled.lock().unwrap(), [20.]);
    assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));

    tap(&mut f, NUM_LOCK);
    finger_scroll(&mut f, 0., 20.);
    f.double_roundtrip(client);
    assert_eq!(*scrolled.lock().unwrap(), [20.]);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("fired"));
}

/// A high-resolution wheel sends a fraction of a tick per event.
#[test]
fn partial_wheel_ticks_of_a_bind_do_not_scroll_the_window() {
    let mut f = fixture(
        r#"binds {
            Mod+WheelScrollDown { command "rename workspace to fired"; }
        }"#,
    );
    let (client, scrolled) = window_under_pointer(&mut f);
    key_event(&mut f, SUPER, true);

    for _ in 0..3 {
        pointer_axis(&mut f, 0., 30.);
        assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));
    }
    pointer_axis(&mut f, 0., 30.);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("fired"));
    f.double_roundtrip(client);
    assert!(scrolled.lock().unwrap().is_empty());

    // Nothing is bound to the other direction.
    pointer_axis(&mut f, 0., -30.);
    f.double_roundtrip(client);
    assert_eq!(scrolled.lock().unwrap().len(), 1);
}

/// A bind for the titlebar only must not eat scrolling over the contents.
#[test]
fn wheel_ticks_outside_the_binds_mouse_region_scroll_the_window() {
    let mut f = fixture(
        r#"binds {
            WheelScrollDown mouse-regions="titlebar" { command "rename workspace to fired"; }
        }"#,
    );
    let (client, scrolled) = window_under_pointer(&mut f);

    pointer_axis(&mut f, 0., 30.);
    f.double_roundtrip(client);
    assert_eq!(scrolled.lock().unwrap().len(), 1);
    assert_ne!(active_workspace_name(&mut f).as_deref(), Some("fired"));
}
