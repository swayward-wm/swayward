//! A plain left drag on a window border resizes it, as sway does with no
//! modifier held (`sway/sway/input/seatop_default.c:396-410`). Only an edge
//! shared with a sibling counts for a tiled window; an edge against the
//! workspace is left alone (`find_resize_edge`, `:111-118`).
//!
//! `input { gap-resize }` extends the same drag to the gap between two tiled
//! windows, for borderless setups. Sway has no such handle.

use smithay::reexports::wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;
use smithay::utils::Point;
use swayward_config::Config;
use wayland_client::protocol::wl_pointer::ButtonState;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::ClientId;
use super::*;

const OUTPUT: (u16, u16) = (400, 200);
const BTN_LEFT: u32 = 0x110;

fn config(border_resize: bool) -> Config {
    config_from(&format!(
        r#"
        input {{ border-resize {border_resize}; }}
        layout {{
            gaps 0
            default-border "pixel" width=4
            border {{ on; width 4; }}
        }}
        "#
    ))
}

/// Borderless with a 10px gap, left and right edges at x 10 and 390, so the
/// shared gap spans x in [195, 205).
fn gap_config(gap_resize: bool) -> Config {
    config_from(&format!(
        r#"
        input {{ gap-resize {gap_resize}; }}
        layout {{
            gaps 10
            default-border "none"
            border {{ off; }}
        }}
        "#
    ))
}

fn config_from(extra: &str) -> Config {
    Config::parse_mem(&format!("animations {{ off; }}\n{extra}")).unwrap()
}

fn commit_configured(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let window = f.client(id).window(surface);
    let (serial, configure) = window.configures_received.last().unwrap();
    if window.last_acked_configure == Some(*serial) {
        return;
    }
    let size = configure.size;
    window.set_size(size.0 as u16, size.1 as u16);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
}

fn tile_widths(f: &mut Fixture) -> Vec<f64> {
    let workspace = f.swayward().layout.active_workspace().unwrap();
    let mut tiles: Vec<_> = workspace
        .tiles_with_render_positions()
        .map(|(tile, pos, _)| (pos.x, tile.tile_size().w))
        .collect();
    tiles.sort_by(|a, b| a.0.total_cmp(&b.0));
    tiles.into_iter().map(|(_, w)| w).collect()
}

struct Setup {
    f: Fixture,
    id: ClientId,
    pointer: ZwlrVirtualPointerV1,
    surfaces: [WlSurface; 2],
}

fn setup(border_resize: bool) -> Setup {
    setup_with(config(border_resize), [200., 200.])
}

fn setup_with(config: Config, widths: [f64; 2]) -> Setup {
    let mut f = Fixture::with_config(config);
    f.add_output(1, OUTPUT);
    let id = f.add_client();
    let left = windows::map_window(&mut f, id, windows::WindowSpec::sized(100, 100));
    let right = windows::map_window(&mut f, id, windows::WindowSpec::sized(100, 100));
    commit_configured(&mut f, id, &left);
    commit_configured(&mut f, id, &right);
    assert_eq!(tile_widths(&mut f), widths);

    let pointer = {
        let state = &f.client(id).state;
        state
            .virtual_pointer_manager
            .as_ref()
            .unwrap()
            .create_virtual_pointer(state.seat.as_ref(), &state.qh, ())
    };
    Setup {
        f,
        id,
        pointer,
        surfaces: [left, right],
    }
}

/// Presses at `x`, drags by `dx`, releases, all at mid-height, and lets both
/// clients commit whatever size they were configured to.
fn drag(s: &mut Setup, x: u32, dx: i32) {
    let Setup {
        f,
        id,
        pointer,
        surfaces,
    } = s;
    let id = *id;
    let (w, h) = (u32::from(OUTPUT.0), u32::from(OUTPUT.1));
    pointer.motion_absolute(1, x, h / 2, w, h);
    pointer.frame();
    f.roundtrip(id);
    pointer.button(2, BTN_LEFT, ButtonState::Pressed);
    pointer.frame();
    f.roundtrip(id);
    pointer.motion(3, f64::from(dx), 0.);
    pointer.frame();
    f.roundtrip(id);
    pointer.button(4, BTN_LEFT, ButtonState::Released);
    pointer.frame();
    f.double_roundtrip(id);
    for surface in surfaces.iter() {
        commit_configured(f, id, surface);
    }
}

#[test]
fn dragging_a_shared_border_resizes_both_neighbours() {
    let mut s = setup(true);

    // The left window's right border covers x in [196, 200).
    drag(&mut s, 198, 50);

    assert_eq!(tile_widths(&mut s.f), [250., 150.]);
}

#[test]
fn dragging_a_shared_border_stops_at_the_minimum_width() {
    // Sway refuses a drag step that takes either neighbour below MIN_SANE_W, 100px
    // (`container_resize_tiled`, sway/commands/resize.c:113-120), and keeps the drag
    // going (`handle_pointer_motion`, sway/input/seatop_resize_tiling.c:76-110).
    for (direction, clamped) in [(-1., [100., 300.]), (1., [300., 100.])] {
        let mut s = setup(true);
        let (w, h) = (u32::from(OUTPUT.0), u32::from(OUTPUT.1));
        s.pointer.motion_absolute(1, 198, h / 2, w, h);
        s.pointer.frame();
        s.f.roundtrip(s.id);
        s.pointer.button(2, BTN_LEFT, ButtonState::Pressed);
        s.pointer.frame();
        s.f.roundtrip(s.id);

        // One pixel at a time, almost to the output edge.
        for _ in 0..195 {
            s.pointer.motion(3, direction, 0.);
            s.pointer.frame();
            s.f.roundtrip(s.id);
        }
        settle(&mut s.f, s.id, &s.surfaces);
        assert_eq!(tile_widths(&mut s.f), clamped);

        // The button is still held, so moving back resizes again.
        s.pointer.motion(4, -direction * 145., 0.);
        s.pointer.frame();
        s.f.double_roundtrip(s.id);
        settle(&mut s.f, s.id, &s.surfaces);
        assert_eq!(
            tile_widths(&mut s.f),
            [200. + direction * 50., 200. - direction * 50.]
        );
    }
}

#[test]
fn dragging_a_floating_border_stops_at_the_floating_minimum() {
    // Sway's default floating minimum is 75x50 (`floating_calculate_constraints`,
    // sway/tree/container.c:793-829), and a drag adds the borders to it
    // (sway/input/seatop_resize_floating.c:65-84).
    let mut s = setup(true);
    assert!(crate::command::execute(s.f.niri_state(), "floating enable")[0].success);
    assert!(crate::command::execute(s.f.niri_state(), "border pixel 4")[0].success);
    s.f.double_roundtrip(s.id);
    settle(&mut s.f, s.id, &s.surfaces);
    let floating = |f: &mut Fixture| {
        let ws = f.swayward().layout.active_workspace().unwrap();
        let (tile, pos, _) = ws
            .tiles_with_render_positions()
            .find(|(tile, _, _)| ws.is_floating(&tile.window().window))
            .unwrap();
        (pos.x, tile.tile_size().w)
    };
    let (x, width) = floating(&mut s.f);
    assert_eq!(width, 108.);

    drag(&mut s, (x + width) as u32 - 2, -390);

    assert_eq!(floating(&mut s.f), (x, 75. + 2. * 4.));
}

#[test]
fn an_outer_border_is_not_a_resize_handle() {
    let mut s = setup(true);

    // The left window's left border touches the workspace edge.
    drag(&mut s, 1, 50);

    assert_eq!(tile_widths(&mut s.f), [200., 200.]);
}

#[test]
fn border_resize_false_leaves_the_border_inert() {
    let mut s = setup(false);

    drag(&mut s, 198, 50);

    assert_eq!(tile_widths(&mut s.f), [200., 200.]);
}

#[test]
fn dragging_the_gap_between_tiles_resizes_both_neighbours() {
    let mut s = setup_with(gap_config(true), [185., 185.]);

    drag(&mut s, 200, 50);

    // The split is stored as fractions and each tile is rounded on its own,
    // so the left tile may land a pixel short.
    let widths = tile_widths(&mut s.f);
    assert_eq!(widths[1], 135., "{widths:?}");
    assert!((widths[0] - 235.).abs() <= 1., "{widths:?}");
}

#[test]
fn an_outer_gap_is_not_a_resize_handle() {
    let mut s = setup_with(gap_config(true), [185., 185.]);

    drag(&mut s, 5, 50);

    assert_eq!(tile_widths(&mut s.f), [185., 185.]);
}

#[test]
fn gap_resize_is_off_by_default() {
    let mut s = setup_with(gap_config(false), [185., 185.]);

    drag(&mut s, 200, 50);

    assert_eq!(tile_widths(&mut s.f), [185., 185.]);
}

/// `[tabbed: A B] | C`, with `visible` the shown tab and focused.
fn tabbed_setup(visible: &str) -> (Setup, [WlSurface; 3]) {
    let mut s = setup(true);
    let id = s.id;
    let f = &mut s.f;
    let [a, c] = s.surfaces.clone();
    f.client(id).window(&a).set_title("A");
    f.client(id).window(&c).set_title("C");
    assert!(f.swayward().layout.focus_left());
    assert!(crate::command::execute(f.niri_state(), "splith")[0].success);
    let b = windows::map_window(f, id, windows::WindowSpec::sized(100, 100));
    f.client(id).window(&b).set_title("B");
    assert!(crate::command::execute(f.niri_state(), "layout tabbed")[0].success);
    if visible == "A" {
        assert!(crate::command::execute(f.niri_state(), "focus left")[0].success);
    }
    let all = [a, b, c];
    settle(f, id, &all);
    assert_eq!(focused_title(f).as_deref(), Some(visible));
    (s, all)
}

fn settle(f: &mut Fixture, id: ClientId, surfaces: &[WlSurface]) {
    for _ in 0..3 {
        for surface in surfaces {
            commit_configured(f, id, surface);
        }
    }
}

fn focused_title(f: &mut Fixture) -> Option<String> {
    use crate::layout::LayoutElement as _;
    f.swayward().layout.focus().map(|mapped| mapped.title())
}

/// C's width: the tab container and C share the output, so it measures
/// where the boundary between them sits.
fn right_width(f: &mut Fixture) -> f64 {
    use crate::layout::LayoutElement as _;
    let ws = f.swayward().layout.active_workspace().unwrap();
    ws.tiles_with_render_positions()
        .find(|(tile, _, _)| tile.window().title() == "C")
        .map(|(tile, _, _)| tile.tile_size().w)
        .unwrap()
}

/// Where C is drawn.
fn right_x(f: &mut Fixture) -> f64 {
    use crate::layout::LayoutElement as _;
    let ws = f.swayward().layout.active_workspace().unwrap();
    ws.tiles_with_render_positions()
        .find(|(tile, _, _)| tile.window().title() == "C")
        .map(|(_, pos, _)| pos.x)
        .unwrap()
}

#[test]
fn every_tab_resizes_from_the_border_it_shares_with_a_neighbour() {
    // The first tab once found its tab siblings as a "neighbour" across its
    // right edge, so the drag resized nothing. Sway only counts an exactly
    // parallel split (`sway/sway/commands/resize.c:45-64`).
    for visible in ["A", "B"] {
        let (mut s, all) = tabbed_setup(visible);
        drag(&mut s, 198, 50);
        settle(&mut s.f, s.id, &all);

        assert_eq!(right_width(&mut s.f), 150., "tab {visible} shown");
        assert_eq!(focused_title(&mut s.f).as_deref(), Some(visible));
    }
}

/// Recommits `surface` like a client drawing its own decorations: the buffer
/// is `margin` larger on every side than the window geometry, and the
/// default input region covers all of it.
fn commit_with_csd_margin(f: &mut Fixture, id: ClientId, surface: &WlSurface, margin: i32) {
    let window = f.client(id).window(surface);
    let (w, h) = window.configures_received.last().unwrap().1.size;
    window.set_size((w + margin * 2) as u16, (h + margin * 2) as u16);
    window.xdg_surface.set_window_geometry(margin, margin, w, h);
    window.commit();
    f.double_roundtrip(id);
}

#[test]
fn a_tiled_window_input_margin_does_not_cover_the_gap() {
    // Sway clips a tiled view to its geometry, input included
    // (`sway/sway/tree/view.c:1032-1062`), so the resize margin a client keeps
    // around its own decorations never reaches into the gap.
    let mut s = setup_with(gap_config(true), [185., 185.]);
    let left = s.surfaces[0].clone();
    commit_with_csd_margin(&mut s.f, s.id, &left, 10);

    let output = s.f.niri_output(1);
    let over_gap =
        s.f.swayward()
            .layout
            .window_under(&output, (200., 100.).into());
    assert!(over_gap.is_none(), "the margin takes the gap");

    // `drag` recommits both windows at their configured size after the
    // release, which only affects what happens afterwards.
    drag(&mut s, 200, 50);
    let widths = tile_widths(&mut s.f);
    assert_eq!(widths[1], 135., "{widths:?}");
}

#[test]
fn a_popup_over_the_gap_keeps_its_input() {
    // Only the toplevel is clipped: a menu that opens across the gap still
    // takes the click there, rather than the gap handle.
    let mut s = setup_with(gap_config(true), [185., 185.]);
    let right = s.surfaces[1].clone();
    let parent = s.f.client(s.id).window(&right).xdg_surface.clone();
    // A 100x100 popup centred on the right window's top-left corner, at
    // (205, 10), spans the gap at x in [195, 205) from y 10 down.
    let popup = s.f.client(s.id).create_popup(&parent).surface.clone();
    popup.commit();
    s.f.double_roundtrip(s.id);
    // The test client acks popup configures itself.
    let buffer = {
        let window = s.f.client(s.id).window(&right);
        window
            .spbm
            .create_u32_rgba_buffer(0, 0, 0, u32::MAX, &window.qh, ())
    };
    // Scale the single-pixel buffer up to the 100x100 the positioner asked for.
    let viewport = {
        let state = &s.f.client(s.id).state;
        state
            .viewporter
            .as_ref()
            .unwrap()
            .get_viewport(&popup, &state.qh, ())
    };
    viewport.set_destination(100, 100);
    popup.attach(Some(&buffer), 0, 0);
    popup.commit();
    s.f.double_roundtrip(s.id);

    let output = s.f.niri_output(1);
    let hit =
        s.f.swayward()
            .layout
            .window_under(&output, (200., 30.).into())
            .map(|(_, hit)| matches!(hit, crate::layout::HitType::Input { .. }));
    assert_eq!(hit, Some(true), "the popup lost its input over the gap");
}

/// Three 200px columns `A | B | C` with animations left on.
fn animated_columns() -> (Fixture, ClientId, ZwlrVirtualPointerV1, [WlSurface; 3]) {
    let config = Config::parse_mem(
        r#"
        input { border-resize true; }
        layout {
            gaps 0
            default-border "pixel" width=4
            border { on; width 4; }
        }
        "#,
    )
    .unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, (600, 200));
    let id = f.add_client();
    let surfaces = ["A", "B", "C"].map(|title| {
        windows::map_window(
            &mut f,
            id,
            windows::WindowSpec::titled_size(title, 100, 100),
        )
    });
    settle(&mut f, id, &surfaces);
    // Let the opening and insertion animations finish, so only the resize is
    // in flight below.
    f.swayward().clock.set_complete_instantly(true);
    f.swayward().layout.advance_animations();
    f.swayward().clock.set_complete_instantly(false);
    // Keep the resize at its first frame even while clients commit sizes.
    f.swayward().clock.set_rate(0.);
    assert_eq!(
        rendered_edges(&mut f),
        [(0., 200.), (200., 400.), (400., 600.)]
    );

    let pointer = {
        let state = &f.client(id).state;
        state
            .virtual_pointer_manager
            .as_ref()
            .unwrap()
            .create_virtual_pointer(state.seat.as_ref(), &state.qh, ())
    };
    (f, id, pointer, surfaces)
}

type ColumnEdges = [(f64, f64); 3];
type EdgeSample = (u64, ColumnEdges);

/// The left and right edge each of A, B and C is drawn at right now: the
/// render position, move animation included, and the animated tile width.
fn rendered_edges(f: &mut Fixture) -> ColumnEdges {
    use crate::layout::LayoutElement as _;
    let ws = f.swayward().layout.active_workspace().unwrap();
    ["A", "B", "C"].map(|title| {
        ws.tiles_with_render_positions()
            .find(|(tile, _, _)| tile.window().title() == title)
            .map(|(tile, pos, _)| (pos.x, pos.x + tile.animated_tile_size().w))
            .unwrap()
    })
}

/// Presses the border at `x`, drags it by `dx` and holds, lets every client
/// commit its new size, then samples the rendered edges at several points of
/// the animations the drag started.
fn edges_during_drag(x: u32, dx: i32) -> Vec<EdgeSample> {
    let (mut f, id, pointer, surfaces) = animated_columns();
    pointer.motion_absolute(1, x, 100, 600, 200);
    pointer.frame();
    f.roundtrip(id);
    pointer.button(2, BTN_LEFT, ButtonState::Pressed);
    pointer.frame();
    f.roundtrip(id);
    pointer.motion(3, f64::from(dx), 0.);
    pointer.frame();
    f.double_roundtrip(id);
    settle(&mut f, id, &surfaces);
    sample_resize_edges(&mut f)
}

fn sample_resize_edges(f: &mut Fixture) -> Vec<EdgeSample> {
    use crate::layout::LayoutElement as _;
    let ws = f.swayward().layout.active_workspace().unwrap();
    for (tile, _, _) in ws.tiles_with_render_positions() {
        assert_eq!(
            tile.render_offset(),
            Point::default(),
            "{} has a move offset after resize",
            tile.window().title(),
        );
    }

    // Resume the clock, then step it by hand without dispatching in between.
    let clock = &mut f.swayward().clock;
    let start = clock.now_unadjusted();
    clock.now();
    clock.set_rate(1.);
    [0, 16, 50, 100, 200, 2000]
        .into_iter()
        .map(|ms| {
            let state = f.swayward();
            state
                .clock
                .set_unadjusted(start + std::time::Duration::from_millis(ms));
            state.layout.advance_animations();
            (ms, rendered_edges(f))
        })
        .collect()
}

fn assert_edge_stays(samples: &[EdgeSample], edge: &str, expected: f64) {
    let (window, right) = match edge {
        "A.left" => (0, false),
        "B.left" => (1, false),
        "B.right" => (1, true),
        "C.right" => (2, true),
        _ => unreachable!(),
    };
    for (ms, edges) in samples {
        let (left_x, right_x) = edges[window];
        let actual = if right { right_x } else { left_x };
        assert!(
            (actual - expected).abs() <= 1.,
            "{edge} is drawn at {actual} instead of {expected}, {ms} ms into the resize: {samples:?}"
        );
    }
}

#[test]
fn dragging_the_left_border_keeps_the_right_edge_still_while_animating() {
    // Issue #57: the window slid to its new origin at its new width, so its
    // right edge overlapped the neighbour until the slide finished. No IPC
    // request reports a mid-animation render position, so no oracle row can
    // observe this.
    // Grab B's left border [200, 204), not A's right border.
    let samples = edges_during_drag(201, -50);

    let last = samples.last().unwrap().1;
    assert_eq!(last, [(0., 150.), (150., 400.), (400., 600.)]);
    assert_edge_stays(&samples, "A.left", 0.);
    assert_edge_stays(&samples, "B.right", 400.);
    assert_edge_stays(&samples, "C.right", 600.);
}

#[test]
fn dragging_the_right_border_keeps_the_neighbours_far_edge_still_while_animating() {
    // Issue #57, the other direction: the right neighbour shrank at once
    // while still sliding, pulling its right edge off the output edge.
    let samples = edges_during_drag(398, 50);

    let last = samples.last().unwrap().1;
    assert_eq!(last, [(0., 200.), (200., 450.), (450., 600.)]);
    assert_edge_stays(&samples, "A.left", 0.);
    assert_edge_stays(&samples, "B.left", 200.);
    assert_edge_stays(&samples, "C.right", 600.);
}

#[test]
fn resizing_with_a_command_does_not_slide_the_tiles() {
    for (command, expected) in [
        (
            "resize grow right 50 px",
            [(0., 200.), (200., 450.), (450., 600.)],
        ),
        (
            "resize grow width 50 px",
            [(0., 175.), (175., 425.), (425., 600.)],
        ),
    ] {
        let (mut f, id, _pointer, surfaces) = animated_columns();
        assert!(crate::command::execute(f.niri_state(), "focus left")[0].success);
        assert_eq!(focused_title(&mut f).as_deref(), Some("B"));
        assert!(crate::command::execute(f.niri_state(), command)[0].success);
        f.double_roundtrip(id);
        settle(&mut f, id, &surfaces);

        for (ms, edges) in sample_resize_edges(&mut f) {
            assert_eq!(edges, expected, "{command}: {ms} ms into the resize");
        }
    }
}

/// Every shared border must be drawn at one place: no gap, no overlap.
#[track_caller]
fn assert_lockstep(f: &mut Fixture, when: &str) {
    let edges = rendered_edges(f);
    let [a, b, c] = edges;
    assert_eq!(a.0, 0., "{when}: {edges:?}");
    assert_eq!(a.1, b.0, "A and B come apart {when}: {edges:?}");
    assert_eq!(b.1, c.0, "B and C come apart {when}: {edges:?}");
    assert_eq!(c.1, 600., "{when}: {edges:?}");
}

fn press_border(f: &mut Fixture, id: ClientId, pointer: &ZwlrVirtualPointerV1, x: u32) {
    pointer.motion_absolute(1, x, 100, 600, 200);
    pointer.frame();
    f.roundtrip(id);
    pointer.button(2, BTN_LEFT, ButtonState::Pressed);
    pointer.frame();
    f.roundtrip(id);
}

fn drag_step(f: &mut Fixture, id: ClientId, pointer: &ZwlrVirtualPointerV1, dx: f64) {
    pointer.motion(3, dx, 0.);
    pointer.frame();
    f.double_roundtrip(id);
}

#[test]
fn a_dragged_border_moves_in_lockstep_while_clients_catch_up() {
    // Issue #69: the tiles took their new origins at once but their new sizes only as each
    // client committed, so every step of a drag opened a gap as wide as the pointer had moved
    // since. Both sides of the border have to move in the same frame.
    for (x, dx, expected) in [
        (201, -15., [(0., 140.), (140., 400.), (400., 600.)]),
        (201, 15., [(0., 260.), (260., 400.), (400., 600.)]),
        (398, -15., [(0., 200.), (200., 340.), (340., 600.)]),
        (398, 15., [(0., 200.), (200., 460.), (460., 600.)]),
    ] {
        for reverse in [false, true] {
            let (mut f, id, pointer, mut surfaces) = animated_columns();
            if reverse {
                surfaces.reverse();
            }
            press_border(&mut f, id, &pointer, x);
            for step in 0..2 {
                let when = |what: &str| format!("{what}, x {x} dx {dx} step {step}");
                drag_step(&mut f, id, &pointer, dx);
                assert_lockstep(&mut f, &when("before any commit"));
                for (i, surface) in surfaces.iter().enumerate() {
                    commit_configured(&mut f, id, surface);
                    assert_lockstep(&mut f, &when(&format!("after commit {i}")));
                    if i == 1 {
                        // The pointer does not wait for the clients.
                        drag_step(&mut f, id, &pointer, dx);
                        assert_lockstep(&mut f, &when("after moving on"));
                    }
                }
            }
            // Releasing sends a configure of its own, without the `resizing` state.
            pointer.button(4, BTN_LEFT, ButtonState::Released);
            pointer.frame();
            f.double_roundtrip(id);
            assert_lockstep(&mut f, "after the release");
            for _ in 0..3 {
                for surface in &surfaces {
                    commit_configured(&mut f, id, surface);
                    assert_lockstep(&mut f, "while settling");
                }
            }
            assert_eq!(rendered_edges(&mut f), expected, "x {x} dx {dx}");
        }
    }
}

#[test]
fn a_command_resize_moves_in_lockstep_while_clients_catch_up() {
    let (mut f, id, _pointer, surfaces) = animated_columns();
    assert!(crate::command::execute(f.niri_state(), "focus left")[0].success);
    assert!(crate::command::execute(f.niri_state(), "resize grow width 50 px")[0].success);
    f.double_roundtrip(id);
    assert_lockstep(&mut f, "before any commit");
    for surface in &surfaces {
        commit_configured(&mut f, id, surface);
        assert_lockstep(&mut f, "between commits");
    }
    assert_eq!(
        rendered_edges(&mut f),
        [(0., 175.), (175., 425.), (425., 600.)]
    );
}

#[test]
fn a_client_that_never_answers_does_not_hold_the_border() {
    let (mut f, id, pointer, _surfaces) = animated_columns();
    press_border(&mut f, id, &pointer, 201);
    drag_step(&mut f, id, &pointer, -50.);
    assert_lockstep(&mut f, "before any commit");
    assert_eq!(rendered_edges(&mut f)[1].0, 200.);

    // No client commits; sway applies the layout anyway once its transaction times out
    // (`handle_timeout`, sway/desktop/transaction.c).
    let clock = &mut f.swayward().clock;
    let start = clock.now_unadjusted();
    clock.now();
    clock.set_rate(1.);
    clock.set_unadjusted(start + std::time::Duration::from_secs(1));
    f.swayward().layout.advance_animations();
    assert_eq!(rendered_edges(&mut f)[1].0, 150.);
    assert!(!f.swayward().layout.are_animations_ongoing(None));
}

#[test]
fn the_held_resize_limit_ignores_the_animation_speed() {
    // `animations { slowdown }` scales the adjusted clock, but an unresponsive client must hold
    // the border for 300 ms of real time either way.
    for rate in [0.1, 10.] {
        let (mut f, id, pointer, _surfaces) = animated_columns();
        // Pin the clock to a base time with this rate already in effect.
        let clock = &mut f.swayward().clock;
        clock.now();
        clock.set_rate(rate);
        press_border(&mut f, id, &pointer, 201);
        drag_step(&mut f, id, &pointer, -50.);
        assert_eq!(rendered_edges(&mut f)[1].0, 200., "rate {rate}");

        let start = f.swayward().clock.now_unadjusted();
        for (ms, expected) in [(100, 200.), (400, 150.)] {
            let state = f.swayward();
            state
                .clock
                .set_unadjusted(start + std::time::Duration::from_millis(ms));
            state.layout.advance_animations();
            assert_eq!(
                rendered_edges(&mut f)[1].0,
                expected,
                "rate {rate}, {ms} ms in"
            );
        }
    }
}

#[test]
fn a_hidden_tab_does_not_hold_the_border() {
    // Sway configures hidden views but does not wait for them
    // (`transaction_commit`, sway/desktop/transaction.c:853-862).
    let (mut s, [a, b, c]) = tabbed_setup("B");
    let configures = s.f.client(s.id).window(&a).configures_received.len();
    let (w, h) = (u32::from(OUTPUT.0), u32::from(OUTPUT.1));
    s.pointer.motion_absolute(1, 198, h / 2, w, h);
    s.pointer.frame();
    s.f.roundtrip(s.id);
    s.pointer.button(2, BTN_LEFT, ButtonState::Pressed);
    s.pointer.frame();
    s.f.roundtrip(s.id);
    // A never commits, so from the second step on it still owes an answer to the first.
    for step in 1..=4 {
        let old_x = 200. + f64::from(step - 1) * 20.;
        let visible_configures =
            [&b, &c].map(|surface| s.f.client(s.id).window(surface).configures_received.len());
        drag_step(&mut s.f, s.id, &s.pointer, 20.);
        for (surface, before) in [&b, &c].into_iter().zip(visible_configures) {
            assert!(
                s.f.client(s.id).window(surface).configures_received.len() > before,
                "step {step}: a visible window was not asked to resize"
            );
        }
        assert_eq!(right_x(&mut s.f), old_x, "step {step}: before any commit");
        commit_configured(&mut s.f, s.id, &b);
        assert_eq!(right_x(&mut s.f), old_x, "step {step}: C has not committed");
        commit_configured(&mut s.f, s.id, &c);

        assert_eq!(
            right_x(&mut s.f),
            old_x + 20.,
            "step {step}: waits for the hidden tab"
        );
        assert_eq!(right_width(&mut s.f), 400. - (old_x + 20.), "step {step}");
    }
    let hidden = s.f.client(s.id).window(&a);
    assert!(
        hidden.configures_received.len() > configures,
        "the hidden tab was not asked to resize"
    );
}

/// Runs one compositor cycle, frame included, `ms` after `start`.
fn frame_at(f: &mut Fixture, start: std::time::Duration, ms: u64) {
    let state = f.niri_state();
    state
        .swayward
        .clock
        .set_unadjusted(start + std::time::Duration::from_millis(ms));
    state.refresh_and_flush_clients();
}

/// The width each of A, B and C has committed, with the borders around it.
fn committed_widths(f: &mut Fixture) -> [f64; 3] {
    use crate::layout::LayoutElement as _;
    let ws = f.swayward().layout.active_workspace().unwrap();
    ["A", "B", "C"].map(|title| {
        ws.tiles_with_render_positions()
            .find(|(tile, _, _)| tile.window().title() == title)
            .map(|(tile, _, _)| f64::from(tile.window().size().w) + 8.)
            .unwrap()
    })
}

#[test]
fn a_timed_out_resize_shows_the_commits_that_did_arrive() {
    // Issue #79: the hold ran out before the transaction it waits for, so the new geometry was
    // drawn around the old buffer of a client whose new one was ready but still blocked.
    let (mut f, id, pointer, surfaces) = animated_columns();
    press_border(&mut f, id, &pointer, 201);
    drag_step(&mut f, id, &pointer, -90.);
    // B answers in time, A never does.
    commit_configured(&mut f, id, &surfaces[1]);
    assert_eq!(committed_widths(&mut f), [200., 200., 200.]);
    assert_lockstep(&mut f, "while A is awaited");

    let start = f.swayward().clock.now_unadjusted();
    for frame in 0..4 {
        frame_at(&mut f, start, 400 + frame * 16);
        let [a, b, _] = rendered_edges(&mut f);
        let committed = committed_widths(&mut f)[1];
        assert_eq!(b.1 - b.0, committed, "frame {frame}: B's frame and buffer");
        assert_eq!(a.1, b.0, "frame {frame}");
    }
    assert_eq!(
        rendered_edges(&mut f),
        [(0., 110.), (110., 400.), (400., 600.)]
    );
}

#[test]
fn a_window_that_lags_behind_its_slot_keeps_its_border_on_the_slot() {
    // Issue #79: past the time limit a growing tile was still drawn at the size of its old
    // buffer, with a hole as wide as the resize next to it. Sway puts the borders around the
    // container's own box (`arrange_container`, sway/desktop/transaction.c).
    for (x, dx, expected) in [
        (201, -90., [(0., 110.), (110., 400.), (400., 600.)]),
        (398, 90., [(0., 200.), (200., 490.), (490., 600.)]),
    ] {
        let (mut f, id, pointer, _surfaces) = animated_columns();
        press_border(&mut f, id, &pointer, x);
        drag_step(&mut f, id, &pointer, dx);
        let start = f.swayward().clock.now_unadjusted();
        for frame in 0..3 {
            frame_at(&mut f, start, 400 + frame * 16);
            assert_lockstep(&mut f, &format!("x {x} dx {dx} frame {frame}"));
        }
        assert_eq!(rendered_edges(&mut f), expected, "x {x} dx {dx}");
        assert_eq!(committed_widths(&mut f), [200., 200., 200.]);
    }
}

/// Commits the configured size rounded down to a whole number of cells, as a terminal does.
fn commit_cells(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let window = f.client(id).window(surface);
    let (serial, configure) = window.configures_received.last().unwrap();
    if window.last_acked_configure == Some(*serial) {
        return;
    }
    let (w, h) = configure.size;
    window.set_size((w - w % 17) as u16, h as u16);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
}

#[test]
fn windows_that_round_their_size_down_keep_their_borders_together() {
    // A terminal commits a whole number of cells, which leaves a strip of its slot empty.
    let (mut f, id, pointer, surfaces) = animated_columns();
    press_border(&mut f, id, &pointer, 201);
    for step in 0..3 {
        drag_step(&mut f, id, &pointer, -25.);
        assert_lockstep(&mut f, &format!("step {step} before any commit"));
        for surface in &surfaces {
            commit_cells(&mut f, id, surface);
            assert_lockstep(&mut f, &format!("step {step} between commits"));
        }
    }
    assert_eq!(
        rendered_edges(&mut f),
        [(0., 125.), (125., 400.), (400., 600.)]
    );
}

#[test]
fn a_layout_change_during_a_resize_does_not_leave_commits_blocked() {
    let (mut f, id, pointer, surfaces) = animated_columns();
    press_border(&mut f, id, &pointer, 201);
    drag_step(&mut f, id, &pointer, -90.);
    commit_configured(&mut f, id, &surfaces[1]);
    assert_eq!(committed_widths(&mut f)[1], 200.);

    // The new geometry is on screen at once, so B's answer must not wait for A's.
    assert!(crate::command::execute(f.niri_state(), "splitv")[0].success);
    assert!(crate::command::execute(f.niri_state(), "gaps inner all set 2")[0].success);
    f.double_roundtrip(id);
    assert_eq!(committed_widths(&mut f)[1], 290.);
}

#[test]
fn a_border_waits_for_the_commit_before_it_animates() {
    // Closing a window resizes the others with an animation that starts at their commits. The
    // border must not run ahead to the new slot and then start over from the old one.
    let (mut f, id, pointer, surfaces) = animated_columns();
    press_border(&mut f, id, &pointer, 201);
    drag_step(&mut f, id, &pointer, 25.);
    for surface in &surfaces {
        commit_cells(&mut f, id, surface);
    }
    pointer.button(4, BTN_LEFT, ButtonState::Released);
    pointer.frame();
    f.double_roundtrip(id);
    for surface in &surfaces {
        commit_cells(&mut f, id, surface);
    }
    let width = |f: &mut Fixture| {
        use crate::layout::LayoutElement as _;
        let ws = f.swayward().layout.active_workspace().unwrap();
        ws.tiles_with_render_positions()
            .find(|(tile, _, _)| tile.window().title() == "A")
            .map(|(tile, _, _)| tile.animated_tile_size().w)
            .unwrap()
    };
    assert_eq!(width(&mut f), 225.);

    let window = f.client(id).window(&surfaces[2]);
    window.attach_null();
    window.commit();
    f.double_roundtrip(id);
    assert_eq!(width(&mut f), 225., "before the commit");
    for surface in &surfaces[..2] {
        commit_cells(&mut f, id, surface);
    }
    f.swayward().clock.set_complete_instantly(true);
    f.swayward().layout.advance_animations();
    let slot = width(&mut f);
    assert!(slot > 300., "after the commit: {slot}");
    let [a, b] = ["A", "B"].map(|title| {
        use crate::layout::LayoutElement as _;
        let ws = f.swayward().layout.active_workspace().unwrap();
        ws.tiles_with_render_positions()
            .find(|(tile, _, _)| tile.window().title() == title)
            .map(|(tile, pos, _)| (pos.x, pos.x + tile.animated_tile_size().w))
            .unwrap()
    });
    assert_eq!((a.0, a.1, b.1), (0., b.0, 600.));
}

#[test]
fn an_unmap_does_not_wait_for_a_resize_transaction() {
    // A null buffer has no size to line up with the other clients', so it applies at once
    // whether it answers the resize itself or follows an answer that is still blocked.
    for (ack, answer_first) in [(true, false), (false, false), (true, true)] {
        let when = format!("ack {ack}, answer first {answer_first}");
        let (mut f, id, pointer, surfaces) = animated_columns();
        press_border(&mut f, id, &pointer, 201);
        drag_step(&mut f, id, &pointer, -90.);
        // B's answer waits for A and C, and C never answers.
        commit_configured(&mut f, id, &surfaces[1]);
        if answer_first {
            commit_configured(&mut f, id, &surfaces[0]);
        }
        assert_eq!(committed_widths(&mut f), [200., 200., 200.], "{when}");

        let window = f.client(id).window(&surfaces[0]);
        window.attach_null();
        if ack && !answer_first {
            window.ack_last();
        }
        window.commit();
        f.roundtrip(id);

        let mapped = f.swayward().layout.windows().count();
        assert_eq!(mapped, 2, "{when}: the unmap is blocked");

        // The clients that are left still resize together.
        f.double_roundtrip(id);
        for surface in &surfaces[1..] {
            commit_configured(&mut f, id, surface);
        }
        f.swayward().clock.set_complete_instantly(true);
        f.swayward().layout.advance_animations();
        let ws = f.swayward().layout.active_workspace().unwrap();
        let width: f64 = ws
            .tiles_with_render_positions()
            .map(|(tile, _, _)| tile.animated_tile_size().w)
            .sum();
        assert_eq!(width, 600., "{when}");
    }
}
