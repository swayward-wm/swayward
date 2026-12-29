//! Input method popups, and the layer surfaces of the input method on the lock screen.

use std::time::Duration;

use smithay::backend::renderer::element::{Element as _, Id};
use smithay::desktop::PopupManager;
use smithay::reexports::wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use smithay::reexports::wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ZwpTextInputV3;
use smithay::reexports::wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
use smithay::reexports::wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_v2::ZwpInputMethodV2;
use smithay::reexports::wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::Point;
use smithay::wayland::input_method::InputMethodSeat as _;
use swayward_config::Config;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

use super::client::{ClientId, LayerConfigureProps, State};
use super::Fixture;
use crate::render_helpers::{RenderCtx, RenderTarget};

/// Tells [`global`]'s registry apart from the one of the test client.
struct ExtraRegistry;

macro_rules! ignore_events {
    ($($proxy:ty, $data:ty;)*) => {$(
        impl Dispatch<$proxy, $data> for State {
            fn event(
                _state: &mut Self,
                _proxy: &$proxy,
                _event: <$proxy as Proxy>::Event,
                _data: &$data,
                _conn: &Connection,
                _qh: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}

ignore_events! {
    WlRegistry, ExtraRegistry;
    ZwpTextInputManagerV3, ();
    ZwpTextInputV3, ();
    ZwpInputMethodManagerV2, ();
    ZwpInputMethodV2, ();
    ZwpInputPopupSurfaceV2, ();
}

fn global<P>(f: &mut Fixture, client: ClientId) -> P
where
    P: Proxy + 'static,
    State: Dispatch<P, ()>,
{
    let client = f.client(client);
    let global = client
        .state
        .globals
        .iter()
        .find(|global| global.interface == P::interface().name)
        .unwrap();
    let registry = client.display.get_registry(&client.qh, ExtraRegistry);
    registry.bind(global.name, global.version, &client.qh, ())
}

fn bind_input_method(f: &mut Fixture, client: ClientId) -> ZwpInputMethodV2 {
    let manager: ZwpInputMethodManagerV2 = global(f, client);
    let state = &f.client(client).state;
    let input_method = manager.get_input_method(state.seat.as_ref().unwrap(), &state.qh, ());
    f.roundtrip(client);
    input_method
}

/// Enables text input on the focused surface, with the cursor at this rectangle.
fn enable_text_input(f: &mut Fixture, client: ClientId, (x, y, w, h): (i32, i32, i32, i32)) {
    let manager: ZwpTextInputManagerV3 = global(f, client);
    let state = &f.client(client).state;
    let text_input = manager.get_text_input(state.seat.as_ref().unwrap(), &state.qh, ());
    f.double_roundtrip(client);
    text_input.enable();
    text_input.set_cursor_rectangle(x, y, w, h);
    text_input.commit();
    f.double_roundtrip(client);
}

fn map_input_popup(
    f: &mut Fixture,
    client: ClientId,
    input_method: &ZwpInputMethodV2,
    (w, h): (i32, i32),
) {
    let state = &f.client(client).state;
    let surface = state
        .compositor
        .as_ref()
        .unwrap()
        .create_surface(&state.qh, ());
    let viewporter = state.viewporter.as_ref().unwrap();
    let viewport = viewporter.get_viewport(&surface, &state.qh, ());
    viewport.set_destination(w, h);
    input_method.get_input_popup_surface(&surface, &state.qh, ());
    let spbm = state.spbm.as_ref().unwrap();
    let buffer = spbm.create_u32_rgba_buffer(0, 0, 0, u32::MAX, &state.qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    f.double_roundtrip(client);
}

fn map_layer(f: &mut Fixture, client: ClientId, anchor: Anchor, name: &'static str) {
    let layer = f.client(client).create_layer(None, Layer::Overlay, name);
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(anchor),
        size: Some((200, 100)),
        ..Default::default()
    });
    layer.commit();
    f.double_roundtrip(client);
    let layer = f.client(client).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(200, 100);
    layer.ack_last_and_commit();
    f.double_roundtrip(client);
}

/// Locks the session with a lock surface.
fn lock(f: &mut Fixture) -> ClientId {
    f.swayward().set_test_lock_deadline(Duration::from_secs(60));
    let client = f.add_client();
    let state = &mut f.client(client).state;
    let manager = state.session_lock_manager.as_ref().unwrap();
    let lock = manager.lock(&state.qh, ());
    let output = state.outputs.keys().next().unwrap().clone();
    state.create_lock_surface(&lock, &output);
    f.double_roundtrip(client);
    let state = &f.client(client).state;
    state.lock_surfaces[0].ack_and_map(&state.qh, state.spbm.as_ref().unwrap());
    f.double_roundtrip(client);
    assert!(f.swayward().is_locked());
    f.double_roundtrip(client);
    client
}

fn surface_at(f: &mut Fixture, x: f64, y: f64) -> WlSurface {
    let contents = f.swayward().contents_under(Point::from((x, y)));
    contents.surface.unwrap().0
}

fn is_input_method(f: &mut Fixture, surface: &WlSurface) -> bool {
    let input_method = f.swayward().seat.input_method().client();
    input_method.is_some() && surface.client() == input_method
}

/// The alpha of the first rendered element of the surface.
fn rendered_alpha(f: &mut Fixture, surface: &WlSurface) -> Option<f32> {
    let output = f.niri_output(1);
    let id = Id::from_wayland_resource(surface);
    let state = f.niri_state();
    state
        .backend
        .with_primary_renderer(|renderer| {
            let ctx = RenderCtx {
                renderer,
                target: RenderTarget::Output,
                xray: None,
            };
            let elements = state.swayward.render_to_vec(ctx, &output, false);
            elements
                .iter()
                .find(|element| *element.id() == id)
                .map(|element| element.alpha())
        })
        .unwrap()
}

#[test]
fn lock_screen_shows_only_the_layer_surfaces_of_the_input_method() {
    let mut f = Fixture::new();
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1280, 720));
    let keyboard = f.add_client();
    map_layer(&mut f, keyboard, Anchor::Bottom, "keyboard");
    let other = f.add_client();
    map_layer(&mut f, other, Anchor::Top, "other");
    let on_keyboard = (640., 700.);
    let on_other = (640., 20.);

    let keyboard_surface = surface_at(&mut f, on_keyboard.0, on_keyboard.1);
    let other_surface = surface_at(&mut f, on_other.0, on_other.1);
    lock(&mut f);
    let lock_surface = f.swayward().lock_surface_focus().unwrap();

    // Not an input method yet.
    assert_eq!(
        surface_at(&mut f, on_keyboard.0, on_keyboard.1),
        lock_surface
    );
    assert_eq!(rendered_alpha(&mut f, &keyboard_surface), None);

    let _input_method = bind_input_method(&mut f, keyboard);
    assert_eq!(
        surface_at(&mut f, on_keyboard.0, on_keyboard.1),
        keyboard_surface
    );
    assert_eq!(rendered_alpha(&mut f, &keyboard_surface), Some(1.));

    assert_eq!(surface_at(&mut f, on_other.0, on_other.1), lock_surface);
    assert_eq!(rendered_alpha(&mut f, &other_surface), None);
    assert_eq!(rendered_alpha(&mut f, &lock_surface), Some(1.));

    // Keyboard focus stays on the lock surface.
    f.niri_state().update_keyboard_focus();
    assert_eq!(f.swayward().keyboard_focus.surface(), Some(&lock_surface));
}

#[test]
fn input_popup_is_shown_over_the_lock_surface() {
    let mut f = Fixture::new();
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1280, 720));
    let ime = f.add_client();
    let input_method = bind_input_method(&mut f, ime);

    let locker = lock(&mut f);
    enable_text_input(&mut f, locker, (1270, 100, 1, 20));
    map_input_popup(&mut f, ime, &input_method, (100, 50));

    // Below the cursor, and moved left to fit on the output.
    let popup = surface_at(&mut f, 1181., 121.);
    assert!(is_input_method(&mut f, &popup));
    assert_eq!(rendered_alpha(&mut f, &popup), Some(1.));
    for (x, y) in [(1179., 121.), (1181., 119.), (1181., 171.)] {
        let surface = surface_at(&mut f, x, y);
        assert!(!is_input_method(&mut f, &surface), "{x}, {y}");
    }
}

#[test]
fn input_popup_ignores_window_geometry_offset_and_opacity() {
    let config = "
        animations { off; }
        window-rule { opacity 0.5; }
    ";
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1280, 720));
    let ime = f.add_client();
    let input_method = bind_input_method(&mut f, ime);

    let client = f.add_client();
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(1320, 760);
    window.xdg_surface.set_window_geometry(20, 20, 1280, 720);
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    // The cursor is in surface-local coordinates.
    enable_text_input(&mut f, client, (1290, 100, 1, 20));
    map_input_popup(&mut f, ime, &input_method, (100, 50));

    let swayward = f.swayward();
    let (_, mapped) = swayward.layout.windows().next().unwrap();
    let window = mapped.toplevel().wl_surface().clone();
    let (popup, _) = PopupManager::popups_for_surface(&window).next().unwrap();
    let popup = popup.wl_surface().clone();

    // Up to the edge of the output, without padding.
    assert_eq!(surface_at(&mut f, 1279., 125.), popup);
    assert_eq!(surface_at(&mut f, 1181., 125.), popup);
    assert_eq!(surface_at(&mut f, 1179., 125.), window);

    assert_eq!(rendered_alpha(&mut f, &window), Some(0.5));
    assert_eq!(rendered_alpha(&mut f, &popup), Some(1.));
}
