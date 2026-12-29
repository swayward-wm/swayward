//! What an output shows, and at which scale.

use smithay::utils::Point;
use swayward_config::Config;

use super::Fixture;
use crate::swayward::DndIcon;
use crate::utils::WinitScale;

/// The icon is drawn at its own offset from the pointer, not at the hotspot of the cursor.
#[test]
fn dnd_icon_overlap_uses_the_icon_offset() {
    let mut f = Fixture::new();
    f.add_output_at(1, (800, 600), Some((0, 0)));
    f.add_output_at(2, (800, 600), Some((800, 0)));
    let (left, right) = (f.niri_output(1), f.niri_output(2));

    let client = f.add_client();
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    let swayward = f.swayward();
    let (_, mapped) = swayward.layout.windows().next().unwrap();
    let surface = mapped.toplevel().wl_surface().clone();
    let pointer = swayward.seat.get_pointer().unwrap();
    pointer.set_location(Point::from((600., 300.)));

    let mut overlaps = |x| {
        swayward.dnd_icon = Some(DndIcon {
            surface: surface.clone(),
            offset: Point::from((x, 0)),
        });
        swayward.refresh_pointer_outputs();
        let outputs = &swayward.outputs_overlapping_pointer;
        (outputs.contains(&left), outputs.contains(&right))
    };
    // The cursor itself keeps the left output.
    assert_eq!(overlaps(0), (true, false));
    assert_eq!(overlaps(100), (true, false));
    assert_eq!(overlaps(101), (true, true));
}

#[test]
fn nested_output_defaults_to_the_scale_of_the_host_window() {
    let mut f = Fixture::new();
    f.add_output(1, (800, 600));
    let output = f.niri_output(1);
    let scale = output.user_data().get_or_insert(WinitScale::default);
    scale.0.set(1.5);

    f.niri_state().reload_output_config();
    assert_eq!(output.current_scale().fractional_scale(), 1.5);

    scale.0.set(2.);
    f.niri_state().reload_output_config();
    assert_eq!(output.current_scale().fractional_scale(), 2.);

    // A configured scale wins.
    let config = Config::parse_mem(r#"output "headless-1" { scale 1.25; }"#).unwrap();
    f.niri_state().reload_config(Ok(config));
    assert_eq!(output.current_scale().fractional_scale(), 1.25);
}
