use super::*;

fn geometry_options() -> Options {
    let mut options = Options::default();
    options.layout.border.off = true;
    options.layout.gaps = 0.;
    options.layout.outer_gaps = Default::default();
    options.layout.default_orientation = swayward_config::DefaultOrientation::Horizontal;
    options
}

fn add_window(id: usize, is_floating: bool) -> Op {
    Op::AddWindow {
        params: TestWindowParams {
            is_floating,
            ..TestWindowParams::new(id)
        },
    }
}

#[test]
fn render_positions_keep_stacking_order_and_fullscreen_visibility() {
    let mut layout = check_ops_with_options(
        geometry_options(),
        [
            Op::AddOutput(1),
            add_window(1, false),
            add_window(2, false),
            add_window(3, true),
            add_window(4, true),
        ],
    );
    layout.move_floating_window(
        Some(&3),
        PositionChange::SetFixed(100.),
        PositionChange::SetFixed(120.),
        false,
    );
    layout.move_floating_window(
        Some(&4),
        PositionChange::SetFixed(300.),
        PositionChange::SetFixed(240.),
        false,
    );
    Op::CompleteAnimations.apply(&mut layout);

    let positions = |layout: &Layout<TestWindow>| {
        layout
            .active_workspace()
            .unwrap()
            .tiles_with_render_positions()
            .map(|(tile, pos, visible)| (*tile.window().id(), (pos.x, pos.y), visible))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        positions(&layout),
        [
            (4, (300., 240.), true),
            (3, (100., 120.), true),
            (1, (0., 0.), true),
            (2, (640., 0.), true),
        ],
    );

    layout.activate_window(&1);
    layout.set_fullscreen(&1, true);
    Op::Communicate(1).apply(&mut layout);
    Op::CompleteAnimations.apply(&mut layout);

    assert_eq!(
        positions(&layout),
        [
            (4, (300., 240.), false),
            (3, (100., 120.), false),
            (1, (0., 0.), true),
            (2, (640., 0.), false),
        ],
    );
    assert_eq!(layout.window_center(&4), Some((350, 340).into()));
}

#[test]
fn window_center_finds_placed_windows_across_outputs_and_workspaces() {
    let mut layout = check_ops_with_options(
        geometry_options(),
        [
            Op::AddOutput(1),
            add_window(1, false),
            add_window(2, true),
            Op::AddOutput(2),
            Op::FocusOutput(2),
            add_window(3, false),
        ],
    );
    let output = layout.outputs().find(|o| o.name() == "output2").unwrap();
    output.change_current_state(None, None, None, Some((1280, 100).into()));
    activate_named(&mut layout, "last");
    add_window(4, false).apply(&mut layout);
    Op::Communicate(1).apply(&mut layout);
    Op::Communicate(4).apply(&mut layout);
    Op::CompleteAnimations.apply(&mut layout);

    assert_eq!(layout.window_center(&1), Some((640, 360).into()));
    assert_eq!(layout.window_center(&2), Some((640, 360).into()));
    assert_eq!(layout.window_center(&4), Some((1920, 460).into()));
    assert_eq!(layout.window_center(&5), None);

    layout.move_to_scratchpad(Some(&4));
    assert!(layout.is_scratchpad_hidden(&4));
    assert_eq!(layout.window_center(&4), None);

    // A floating group's leaves belong to the workspace but are not yielded
    // by the standalone floating render iterator used by window_center.
    layout.activate_window(&2);
    layout.split_focused(tiling_tree::Layout::SplitH);
    let workspace = layout.active_workspace().unwrap();
    assert!(workspace.floating_tree_root_for_window(&2).is_some());
    assert!(workspace.has_window(&2));
    assert_eq!(layout.window_center(&2), None);
}
