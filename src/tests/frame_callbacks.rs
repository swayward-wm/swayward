//! Frame callbacks and the suspended state of windows that are not visible.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithay::backend::renderer::element::{
    Id, RenderElementPresentationState, RenderElementState, RenderElementStates,
};
use smithay::output::Output;
use smithay::reexports::wayland_protocols::xdg::shell::client::xdg_toplevel::State as ToplevelState;
use swayward_config::Config;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::{ClientId, SyncData};
use super::Fixture;

/// Opens one window with a compositor that knows no surface is visible until told otherwise.
fn set_up(config: &str) -> (Fixture, ClientId, WlSurface) {
    set_up_with_suspend_delay(config, None)
}

/// How long the fixture waits before suspending an out-of-sight window.
///
/// The production default is `window::mapped::SUSPEND_DELAY` (3 s). Tests that only need to
/// straddle the expiry arm the *same* real calloop timer on this budget
/// instead, which keeps the hidden configure, the token cancellation and the
/// id/version checks intact while costing milliseconds. Long enough that a
/// `double_roundtrip` before expiry cannot overrun it on a loaded machine.
const TEST_SUSPEND_DELAY: Duration = Duration::from_millis(300);

/// Same as [`set_up`], but optionally shortens the real suspend timer.
fn set_up_with_suspend_delay(
    config: &str,
    suspend_delay: Option<Duration>,
) -> (Fixture, ClientId, WlSurface) {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    assert_eq!(
        f.swayward().test_suspend_delay(),
        // The literal, not `window::mapped::SUSPEND_DELAY`: comparing the
        // default against the same constant it is read from would stay green
        // if the shipped delay were ever shortened to suit a test.
        Duration::from_secs(3),
        "shipped builds must keep the 3 s out-of-sight suspend delay"
    );
    if let Some(delay) = suspend_delay {
        // Set before the first dispatch, so the window is never armed with the
        // production delay first.
        f.swayward().set_test_suspend_delay(delay);
    }
    f.niri_state().backend.headless().set_tracks_visibility();
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    let surface = map_window(&mut f, client);
    (f, client, surface)
}

fn map_window(f: &mut Fixture, client: ClientId) -> WlSurface {
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(400, 300);
    window.ack_last_and_commit();
    f.double_roundtrip(client);
    // Respond to all configures, and take the frame callbacks that come with them.
    f.client(client).window(&surface).ack_last_and_commit();
    f.double_roundtrip(client);
    surface
}

fn request_frame(f: &mut Fixture, client: ClientId, surface: &WlSurface) -> Arc<SyncData> {
    let callback = Arc::new(SyncData::default());
    surface.frame(&f.client(client).qh, callback.clone());
    surface.commit();
    f.double_roundtrip(client);
    callback
}

fn is_done(f: &mut Fixture, client: ClientId, callback: &SyncData) -> bool {
    f.double_roundtrip(client);
    callback.done.load(Ordering::Relaxed)
}

/// Marks the only window as rendered, like a backend that composites.
fn present_window(f: &mut Fixture, output: &Output) {
    let swayward = f.swayward();
    let (_, mapped) = swayward.layout.windows().next().unwrap();
    let id = Id::from_wayland_resource(mapped.toplevel().wl_surface());
    let mut states = RenderElementStates::default();
    states.states.insert(
        id,
        RenderElementState {
            visible_area: 1,
            presentation_state: RenderElementPresentationState::Rendering { reason: None },
            needs_capture: false,
        },
    );
    swayward.update_primary_scanout_output(output, &states);
}

/// Recomputes visibility without pumping the event loop, the way a render pass
/// would, and reports whether the only window's suspend timer is now armed.
///
/// Doing this synchronously is what makes the "hidden but not yet suspended"
/// phase observable: a `dispatch` in between could let the timer fire first.
fn refresh_visibility_and_await_suspension(f: &mut Fixture) -> bool {
    let state = f.niri_state();
    state.swayward.refresh_window_states(&state.backend);
    let (_, mapped) = state.swayward.layout.windows().next().unwrap();
    mapped.is_awaiting_suspension()
}

fn is_suspended(f: &mut Fixture, client: ClientId, surface: &WlSurface) -> bool {
    f.double_roundtrip(client);
    let window = f.client(client).window(surface);
    let (_, configure) = window.configures_received.last().unwrap();
    configure.states.contains(&ToplevelState::Suspended)
}

fn wait_for(f: &mut Fixture, what: &str, mut ready: impl FnMut(&mut Fixture) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready(f) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn dispatch_for(f: &mut Fixture, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        f.dispatch();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn invisible_window_gets_no_frame_callbacks_until_forced() {
    let (mut f, client, surface) = set_up("");
    let output = f.niri_output(1);

    let callback = request_frame(&mut f, client, &surface);
    // Longer than the previous unconditional 1 FPS.
    dispatch_for(&mut f, Duration::from_millis(2100));
    f.swayward().send_frame_callbacks(&output, true);
    assert!(!is_done(&mut f, client, &callback));

    f.swayward().force_send_frame_callbacks();
    assert!(is_done(&mut f, client, &callback));
}

#[test]
fn offscreen_fps_keeps_an_invisible_window_going() {
    let (mut f, client, surface) = set_up("window-rule { offscreen-fps 20; }");
    assert_eq!(f.swayward().send_throttle_frame_callbacks(), 20.);

    let start = Instant::now();
    for _ in 0..20 {
        let callback = request_frame(&mut f, client, &surface);
        wait_for(&mut f, "a throttled frame callback", |f| {
            is_done(f, client, &callback)
        });
    }
    // One second until the first timer, then one second for 20 frames.
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(900), "{elapsed:?}");
}

/// The headless backend doesn't know what is visible, so everything stays at 1 FPS.
#[test]
fn headless_backend_keeps_sending_frame_callbacks() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    let surface = map_window(&mut f, client);

    let callback = request_frame(&mut f, client, &surface);
    wait_for(&mut f, "a fallback frame callback", |f| {
        is_done(f, client, &callback)
    });
}

#[test]
fn invisible_cast_target_gets_frame_callbacks_from_its_output() {
    let (mut f, client, surface) = set_up("");
    let output = f.niri_output(1);

    let callback = request_frame(&mut f, client, &surface);
    f.swayward().send_frame_callbacks(&output, true);
    assert!(!is_done(&mut f, client, &callback));

    let swayward = f.swayward();
    swayward
        .layout
        .with_windows_mut(|mapped, _| mapped.set_is_window_cast_target(true));
    // Even with the monitors powered off.
    swayward.send_frame_callbacks(&output, false);
    assert!(is_done(&mut f, client, &callback));
}

#[test]
fn visible_window_gets_frame_callbacks_only_on_a_powered_output() {
    let (mut f, client, surface) = set_up("");
    let output = f.niri_output(1);
    present_window(&mut f, &output);

    let state = f.niri_state();
    state.swayward.deactivate_monitors(&mut state.backend);
    let callback = request_frame(&mut f, client, &surface);
    dispatch_for(&mut f, Duration::from_millis(100));
    assert!(!is_done(&mut f, client, &callback));

    let state = f.niri_state();
    state.swayward.activate_monitors(&mut state.backend);
    wait_for(&mut f, "a frame callback after powering on", |f| {
        is_done(f, client, &callback)
    });

    // Sway's `output power off` works per output.
    f.swayward().output_power.insert(output.name(), false);
    let callback = request_frame(&mut f, client, &surface);
    dispatch_for(&mut f, Duration::from_millis(100));
    assert!(!is_done(&mut f, client, &callback));
}

/// A visible window survives past the deadline; a hidden one is suspended only
/// once the real timer expires, and is unsuspended again on show and render.
///
/// Runs on the shortened fixture delay. `set_up_with_suspend_delay` pins the
/// shipped 3 s default on the way in, so this cannot drift into testing a
/// weakened production timer.
#[test]
fn window_is_suspended_after_three_seconds_out_of_sight() {
    let (mut f, client, surface) = set_up_with_suspend_delay("", Some(TEST_SUSPEND_DELAY));
    let output = f.niri_output(1);
    present_window(&mut f, &output);

    // Hiding in the scratchpad leaves the last scanout output set.
    dispatch_for(&mut f, TEST_SUSPEND_DELAY + Duration::from_millis(100));
    assert!(!is_suspended(&mut f, client, &surface));
    assert!(crate::command::execute(f.niri_state(), "move scratchpad")[0].success);
    let hidden_at = Instant::now();
    // Hidden, so the timer is armed; not suspended, because it has not expired
    // yet. Checked synchronously, before anything pumps the event loop, so a
    // scheduler pause cannot turn this into a flake.
    assert!(
        refresh_visibility_and_await_suspension(&mut f),
        "hiding the window must arm the suspend timer without firing it"
    );
    wait_for(&mut f, "the hidden window to be suspended", |f| {
        is_suspended(f, client, &surface)
    });
    assert!(hidden_at.elapsed() >= TEST_SUSPEND_DELAY);

    assert!(crate::command::execute(f.niri_state(), "scratchpad show")[0].success);
    f.dispatch();
    present_window(&mut f, &output);
    assert!(!is_suspended(&mut f, client, &surface));
}

#[test]
fn suspending_does_not_ask_for_a_new_frame() {
    let (mut f, client, surface) = set_up_with_suspend_delay("", Some(TEST_SUSPEND_DELAY));
    let callback = request_frame(&mut f, client, &surface);
    wait_for(&mut f, "the invisible window to be suspended", |f| {
        is_suspended(f, client, &surface)
    });
    let output = f.niri_output(1);
    f.swayward().send_frame_callbacks(&output, true);
    assert!(!is_done(&mut f, client, &callback));
}

/// A subsurface commit shows that the window is not unmapping after all.
#[test]
fn subsurface_commit_releases_the_unmap_snapshot() {
    let (mut f, client, surface) = set_up("");
    f.niri_state().backend.headless().add_renderer().unwrap();

    let (first, first_role) = f.client(client).state.create_subsurface(&surface).clone();
    let (second, second_role) = f.client(client).state.create_subsurface(&surface).clone();
    second_role.set_desync();
    surface.commit();
    f.double_roundtrip(client);

    first_role.destroy();
    first.destroy();
    f.double_roundtrip(client);
    assert!(has_unmap_snapshot(&mut f));

    let window = f.client(client).window(&surface);
    let buffer = window
        .spbm
        .create_u32_rgba_buffer(0, 0, 0, 0, &window.qh, ());
    second.attach(Some(&buffer), 0, 0);
    second.commit();
    f.double_roundtrip(client);
    assert!(!has_unmap_snapshot(&mut f));
}

fn has_unmap_snapshot(f: &mut Fixture) -> bool {
    let workspace = f.swayward().layout.active_workspace_mut().unwrap();
    let has_snapshot = workspace.tiles().any(|tile| tile.has_unmap_snapshot());
    has_snapshot
}
