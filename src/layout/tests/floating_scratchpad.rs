//! Single floating windows and the scratchpad: sizing, constraints, titlebar caches.

use super::*;

#[test]
fn ipc_tiling_membership_uses_pending_fullscreen_for_a_restore_tile() {
    let mut layout = check_ops([
        Op::AddOutput(1),
        Op::AddWindow {
            params: TestWindowParams::new(1),
        },
        Op::ToggleWindowFloating { id: Some(1) },
        Op::AddWindow {
            params: TestWindowParams::new(2),
        },
    ]);
    // No client commit has arrived yet: this window already belongs to the
    // IPC floating list, although its committed sizing mode is still normal.
    layout.set_fullscreen(&1, true);
    let workspace = layout.active_workspace().unwrap();
    let tile = workspace
        .tiling()
        .tiles()
        .find(|tile| *tile.window().id() == 1)
        .unwrap();
    assert!(tile.restore_to_floating);
    let window = tile.window();
    assert_eq!(window.0.sizing_mode.get(), SizingMode::Normal);
    assert_eq!(window.pending_sizing_mode(), SizingMode::Fullscreen);
    let contains_restored = |id: &usize| *id == 1;
    assert!(!workspace.ipc_tiling_tree().any_window(&contains_restored));
    assert!(workspace.ipc_tiling_tree().any_window(&|id| *id == 2));

    // In the opposite direction, a client can still have a fullscreen
    // buffer when the next pending state is maximized. The restore flag
    // alone must not take the tile out of the tiling reply.
    window.0.sizing_mode.set(SizingMode::Fullscreen);
    window.0.pending_sizing_mode.set(SizingMode::Maximized);
    assert!(workspace.ipc_tiling_tree().any_window(&contains_restored));
}

#[test]
fn tiled_window_restores_natural_size_when_first_floated() {
    let mut options = Options::default();
    options.layout.border.off = true;
    let mut layout = check_ops_with_options(
        options,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams {
                    bbox: Rectangle::from_size(Size::from((400, 150))),
                    ..TestWindowParams::new(1)
                },
            },
        ],
    );

    layout.toggle_window_floating(Some(&1));

    let window = layout
        .windows()
        .find(|(_, window)| window.id() == &1)
        .unwrap()
        .1;
    assert_eq!(window.0.requested_size.get(), Some(Size::from((400, 150))));
    let (_, ipc) = layout
        .active_workspace()
        .unwrap()
        .floating()
        .tiles_with_ipc_layouts()
        .next()
        .unwrap();
    assert_eq!(ipc.window_size, (400, 150));
}

#[test]
fn tiled_window_gets_sway_default_size_when_first_moved_to_scratchpad() {
    let mut options = Options::default();
    options.layout.border.off = true;
    let mut layout = check_ops_with_options(
        options,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
        ],
    );

    layout.move_to_scratchpad(Some(&1));
    layout.show_scratchpad(Some(&1));

    let window = layout
        .windows()
        .find(|(_, window)| window.id() == &1)
        .unwrap()
        .1;
    assert_eq!(window.0.requested_size.get(), Some(Size::from((640, 540))));
    let workspace = layout.active_workspace().unwrap();
    let (_, pos) = workspace
        .floating()
        .tiles_with_ipc_layouts()
        .find(|(tile, _)| tile.window().id() == &1)
        .unwrap();
    assert_eq!(pos.tile_pos_in_workspace_view, Some((320., 90.)));
}

/// Sway sizes the view's content, not the decorated container, when a tiled
/// view first enters the scratchpad: container_floating_set_default_size sets
/// content_width/height to half and three quarters of the workspace box and
/// derives the geometry from the content (sway/tree/container.c:896-918).
#[test]
fn tiled_window_scratchpad_default_size_is_the_content_size_with_borders() {
    let mut options = Options::default();
    options.layout.border.off = false;
    options.layout.border.width = 2.;
    let mut layout = check_ops_with_options(
        options,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
        ],
    );

    layout.move_to_scratchpad(Some(&1));
    layout.show_scratchpad(Some(&1));

    let window = layout
        .windows()
        .find(|(_, window)| window.id() == &1)
        .unwrap()
        .1;
    assert_eq!(window.0.requested_size.get(), Some(Size::from((640, 540))));
}

// sway/tree/container.c:990-994: every return to tiling removes the
// container from the scratchpad, including a drag toggled to tiling.
#[test]
fn toggling_a_dragged_scratchpad_window_to_tiling_removes_it_from_the_scratchpad() {
    let mut layout = check_ops([
        Op::AddOutput(1),
        Op::AddWindow {
            params: TestWindowParams::new(1),
        },
    ]);
    layout.move_to_scratchpad(Some(&1));
    layout.show_scratchpad(Some(&1));
    assert!(layout.is_scratchpad_window(&1));

    check_ops_on_layout(
        &mut layout,
        [
            Op::InteractiveMoveBegin {
                window: 1,
                output_idx: 1,
                px: 0.0,
                py: 0.0,
            },
            Op::InteractiveMoveUpdate {
                window: 1,
                dx: 100.0,
                dy: 100.0,
                output_idx: 1,
                px: 0.0,
                py: 0.0,
            },
            Op::ToggleWindowFloating { id: None },
        ],
    );
    assert!(layout.is_scratchpad_window(&1), "still mid-drag");

    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 1 }]);
    assert!(!layout.is_scratchpad_window(&1));
    assert!(layout.scratchpad_is_empty());
}

#[test]
fn scratchpad_default_size_honors_client_size_hints() {
    let mut options = Options::default();
    options.layout.border.off = true;
    let mut layout = check_ops_with_options(
        options,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams {
                    min_max_size: (Size::from((700, 100)), Size::from((800, 400))),
                    ..TestWindowParams::new(1)
                },
            },
        ],
    );

    layout.move_to_scratchpad(Some(&1));
    layout.show_scratchpad(Some(&1));

    let window = layout
        .windows()
        .find(|(_, window)| window.id() == &1)
        .unwrap()
        .1;
    assert_eq!(window.0.requested_size.get(), Some(Size::from((700, 400))));
    let workspace = layout.active_workspace().unwrap();
    let (_, layout) = workspace
        .floating()
        .tiles_with_ipc_layouts()
        .find(|(tile, _)| tile.window().id() == &1)
        .unwrap();
    assert_eq!(layout.tile_pos_in_workspace_view, Some((290., 160.)));
}

#[test]
fn configured_floating_constraints_clamp_resize_requests() {
    let mut options = Options::default();
    options.layout.border.off = true;
    options.layout.floating_minimum_size = swayward_config::FloatingSize {
        width: 60,
        height: 50,
    };
    options.layout.floating_maximum_size = swayward_config::FloatingSize {
        width: 100,
        height: 90,
    };
    let mut params = TestWindowParams::new(1);
    params.is_floating = true;
    let layout = check_ops_with_options(
        options,
        [
            Op::AddOutput(1),
            Op::AddWindow { params },
            Op::SetWindowWidth {
                id: None,
                change: SizeChange::SetFixed(200),
            },
            Op::SetWindowHeight {
                id: None,
                change: SizeChange::SetFixed(10),
            },
        ],
    );

    let window = layout
        .windows()
        .find(|(_, window)| window.id() == &1)
        .unwrap()
        .1;
    assert_eq!(window.0.requested_size.get(), Some(Size::from((100, 50))));
}

#[test]
fn non_finite_floating_proportions_are_noops() {
    let mut layout = check_ops([
        Op::AddOutput(1),
        Op::AddWindow {
            params: TestWindowParams {
                is_floating: true,
                ..TestWindowParams::new(1)
            },
        },
    ]);

    let before = layout
        .active_workspace()
        .unwrap()
        .active_window_visual_rectangle();
    for change in [
        PositionChange::SetProportion(f64::NAN),
        PositionChange::AdjustProportion(f64::NAN),
        PositionChange::SetProportion(f64::INFINITY),
        PositionChange::AdjustProportion(f64::NEG_INFINITY),
    ] {
        layout.move_floating_window(Some(&1), change, PositionChange::AdjustFixed(0.), false);
        assert_eq!(
            layout
                .active_workspace()
                .unwrap()
                .active_window_visual_rectangle(),
            before
        );
        layout.verify_invariants();
    }

    let stored_position = |invalid_change| {
        let mut layout = check_ops([
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
        ]);
        layout.move_floating_window(
            Some(&1),
            PositionChange::SetFixed(100.),
            PositionChange::SetFixed(200.),
            false,
        );
        if let Some((x, y)) = invalid_change {
            layout.move_floating_window(Some(&1), x, y, false);
        }
        layout.toggle_window_floating(Some(&1));
        layout.verify_invariants();
        layout
            .active_workspace()
            .unwrap()
            .active_window_visual_rectangle()
    };
    let control = stored_position(None);
    assert_eq!(
        stored_position(Some((
            PositionChange::SetProportion(f64::NAN),
            PositionChange::AdjustProportion(f64::NAN),
        ))),
        control
    );
}

/// A floating titlebar's cache belongs to its window. It was keyed by the
/// stacking index, so raising a window handed every cached buffer to a
/// different window and each titlebar re-rasterised on the next frame.
#[test]
fn raising_a_floating_window_keeps_each_titlebar_cache_with_its_window() {
    let mut first = TestWindowParams::new(1);
    first.is_floating = true;
    let mut second = TestWindowParams::new(2);
    second.is_floating = true;
    let mut layout = check_ops([
        Op::AddOutput(1),
        Op::AddWindow { params: first },
        Op::AddWindow { params: second },
    ]);
    let before = layout
        .active_workspace()
        .unwrap()
        .floating()
        .titlebar_slots();
    let lower = before.last().unwrap().0;

    layout.activate_window(&lower);

    let after = layout
        .active_workspace()
        .unwrap()
        .floating()
        .titlebar_slots();
    assert_eq!(after.first().unwrap().0, lower, "the window was raised");
    let slot =
        |slots: &[(usize, *const _)], id| slots.iter().find(|(window, _)| *window == id).unwrap().1;
    for id in [1, 2] {
        assert_eq!(slot(&after, id), slot(&before, id));
    }
}

#[test]
fn moving_a_tiny_window_to_scratchpad_with_a_huge_border_does_not_panic() {
    let mut layout = swayward_config::Layout::default();
    layout.border.width = 29_707.;
    check_ops_with_options(
        Options {
            layout,
            ..Default::default()
        },
        vec![
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
            Op::MoveFocusedToScratchpad,
        ],
    );
}

#[test]
fn moving_a_hidden_scratchpad_window_to_an_output_does_not_panic() {
    check_ops([
        Op::AddOutput(1),
        Op::AddWindow {
            params: TestWindowParams::new(2),
        },
        Op::AddOutput(2),
        Op::MoveFocusedToScratchpad,
        Op::MoveWindowToOutput {
            window_id: Some(2),
            output_id: 1,
            target_ws_idx: None,
        },
    ]);
}

/// Floats every tiled view of the active workspace as one group and returns its root.
fn float_active_workspace(layout: &mut Layout<TestWindow>) -> tiling_tree::NodeId {
    let workspace = layout.active_workspace_mut().unwrap();
    workspace.tiling_mut().focus_root();
    let root = workspace.tiling().focus().unwrap();
    workspace.set_container_floating(root, true).unwrap()
}

#[test]
fn hidden_scratchpad_places_distinguish_group_roots_and_descendants() {
    use crate::layout::scratchpad::ScratchpadPlace::{Hidden, InHiddenGroup, NotHidden};

    let mut layout = check_ops([
        Op::AddOutput(1),
        Op::AddWindow {
            params: TestWindowParams::new(1),
        },
        Op::AddWindow {
            params: TestWindowParams::new(2),
        },
        Op::SplitFocused(tiling_tree::Layout::SplitV),
        Op::AddWindow {
            params: TestWindowParams::new(3),
        },
    ]);
    let root = float_active_workspace(&mut layout);
    let workspace = layout.active_workspace().unwrap();
    let tree = workspace.floating().tree(root).unwrap();
    let synthetic = tree.parent_of_node(root).unwrap();
    let leaf = tree.node_for_window(&3).unwrap();
    let split = tree.parent_of_node(leaf).unwrap();
    assert_ne!(split, root);
    layout.move_to_scratchpad(Some(&1));

    for id in [4, 5, 6] {
        Op::AddWindow {
            params: TestWindowParams::new(id),
        }
        .apply(&mut layout);
    }
    layout.move_to_scratchpad(Some(&4));
    let workspace = layout.active_workspace_mut().unwrap();
    let visible = workspace.tiling().node_for_window(&5).unwrap();
    // Use a detached leaf as the group's root, not a split wrapping one view.
    let singleton = workspace.tiling().node_for_window(&6).unwrap();
    let (subtree, old_parent) = workspace.detach_tiling_subtree(singleton).unwrap();
    workspace.tiling_mut().finish_subtree_detach(old_parent);
    let (singleton, _) = workspace.floating_mut().add_tree(
        subtree,
        Rectangle::new((100., 120.).into(), (600., 450.).into()),
    );
    layout.move_to_scratchpad(Some(&6));

    for (node, place) in [
        (root, Hidden),
        (split, InHiddenGroup),
        (leaf, InHiddenGroup),
        (synthetic, NotHidden),
        (visible, NotHidden),
        (singleton, Hidden),
    ] {
        assert_eq!(layout.container_scratchpad_place(node), place, "{node:?}");
    }
    for (id, place) in [(3, InHiddenGroup), (4, Hidden), (5, NotHidden), (6, Hidden)] {
        assert_eq!(layout.window_scratchpad_place(&id), place, "view {id}");
    }
    layout.verify_invariants();
}

#[test]
fn scratchpad_show_respects_explicit_targets_and_prefers_shown_entries_implicitly() {
    for mixed in [false, true] {
        for explicit in [false, true] {
            let mut layout = check_ops([Op::AddOutput(1)]);
            for id in 1..=3 {
                Op::AddWindow {
                    params: TestWindowParams::new(id),
                }
                .apply(&mut layout);
                layout.move_to_scratchpad(Some(&id));
            }
            if mixed {
                assert_eq!(layout.show_scratchpad(Some(&2)), Some(2));
                activate_named(&mut layout, "target");
            }
            let active = layout.active_workspace().unwrap().id();
            layout.verify_invariants();

            let expected = match (mixed, explicit) {
                (_, true) => 3,
                (true, false) => 2,
                (false, false) => 1,
            };
            assert_eq!(
                layout.show_scratchpad(explicit.then_some(&3)),
                Some(expected)
            );
            assert_eq!(layout.window_workspace_id(&expected), Some(active));
            assert_eq!(layout.scratchpad_order(), &[1, 2, 3]);
            for id in 1..=3 {
                let still_hidden = id != expected && !(mixed && id == 2);
                assert_eq!(layout.is_scratchpad_hidden(&id), still_hidden, "view {id}");
            }
            layout.verify_invariants();
        }
    }
}

/// `[criteria] scratchpad show` moves the matched container here from another workspace, a
/// group whole.
#[test]
fn criteria_show_of_a_group_on_another_workspace_shows_that_group() {
    let mut layout = check_ops([
        Op::AddOutput(1),
        Op::AddWindow {
            params: TestWindowParams::new(3),
        },
        Op::MoveFocusedToScratchpad,
        Op::AddWindow {
            params: TestWindowParams::new(1),
        },
        Op::AddWindow {
            params: TestWindowParams::new(2),
        },
    ]);
    float_active_workspace(&mut layout);
    layout.move_to_scratchpad(Some(&1));
    layout.show_scratchpad(Some(&1));
    activate_named(&mut layout, "target");
    let target = layout.active_workspace().unwrap().id();

    assert_eq!(layout.show_scratchpad(Some(&2)), Some(1));

    assert_eq!(layout.window_workspace_id(&1), Some(target));
    assert_eq!(layout.window_workspace_id(&2), Some(target));
    assert!(layout.is_scratchpad_hidden(&3));
    assert_eq!(layout.scratchpad_order(), &[3, 1, 2]);
    layout.verify_invariants();
}

/// Maps scratchpad window `id` and shows it on the active workspace.
fn add_shown_scratchpad_window(layout: &mut Layout<TestWindow>, id: usize) {
    Op::AddWindow {
        params: TestWindowParams::new(id),
    }
    .apply(layout);
    layout.move_to_scratchpad(Some(&id));
    assert_eq!(layout.show_scratchpad(Some(&id)), Some(id));
}

/// Plain `scratchpad show` first focuses an unfocused scratchpad floater on the current
/// workspace, the bottom of the floating list first, and only then fetches one from another
/// workspace (`scratchpad_toggle_auto`, sway/commands/scratchpad.c).
#[test]
fn plain_show_focuses_a_floater_on_the_current_workspace_first() {
    let mut layout = check_ops([Op::AddOutput(1)]);
    add_shown_scratchpad_window(&mut layout, 1);
    let source = layout.active_workspace().unwrap().id();
    activate_named(&mut layout, "target");
    let target = layout.active_workspace().unwrap().id();
    Op::AddWindow {
        params: TestWindowParams::new(4),
    }
    .apply(&mut layout);
    add_shown_scratchpad_window(&mut layout, 2);
    add_shown_scratchpad_window(&mut layout, 3);
    // Raise 2, so the floating list is [3, 2] while the scratchpad order is [1, 2, 3].
    layout.activate_window(&2);
    layout.activate_window(&4);

    layout.show_scratchpad(None);

    assert_eq!(layout.focus().map(|window| *window.id()), Some(3));
    assert_eq!(layout.window_workspace_id(&1), Some(source));
    assert_eq!(layout.window_workspace_id(&2), Some(target));
    assert_eq!(layout.scratchpad_order(), &[1, 2, 3]);
    layout.verify_invariants();
}

#[test]
fn plain_show_focuses_a_group_on_the_current_workspace_first() {
    let mut layout = check_ops([Op::AddOutput(1)]);
    add_shown_scratchpad_window(&mut layout, 1);
    let source = layout.active_workspace().unwrap().id();
    activate_named(&mut layout, "target");
    for id in [2, 3] {
        Op::AddWindow {
            params: TestWindowParams::new(id),
        }
        .apply(&mut layout);
    }
    let root = float_active_workspace(&mut layout);
    layout.move_to_scratchpad(Some(&2));
    layout.show_scratchpad(Some(&2));
    layout.activate_window(&2);
    // Focusing the group root makes a new view map outside the group.
    layout.active_workspace_mut().unwrap().focus_parent();
    Op::AddWindow {
        params: TestWindowParams {
            is_floating: true,
            ..TestWindowParams::new(4)
        },
    }
    .apply(&mut layout);
    assert_eq!(layout.focus().map(|window| *window.id()), Some(4));

    layout.show_scratchpad(None);

    assert_eq!(layout.focus().map(|window| *window.id()), Some(2));
    assert_eq!(layout.window_workspace_id(&1), Some(source));
    let floating = layout.active_workspace().unwrap().floating();
    assert_eq!(floating.stacking_order(), [None, Some(root)]);
    layout.verify_invariants();
}

/// Fullscreens tiled view 2 in `mode` over the unfocused scratchpad floater holding view 1, then
/// checks that plain `scratchpad show` exits fullscreen and focuses and raises the floater.
#[track_caller]
fn check_plain_show_exits_fullscreen(
    layout: &mut Layout<TestWindow>,
    mode: tiling_tree::FullscreenMode,
) {
    // A plain floater above the scratchpad one, so the raise is observable.
    Op::AddWindow {
        params: TestWindowParams {
            is_floating: true,
            ..TestWindowParams::new(5)
        },
    }
    .apply(layout);
    layout.activate_window(&2);
    layout.set_fullscreen_mode(&2, Some(mode));
    assert_eq!(layout.window_own_fullscreen_mode(&2), Some(mode));
    assert_eq!(layout.focus().map(|window| *window.id()), Some(2));
    let floating = layout.active_workspace().unwrap().floating();
    let floater = floating.stacking().last().cloned().unwrap();
    assert_ne!(floating.stacking().first(), Some(&floater));

    assert_eq!(layout.show_scratchpad(None), None);

    assert_eq!(layout.window_own_fullscreen_mode(&2), None);
    let workspace = layout.active_workspace().unwrap();
    assert_eq!(workspace.fullscreen_mode(), None);
    assert_eq!(workspace.floating().stacking().first(), Some(&floater));
    assert_eq!(layout.focus().map(|window| *window.id()), Some(1));
    assert!(!layout.is_scratchpad_hidden(&1));
    layout.verify_invariants();
}

const FULLSCREEN_MODES: [tiling_tree::FullscreenMode; 2] = [
    tiling_tree::FullscreenMode::Workspace,
    tiling_tree::FullscreenMode::Global,
];

/// `scratchpad_toggle_auto` shows the floater with `root_scratchpad_show`, which disables the
/// workspace's and the global fullscreen before it focuses and raises (sway/tree/root.c:157-204).
#[test]
fn plain_show_exits_fullscreen_and_focuses_the_floater() {
    for mode in FULLSCREEN_MODES {
        let mut layout = check_ops([Op::AddOutput(1)]);
        add_shown_scratchpad_window(&mut layout, 1);
        Op::AddWindow {
            params: TestWindowParams::new(2),
        }
        .apply(&mut layout);
        check_plain_show_exits_fullscreen(&mut layout, mode);
    }
}

#[test]
fn plain_show_exits_fullscreen_and_focuses_the_floating_group() {
    for mode in FULLSCREEN_MODES {
        let mut layout = check_ops([Op::AddOutput(1)]);
        for id in [3, 1] {
            Op::AddWindow {
                params: TestWindowParams::new(id),
            }
            .apply(&mut layout);
        }
        float_active_workspace(&mut layout);
        layout.move_to_scratchpad(Some(&1));
        layout.show_scratchpad(Some(&1));
        layout.activate_window(&1);
        // Focusing the group root makes a new view map outside the group.
        layout.active_workspace_mut().unwrap().focus_parent();
        Op::AddWindow {
            params: TestWindowParams {
                is_floating: true,
                ..TestWindowParams::new(2)
            },
        }
        .apply(&mut layout);
        layout.toggle_window_floating(Some(&2));
        check_plain_show_exits_fullscreen(&mut layout, mode);
    }
}

/// A floater transient for the fullscreen view could be focused over it, but the show exits
/// fullscreen all the same.
#[test]
fn plain_show_exits_fullscreen_for_a_transient_floater() {
    for mode in FULLSCREEN_MODES {
        let mut layout = check_ops([
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(2),
            },
            Op::AddWindow {
                params: TestWindowParams {
                    parent_id: Some(2),
                    ..TestWindowParams::new(1)
                },
            },
        ]);
        layout.move_to_scratchpad(Some(&1));
        assert_eq!(layout.show_scratchpad(Some(&1)), Some(1));
        check_plain_show_exits_fullscreen(&mut layout, mode);
    }
}
