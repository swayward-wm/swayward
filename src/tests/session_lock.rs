use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smithay::reexports::wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::ExtSessionLockV1,
};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle};

use super::client::{ClientId, State};
use super::Fixture;
use crate::swayward::{LockState, RedrawState};

type LockSurfaceConfigure = Arc<Mutex<Option<(u32, u32, u32)>>>;

impl Dispatch<ExtSessionLockSurfaceV1, LockSurfaceConfigure> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        configure: &LockSurfaceConfigure,
        _conn: &Connection,
        _qhandle: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            *configure.lock().unwrap() = Some((serial, width, height));
        }
    }
}

fn begin_lock(fixture: &mut Fixture, client: ClientId) -> ExtSessionLockV1 {
    let client = fixture.client(client);
    let lock = client
        .state
        .session_lock_manager
        .as_ref()
        .unwrap()
        .lock(&client.qh, ());
    client.connection.flush().unwrap();
    lock
}

fn add_lock_surface(
    fixture: &mut Fixture,
    client: ClientId,
    lock: &ExtSessionLockV1,
) -> (ExtSessionLockSurfaceV1, WlSurface, LockSurfaceConfigure) {
    let client = fixture.client(client);
    let surface = client
        .state
        .compositor
        .as_ref()
        .unwrap()
        .create_surface(&client.qh, ());
    let output = client.state.outputs.keys().next().unwrap().clone();
    let configure = LockSurfaceConfigure::default();
    let lock_surface = lock.get_lock_surface(&surface, &output, &client.qh, configure.clone());
    client.connection.flush().unwrap();
    (lock_surface, surface, configure)
}

fn commit_lock_surface(
    fixture: &mut Fixture,
    client: ClientId,
    lock_surface: &ExtSessionLockSurfaceV1,
    surface: &WlSurface,
    configure: &LockSurfaceConfigure,
) {
    let (serial, width, height) = configure.lock().unwrap().take().unwrap();
    let client = fixture.client(client);
    lock_surface.ack_configure(serial);
    let viewport = client
        .state
        .viewporter
        .as_ref()
        .unwrap()
        .get_viewport(surface, &client.qh, ());
    viewport.set_destination(width as i32, height as i32);
    let buffer = client.state.spbm.as_ref().unwrap().create_u32_rgba_buffer(
        0,
        0,
        0,
        u32::MAX,
        &client.qh,
        (),
    );
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, width as i32, height as i32);
    surface.commit();
    client.connection.flush().unwrap();
}

fn dispatch_for(fixture: &mut Fixture, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        fixture
            .state
            .server
            .event_loop
            .dispatch(Duration::from_millis(10), &mut fixture.state.server.state)
            .unwrap();
        fixture.state.server.state.refresh_and_flush_clients();
        fixture.dispatch();
    }
}

fn use_short_lock_deadline(fixture: &mut Fixture) {
    fixture
        .swayward()
        .set_test_lock_deadline(Duration::from_millis(10));
}

fn wait_until(
    fixture: &mut Fixture,
    waiting_for: &str,
    mut ready: impl FnMut(&mut Fixture) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready(fixture) && Instant::now() < deadline {
        dispatch_for(fixture, Duration::from_millis(1));
    }
    assert!(ready(fixture), "timed out waiting for {waiting_for}");
}

fn wait_for_locked(fixture: &mut Fixture, client: ClientId) {
    wait_until(fixture, "the session-lock locked event", |fixture| {
        fixture.client(client).state.session_locked
    });
}

#[test]
fn disconnect_while_waiting_for_surfaces_keeps_the_session_closed() {
    let mut fixture = Fixture::new();
    fixture
        .swayward()
        .set_test_lock_deadline(Duration::from_secs(60));
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    fixture.roundtrip(client);
    drop(lock);
    fixture.disconnect_client(client);
    assert!(matches!(
        fixture.swayward().lock_state,
        LockState::Abandoned
    ));
}

#[test]
fn arming_clears_both_selections_and_pending_activation() {
    use smithay::wayland::selection::data_device::{
        current_data_device_selection_userdata, set_data_device_selection,
    };
    use smithay::wayland::selection::primary_selection::{
        current_primary_selection_userdata, set_primary_selection,
    };
    use smithay::wayland::xdg_activation::XdgActivationTokenData;

    let mut fixture = Fixture::new();
    fixture
        .swayward()
        .set_test_lock_deadline(Duration::from_secs(60));
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let swayward = fixture.swayward();
    set_data_device_selection(
        &swayward.display_handle,
        &swayward.seat,
        vec![String::from("text/plain")],
        std::sync::Arc::from(&b"desktop"[..]),
    );
    set_primary_selection(
        &swayward.display_handle,
        &swayward.seat,
        vec![String::from("text/plain")],
        Arc::from(&b"primary"[..]),
    );
    let (token, _) = swayward
        .activation_state
        .create_external_token(XdgActivationTokenData::default());
    let token = token.clone();
    assert!(current_data_device_selection_userdata(&swayward.seat).is_some());
    assert!(current_primary_selection_userdata(&swayward.seat).is_some());
    assert!(swayward.activation_state.data_for_token(&token).is_some());

    let _lock = begin_lock(&mut fixture, client);
    fixture.roundtrip(client);
    let swayward = fixture.swayward();
    assert!(current_data_device_selection_userdata(&swayward.seat).is_none());
    assert!(current_primary_selection_userdata(&swayward.seat).is_none());
    assert!(swayward.activation_state.data_for_token(&token).is_none());
}

mod data_control {
    use std::fs::File;
    use std::sync::atomic::{AtomicBool, Ordering};

    use smithay::reexports::wayland_protocols_wlr::data_control::v1::client::{
        zwlr_data_control_device_v1 as device, zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
        zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
        zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
    };
    use smithay::wayland::selection::data_device::{
        request_data_device_client_selection, SelectionRequestError,
    };
    use wayland_client::Proxy;

    use super::*;

    wayland_client::delegate_noop!(State: ignore ZwlrDataControlManagerV1);
    wayland_client::delegate_noop!(State: ignore ZwlrDataControlOfferV1);
    wayland_client::delegate_noop!(State: ignore ZwlrDataControlSourceV1);

    impl Dispatch<device::ZwlrDataControlDeviceV1, Arc<AtomicBool>> for State {
        fn event(
            _state: &mut Self,
            _proxy: &device::ZwlrDataControlDeviceV1,
            event: device::Event,
            finished: &Arc<AtomicBool>,
            _conn: &Connection,
            _qh: &QueueHandle<Self>,
        ) {
            if matches!(event, device::Event::Finished) {
                finished.store(true, Ordering::Relaxed);
            }
        }

        wayland_client::event_created_child!(
            State,
            device::ZwlrDataControlDeviceV1,
            [device::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ())]
        );
    }

    #[test]
    fn arming_blocks_existing_control_updates_and_new_devices() {
        let mut fixture = Fixture::new();
        fixture
            .swayward()
            .set_test_lock_deadline(Duration::from_secs(60));
        fixture.add_output(1, (32, 24));
        let owner = fixture.add_client();
        let client = fixture.add_client();
        let (manager, first) = {
            let client = fixture.client(client);
            let global = client
                .state
                .globals
                .iter()
                .find(|global| global.interface == ZwlrDataControlManagerV1::interface().name)
                .unwrap();
            let registry = client.display.get_registry(&client.qh, ());
            let manager: ZwlrDataControlManagerV1 =
                registry.bind(global.name, global.version, &client.qh, ());
            let first = manager.get_data_device(
                client.state.seat.as_ref().unwrap(),
                &client.qh,
                Arc::default(),
            );
            (manager, first)
        };
        let set_selection = |fixture: &mut Fixture| {
            let client = fixture.client(client);
            let source = manager.create_data_source(&client.qh, ());
            source.offer(String::from("text/plain"));
            first.set_selection(Some(&source));
        };
        let selection = |fixture: &mut Fixture| {
            request_data_device_client_selection(
                &fixture.swayward().seat,
                String::from("text/plain"),
                File::create("/dev/null").unwrap().into(),
            )
        };
        set_selection(&mut fixture);
        fixture.roundtrip(client);
        assert!(selection(&mut fixture).is_ok());

        let _lock = begin_lock(&mut fixture, owner);
        fixture.roundtrip(owner);
        assert!(matches!(
            selection(&mut fixture),
            Err(SelectionRequestError::NoSelection)
        ));
        set_selection(&mut fixture);
        let finished = Arc::new(AtomicBool::new(false));
        let ctl = fixture.client(client);
        let _inert =
            manager.get_data_device(ctl.state.seat.as_ref().unwrap(), &ctl.qh, finished.clone());
        fixture.double_roundtrip(client);
        assert!(finished.load(Ordering::Relaxed));
        assert!(matches!(
            selection(&mut fixture),
            Err(SelectionRequestError::NoSelection)
        ));
    }
}

#[test]
fn arming_rejects_and_drains_screencopy() {
    use wayland_client::protocol::wl_shm;

    let mut fixture = Fixture::new();
    fixture
        .swayward()
        .set_test_lock_deadline(Duration::from_secs(60));
    fixture.add_output(1, (32, 24));
    let viewer = fixture.add_client();
    let locker = fixture.add_client();
    let wl_output = fixture.client(viewer).output("headless-1");
    let queued = fixture
        .client(viewer)
        .capture_output(&wl_output, false, None);
    fixture.roundtrip(viewer);
    let buffer =
        fixture
            .client(viewer)
            .create_shm_buffer(32, 24, 128, wl_shm::Format::Xrgb8888, 3072);
    queued.proxy.copy_with_damage(&buffer);
    fixture.roundtrip(viewer);
    assert!(fixture
        .swayward()
        .screencopy_state
        .queues()
        .any(|queue| !queue.is_empty()));

    let _lock = begin_lock(&mut fixture, locker);
    fixture.roundtrip(locker);
    let new = fixture
        .client(viewer)
        .capture_output(&wl_output, false, None);
    fixture.double_roundtrip(viewer);
    assert!(queued.events.lock().unwrap().failed);
    assert!(new.events.lock().unwrap().failed);
}

#[test]
fn arming_refuses_foreign_toplevel_close_and_shortcut_inhibition() {
    use super::windows;

    let mut fixture = Fixture::new();
    fixture
        .swayward()
        .set_test_lock_deadline(Duration::from_secs(60));
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let locker = fixture.add_client();
    let surface = windows::map_window(
        &mut fixture,
        client,
        windows::WindowSpec::titled_size("target", 200, 100),
    );
    let handle = fixture
        .client(client)
        .foreign_toplevel("target")
        .handle
        .clone();

    let _lock = begin_lock(&mut fixture, locker);
    fixture.roundtrip(locker);
    let state = &fixture.client(client).state;
    let _inhibitor = state
        .keyboard_shortcuts_inhibit_manager
        .as_ref()
        .unwrap()
        .inhibit_shortcuts(&surface, state.seat.as_ref().unwrap(), &state.qh, ());
    handle.close();
    fixture.double_roundtrip(client);
    let client = fixture.client(client);
    assert!(!client.window(&surface).close_requested);
    assert!(!client.state.shortcut_inhibitor_events.contains(&true));
}

#[test]
fn takeover_ignores_old_presentations_and_waits_for_every_output() {
    let mut fixture = Fixture::new();
    use_short_lock_deadline(&mut fixture);
    fixture.add_output(1, (800, 600));
    let output = fixture.niri_output(1);
    let owner = fixture.add_client();
    let lock = begin_lock(&mut fixture, owner);
    wait_for_locked(&mut fixture, owner);
    let previous_frame = fixture.swayward().lock_frame(&output);
    drop(lock);
    fixture.disconnect_client(owner);
    wait_until(&mut fixture, "abandonment", |f| {
        matches!(f.swayward().lock_state, LockState::Abandoned)
    });

    let replacement = fixture.add_client();
    fixture.add_output(2, (800, 600));
    let other = fixture.niri_output(2);
    // Model the DRM backend with two flips submitted, but not yet presented.
    for state in fixture.swayward().output_state.values_mut() {
        state.redraw_state = RedrawState::WaitingForVBlank {
            redraw_needed: false,
        };
    }
    let lock = begin_lock(&mut fixture, replacement);
    wait_until(&mut fixture, "replacement waiting on scanout", |f| {
        matches!(f.swayward().lock_state, LockState::Locking(_))
    });
    fixture
        .swayward()
        .lock_frame_presented(&output, previous_frame);
    assert!(fixture.swayward().needs_lock_frame(&output));

    let frame_before_modeset = fixture.swayward().lock_frame(&output);
    fixture.swayward().output_mode_changed(&output);
    fixture
        .swayward()
        .lock_frame_presented(&output, frame_before_modeset);
    assert!(fixture.swayward().needs_lock_frame(&output));
    let current_frame = fixture.swayward().lock_frame(&output);
    fixture
        .swayward()
        .lock_frame_presented(&output, current_frame);
    fixture.double_roundtrip(replacement);
    assert!(!fixture.client(replacement).state.session_locked);

    fixture.swayward().remove_output(&other);
    wait_for_locked(&mut fixture, replacement);
    lock.unlock_and_destroy();
    fixture.roundtrip(replacement);
    assert!(fixture.swayward().output_state[&output]
        .presented_lock_generation
        .is_none());
}

#[test]
fn desktop_transition_snapshots_are_discarded_and_cannot_be_recreated_while_locked() {
    use crate::render_helpers::{RenderCtx, RenderTarget};
    use crate::swayward::OutputRenderElements;

    let mut config = swayward_config::Config::default();
    config.hotkey_overlay.skip_at_startup = true;
    let mut fixture = Fixture::with_config(config);
    fixture.add_output(1, (32, 24));
    fixture
        .niri_state()
        .backend
        .headless()
        .add_renderer()
        .unwrap();
    let output = fixture.niri_output(1);
    let has_snapshot = |fixture: &mut Fixture, create_transition| {
        let state = fixture.niri_state();
        state
            .backend
            .with_primary_renderer(|renderer| {
                if create_transition {
                    state.swayward.do_screen_transition(renderer, Some(60_000));
                }
                let ctx = RenderCtx {
                    renderer,
                    target: RenderTarget::Output,
                    xray: None,
                };
                state
                    .swayward
                    .render_to_vec(ctx, &output, false)
                    .into_iter()
                    .any(|elem| matches!(elem, OutputRenderElements::Texture(_)))
            })
            .unwrap()
    };
    assert!(has_snapshot(&mut fixture, true));

    use_short_lock_deadline(&mut fixture);
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    wait_for_locked(&mut fixture, client);
    assert!(!has_snapshot(&mut fixture, false));
    assert!(!has_snapshot(&mut fixture, true));
    lock.unlock_and_destroy();
    fixture.double_roundtrip(client);
    assert!(
        !has_snapshot(&mut fixture, false),
        "pre-lock snapshot survived until unlock"
    );
}

#[test]
fn a_committed_lock_surface_is_confirmed_before_the_deadline() {
    let mut fixture = Fixture::new();
    // Much longer than wait_until() waits, so that only the commit can finish the lock.
    fixture
        .swayward()
        .set_test_lock_deadline(Duration::from_secs(60));
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    let (lock_surface, surface, configure) = add_lock_surface(&mut fixture, client, &lock);
    fixture.roundtrip(client);
    commit_lock_surface(&mut fixture, client, &lock_surface, &surface, &configure);

    wait_for_locked(&mut fixture, client);
    lock.unlock_and_destroy();
}

#[test]
fn missing_and_late_lock_surface_commits_fall_back_to_the_secure_background() {
    let mut fixture = Fixture::new();
    use_short_lock_deadline(&mut fixture);
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    let (lock_surface, surface, configure) = add_lock_surface(&mut fixture, client, &lock);
    fixture.roundtrip(client);

    wait_for_locked(&mut fixture, client);
    commit_lock_surface(&mut fixture, client, &lock_surface, &surface, &configure);
    wait_until(&mut fixture, "the secure lock background", |fixture| {
        fixture
            .swayward()
            .output_state
            .values()
            .all(|state| state.presented_lock_generation.is_some())
    });
    assert!(fixture.client(client).state.session_locked);
    lock.unlock_and_destroy();
}

#[test]
fn removing_the_only_output_during_lock_wait_confirms_and_readded_output_stays_locked() {
    let mut fixture = Fixture::new();
    use_short_lock_deadline(&mut fixture);
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    fixture.roundtrip(client);

    let output = fixture.niri_output(1);
    fixture.swayward().remove_output(&output);
    wait_for_locked(&mut fixture, client);
    fixture.add_output(1, (800, 600));
    wait_until(
        &mut fixture,
        "the re-added output's secure lock background",
        |fixture| {
            fixture
                .swayward()
                .output_state
                .values()
                .all(|state| state.presented_lock_generation.is_some())
        },
    );
    assert!(fixture.client(client).state.session_locked);
    assert!(!fixture.swayward().output_state.is_empty());
    lock.unlock_and_destroy();
}

#[test]
fn inactive_outputs_are_securely_confirmed_without_a_framebuffer() {
    let mut fixture = Fixture::new();
    use_short_lock_deadline(&mut fixture);
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    fixture.roundtrip(client);
    {
        let state = fixture.niri_state();
        state.swayward.deactivate_monitors(&mut state.backend);
    }

    wait_for_locked(&mut fixture, client);
    lock.unlock_and_destroy();
}

#[test]
fn lock_watchdog_never_queues_over_an_in_flight_frame() {
    let mut fixture = Fixture::new();
    use_short_lock_deadline(&mut fixture);
    fixture.add_output(1, (800, 600));
    fixture
        .swayward()
        .output_state
        .values_mut()
        .next()
        .unwrap()
        .redraw_state = RedrawState::WaitingForVBlank {
        redraw_needed: false,
    };
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    fixture.roundtrip(client);

    wait_until(
        &mut fixture,
        "the lock watchdog to request a redraw",
        |fixture| {
            matches!(
                fixture
                    .swayward()
                    .output_state
                    .values()
                    .next()
                    .unwrap()
                    .redraw_state,
                RedrawState::WaitingForVBlank {
                    redraw_needed: true
                }
            )
        },
    );
    lock.destroy();
}

#[test]
fn a_dead_locker_is_replaced_before_the_outputs_are_blanked() {
    let mut fixture = Fixture::new();
    use_short_lock_deadline(&mut fixture);
    fixture.add_output(1, (800, 600));
    let set_redraw_state = |fixture: &mut Fixture, redraw_state| {
        let mut states = fixture.swayward().output_state.values_mut();
        states.next().unwrap().redraw_state = redraw_state;
    };
    // A frame that never completes keeps the lock waiting for the output.
    set_redraw_state(
        &mut fixture,
        RedrawState::WaitingForVBlank {
            redraw_needed: false,
        },
    );
    let first = fixture.add_client();
    let _first_lock = begin_lock(&mut fixture, first);
    fixture.roundtrip(first);
    wait_until(&mut fixture, "the lock deadline", |fixture| {
        matches!(fixture.swayward().lock_state, LockState::Locking(_))
    });

    // A living locker is not replaced.
    let second = fixture.add_client();
    let refused = begin_lock(&mut fixture, second);
    fixture.roundtrip(second);
    fixture.disconnect_client(first);
    assert!(fixture.swayward().is_locked());

    let lock = begin_lock(&mut fixture, second);
    fixture.roundtrip(second);
    assert!(fixture.swayward().is_locked());
    assert!(!fixture.client(second).state.session_locked);

    set_redraw_state(&mut fixture, RedrawState::Queued);
    wait_for_locked(&mut fixture, second);
    refused.destroy();
    lock.unlock_and_destroy();
    fixture.roundtrip(second);
    assert!(!fixture.swayward().is_locked());
}

#[test]
fn a_skipped_lock_redraw_is_retried_until_the_client_is_confirmed() {
    let mut fixture = Fixture::new();
    use_short_lock_deadline(&mut fixture);
    fixture.add_output(1, (800, 600));
    let client = fixture.add_client();
    let lock = begin_lock(&mut fixture, client);
    fixture.roundtrip(client);
    fixture
        .state
        .server
        .state
        .backend
        .headless()
        .skip_next_render();
    wait_for_locked(&mut fixture, client);
    lock.unlock_and_destroy();
}

#[test]
fn inactive_output_clears_unfinished_animations_and_settles_to_idle() {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (800, 600));
    let output = fixture
        .swayward()
        .output_state
        .keys()
        .next()
        .unwrap()
        .clone();

    let swayward = fixture.swayward();
    swayward.monitors_active = false;
    swayward
        .output_state
        .get_mut(&output)
        .unwrap()
        .unfinished_animations_remain = true;
    swayward.queue_redraw(&output);

    let seq_before = fixture
        .swayward()
        .output_state
        .get(&output)
        .unwrap()
        .frame_callback_sequence;

    wait_until(
        &mut fixture,
        "inactive output estimated VBlank timer to settle to Idle",
        |fixture| {
            matches!(
                fixture
                    .swayward()
                    .output_state
                    .get(&output)
                    .unwrap()
                    .redraw_state,
                RedrawState::Idle
            )
        },
    );

    let state = fixture.swayward().output_state.get(&output).unwrap();
    assert!(!state.unfinished_animations_remain);
    assert_eq!(state.frame_callback_sequence, seq_before.wrapping_add(1));
}
