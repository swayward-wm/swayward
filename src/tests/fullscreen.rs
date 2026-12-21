use client::ClientId;
use insta::assert_snapshot;
use smithay::utils::Point;
use swayward_config::Config;
use wayland_client::protocol::wl_surface::WlSurface;

use super::*;
use crate::layout::LayoutElement as _;

// Sets up a fixture with two outputs and 100×100 window.
fn set_up() -> (Fixture, ClientId, WlSurface) {
    set_up_with_config(Config::default())
}

fn set_up_with_config(config: Config) -> (Fixture, ClientId, WlSurface) {
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));

    let id = f.add_client();
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(id);

    (f, id, surface)
}

#[test]
fn windowed_fullscreen() {
    let (mut f, id, surface) = set_up();

    let _ = f.client(id).window(&surface).recent_configures();

    let swayward = f.swayward();
    let mapped = swayward.layout.windows().next().unwrap().1;
    let window_id = mapped.window.clone();

    // Enable windowed fullscreen.
    swayward.layout.toggle_windowed_fullscreen(&window_id);
    f.double_roundtrip(id);

    // Should request fullscreen state with the tiled size.
    let window = f.client(id).window(&surface);
    assert_snapshot!(
        window.format_recent_configures(),
        @"size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated, Fullscreen]"
    );

    let mapped = f.swayward().layout.windows().next().unwrap().1;
    // Not committed yet.
    assert!(!mapped.is_windowed_fullscreen());

    // Commit in response.
    let window = f.client(id).window(&surface);
    window.ack_last_and_commit();
    f.roundtrip(id);

    let mapped = f.swayward().layout.windows().next().unwrap().1;
    // Now it is committed.
    assert!(mapped.is_windowed_fullscreen());

    // Disable windowed fullscreen.
    f.swayward().layout.toggle_windowed_fullscreen(&window_id);
    f.double_roundtrip(id);

    // Should request without fullscreen state with the tiled size.
    let window = f.client(id).window(&surface);
    assert_snapshot!(
        window.format_recent_configures(),
        @"size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated]"
    );

    let mapped = f.swayward().layout.windows().next().unwrap().1;
    // Not committed yet.
    assert!(mapped.is_windowed_fullscreen());

    // Commit in response.
    let window = f.client(id).window(&surface);
    window.ack_last_and_commit();
    f.roundtrip(id);

    let mapped = f.swayward().layout.windows().next().unwrap().1;
    // Now it is committed.
    assert!(!mapped.is_windowed_fullscreen());
}

#[test]
fn windowed_fullscreen_chain() {
    let (mut f, id, surface) = set_up();

    let _ = f.client(id).window(&surface).recent_configures();

    let mapped = f.swayward().layout.windows().next().unwrap().1;
    let window_id = mapped.window.clone();

    f.swayward().layout.toggle_windowed_fullscreen(&window_id);
    f.roundtrip(id);
    f.swayward().layout.toggle_windowed_fullscreen(&window_id);
    f.roundtrip(id);
    f.swayward().layout.toggle_windowed_fullscreen(&window_id);
    f.roundtrip(id);
    f.swayward().layout.toggle_windowed_fullscreen(&window_id);
    f.double_roundtrip(id);

    // Should be four configures matching the four requests.
    let window = f.client(id).window(&surface);
    assert_snapshot!(
        window.format_recent_configures(),
        @"
    size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated, Fullscreen]
    size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated]
    size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated, Fullscreen]
    size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated]
    "
    );

    let window = f.client(id).window(&surface);
    let serials = Vec::from_iter(
        window.configures_received[window.configures_received.len() - 4..]
            .iter()
            .map(|(s, _c)| *s),
    );

    let get_state = |f: &mut Fixture| {
        let mapped = f.swayward().layout.windows().next().unwrap().1;
        format!(
            "fs {}, wfs {}",
            mapped.sizing_mode().is_fullscreen(),
            mapped.is_windowed_fullscreen()
        )
    };

    let mut states = vec![get_state(&mut f)];
    for serial in serials {
        let window = f.client(id).window(&surface);
        window.xdg_surface.ack_configure(serial);
        window.commit();
        f.roundtrip(id);
        states.push(get_state(&mut f));
    }

    // We expect fs to always be false (because each Fullscreen state request corresponded to a
    // windowed fullscreen), and wfs to toggle on and off.
    assert_snapshot!(
        states.join("\n"),
        @r"
    fs false, wfs false
    fs false, wfs true
    fs false, wfs false
    fs false, wfs true
    fs false, wfs false
    "
    );
}

#[test]
fn interactive_move_unfullscreen_to_tiling_restores_size() {
    let (mut f, id, surface) = set_up();

    let _ = f.client(id).window(&surface).recent_configures();

    let swayward = f.swayward();
    let mapped = swayward.layout.windows().next().unwrap().1;
    let window = mapped.window.clone();
    swayward.layout.set_fullscreen(&window, true);
    f.double_roundtrip(id);

    // This should request a fullscreen size.
    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated, Fullscreen]"
    );

    // Start an interactive move which causes an unfullscreen.
    let output = f.niri_output(1);
    let swayward = f.swayward();
    let mapped = swayward.layout.windows().next().unwrap().1;
    let window = mapped.window.clone();
    swayward
        .layout
        .interactive_move_begin(window.clone(), &output, Point::default());
    swayward.layout.interactive_move_update(
        &window,
        Point::from((1000., 0.)),
        output,
        Point::default(),
    );
    f.double_roundtrip(id);

    // This should request the tiled size.
    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated]"
    );
}

#[test]
fn interactive_move_unmaximize_to_tiling_restores_size() {
    let (mut f, id, surface) = set_up();

    let _ = f.client(id).window(&surface).recent_configures();

    let swayward = f.swayward();
    let mapped = swayward.layout.windows().next().unwrap().1;
    let window = mapped.window.clone();
    swayward.layout.set_maximized(&window, true);
    f.double_roundtrip(id);

    // This should request a maximized size.
    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated, Maximized]"
    );

    // Start an interactive move which causes an unmaximize.
    let output = f.niri_output(1);
    let swayward = f.swayward();
    let mapped = swayward.layout.windows().next().unwrap().1;
    let window = mapped.window.clone();
    swayward
        .layout
        .interactive_move_begin(window.clone(), &output, Point::default());
    swayward.layout.interactive_move_update(
        &window,
        Point::from((1000., 0.)),
        output,
        Point::default(),
    );
    f.double_roundtrip(id);

    // This should request the tiled size.
    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"size: 1920 × 1080, bounds: 1920 × 1080, states: [Activated]"
    );
}

#[test]
fn fullscreen_max_size() {
    let config = r#"
    window-rule {
        open-fullscreen true
        max-width 500
        max-height 700
    }
    "#;
    let config = Config::parse_mem(config).unwrap();
    let (mut f, id, surface) = set_up_with_config(config);

    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"
    size: 500 × 700, bounds: 1920 × 1080, states: [Fullscreen]
    size: 500 × 700, bounds: 1920 × 1080, states: [Fullscreen, Activated]
    "
    );
}

#[test]
fn fullscreen_min_size() {
    let config = r#"
    window-rule {
        open-fullscreen true
        min-width 2000
        min-height 3000
    }
    "#;
    let config = Config::parse_mem(config).unwrap();
    let (mut f, id, surface) = set_up_with_config(config);

    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"
    size: 2000 × 3000, bounds: 1920 × 1080, states: [Fullscreen]
    size: 2000 × 3000, bounds: 1920 × 1080, states: [Fullscreen, Activated]
    "
    );
}

#[test]
fn maximized_max_size() {
    let config = r#"
    window-rule {
        open-maximized-to-edges true
        max-width 500
        max-height 700
    }
    "#;
    let config = Config::parse_mem(config).unwrap();
    let (mut f, id, surface) = set_up_with_config(config);

    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"
    size: 500 × 700, bounds: 1920 × 1080, states: [Maximized]
    size: 500 × 700, bounds: 1920 × 1080, states: [Maximized, Activated]
    "
    );
}

#[test]
fn maximized_min_size() {
    let config = r#"
    window-rule {
        open-maximized-to-edges true
        min-width 2000
        min-height 3000
    }
    "#;
    let config = Config::parse_mem(config).unwrap();
    let (mut f, id, surface) = set_up_with_config(config);

    assert_snapshot!(
        f.client(id).window(&surface).format_recent_configures(),
        @"
    size: 2000 × 3000, bounds: 1920 × 1080, states: [Maximized]
    size: 2000 × 3000, bounds: 1920 × 1080, states: [Maximized, Activated]
    "
    );
}
