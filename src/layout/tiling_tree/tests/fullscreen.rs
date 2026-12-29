use super::*;

#[test]
fn mapping_under_fullscreen_preserves_focus_and_sibling_percents() {
    let mut t = tree((1920., 1080.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    let mapped = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert_eq!(t.focus(), Some(fullscreen));
    let first_geometry = t.geometry(first).unwrap();
    assert_eq!(first_geometry.size.w, t.view_size().w / 2.);
    assert_eq!(ipc_deco_rect(&t, 3), None);
    let TreeNode::Split { children, .. } = &t.nodes[&t.root].value else {
        panic!("root must be a split");
    };
    assert_eq!(children.percents().len(), 3);
    assert_eq!(t.nodes[&first].parent, Some(t.root));
    assert_eq!(t.nodes[&mapped].parent, Some(t.root));
    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let percents = children
        .iter()
        .map(|child| match child {
            IpcNode::Leaf { percent, .. } => *percent,
            IpcNode::Split { .. } => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(percents, [Some(0.5), Some(1.), Some(0.)]);
    t.check_invariants();
}

#[test]
fn fullscreen_leaf_reports_pending_area_percent_without_changing_siblings() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let percents = children
        .iter()
        .map(|child| match child {
            IpcNode::Leaf { percent, .. } => *percent,
            IpcNode::Split { .. } => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(percents, [Some(427. / 1280.), Some(1.), Some(426. / 1280.)]);
}

#[test]
fn nested_fullscreen_leaf_reports_area_relative_to_pending_parent() {
    let mut t = tree((1920., 1080.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let upper = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(upper, Layout::SplitV);
    let fullscreen = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("second child must be a split");
    };
    let IpcNode::Leaf { percent, .. } = &children[1] else {
        panic!("second nested child must be a leaf");
    };
    assert_eq!(*percent, Some(2.));
}

#[test]
fn mapping_under_fullscreen_tab_keeps_normal_ipc_state() {
    let mut t = tree((1920., 1080.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let first = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(first, Layout::Tabbed);
    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    assert!(t.set_node_fullscreen(first, Some(FullscreenMode::Workspace)));

    let mapped = t.add_tile(tile(4, t.view_size()), InsertTarget::Focused);

    assert!(!t.mapped_under_fullscreen.contains(&mapped));
    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("tabbed container must be a split");
    };
    assert!(matches!(
        &children[2],
        IpcNode::Leaf {
            percent: Some(1.),
            mapped_under_fullscreen: false,
            moved_under_fullscreen: None,
            ..
        }
    ));
    t.check_invariants();
}

// random seed 95 step 12: a view added directly to a tabbed workspace under
// its fullscreen child stays unarranged, like any other workspace child.
#[test]
fn mapping_under_fullscreen_into_tabbed_workspace_stays_unarranged() {
    let mut t = tree((1920., 1080.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Tabbed);
    assert!(t.set_node_fullscreen(first, Some(FullscreenMode::Workspace)));

    let mapped = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert!(t.mapped_under_fullscreen.contains(&mapped));
    assert_eq!(t.focus(), Some(first));
    t.check_invariants();
}

// random seeds 88 step 10 and 159 step 9: a view mapped into a split
// container while the workspace is fullscreen is arranged with its siblings
// (`arrange_container(parent)` in `view_map`) but does not take focus.
#[test]
fn mapping_into_container_under_fullscreen_is_arranged_without_focus() {
    let mut t = tree((1920., 1080.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let first = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(first, Layout::SplitV);
    assert!(t.set_node_fullscreen(first, Some(FullscreenMode::Workspace)));

    let mapped = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert!(!t.mapped_under_fullscreen.contains(&mapped));
    assert_eq!(t.focus(), Some(first));
    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("first child must be the split container");
    };
    assert!(matches!(
        &children[1],
        IpcNode::Leaf {
            percent: Some(0.5),
            mapped_under_fullscreen: false,
            moved_under_fullscreen: None,
            ..
        }
    ));
    t.check_invariants();
}

#[test]
fn mapping_fullscreen_window_replaces_existing_fullscreen() {
    let mut t = tree((1920., 1080.), 0.);
    let first_window = TestWindow::new(1);
    first_window.0.requested_mode.set(SizingMode::Fullscreen);
    let first = t.add_tile(
        tile_from(first_window, t.view_size()),
        InsertTarget::Focused,
    );
    let second_window = TestWindow::new(2);
    second_window.0.requested_mode.set(SizingMode::Fullscreen);
    let second = t.add_tile(
        tile_from(second_window, t.view_size()),
        InsertTarget::Focused,
    );

    assert_eq!(t.fullscreen_node(), Some(second));
    assert_eq!(t.fullscreen_mode(first), None);
    assert_eq!(t.fullscreen_mode(second), Some(FullscreenMode::Workspace));
    t.check_invariants();
}

#[test]
fn moving_a_fullscreen_leaf_reveals_later_windows_in_the_source_tree() {
    let mut source = tree((1920., 1080.), 0.);
    let first = source.add_tile(tile(1, source.view_size()), InsertTarget::Focused);
    let fullscreen = source.add_tile(tile(2, source.view_size()), InsertTarget::Focused);
    assert!(source.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));
    let mapped = source.add_tile(tile(3, source.view_size()), InsertTarget::Focused);
    source.remove_tile_node(fullscreen).unwrap();

    let IpcNode::Split { children, .. } = source.ipc_tree() else {
        panic!("root must be a split");
    };
    assert!(matches!(
        &children[..],
        [
            IpcNode::Leaf {
                id,
                mapped_under_fullscreen: false,
                moved_under_fullscreen: None,
                ..
            },
            IpcNode::Leaf {
                id: revealed,
                mapped_under_fullscreen: false,
                moved_under_fullscreen: None,
                ..
            },
        ] if *id == first && *revealed == mapped
    ));
}

#[test]
fn unfullscreening_another_node_preserves_the_active_fullscreen() {
    let mut t = tree((1920., 1080.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);

    assert!(t.set_node_fullscreen(second, Some(FullscreenMode::Workspace)));
    assert!(!t.set_node_fullscreen(first, None));
    assert_eq!(t.fullscreen_node(), Some(second));
    t.check_invariants();
}

#[test]
fn fullscreen_leaf_blocks_directional_focus_escape() {
    let mut t = tree((1920., 1080.), 0.);
    let _first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);

    assert!(t.set_node_fullscreen(second, Some(FullscreenMode::Workspace)));
    assert!(!t.focus_direction(Direction::Left));
    assert_eq!(t.focus(), Some(second));
    t.check_invariants();
}

#[test]
fn fullscreen_container_restricts_focus_and_move_to_its_subtree() {
    let mut t = tree((1920., 1080.), 0.);
    let _left = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let upper = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(upper, Layout::SplitV);
    let lower = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    let branch = t.nodes[&lower].parent.unwrap();

    assert!(t.set_node_fullscreen(branch, Some(FullscreenMode::Workspace)));
    assert!(t.activate_window(&2));
    assert!(!t.focus_direction(Direction::Left));
    assert_eq!(t.focus(), Some(upper));
    assert!(!t.move_direction(upper, Direction::Left));
    assert_eq!(t.nodes[&upper].parent, Some(branch));
    assert!(t.activate_window(&3));
    assert!(t.focus_direction(Direction::Up));
    assert_eq!(t.focus(), Some(upper));
    assert_eq!(t.fullscreen_node(), Some(branch));
    assert_eq!(t.visible_leaves(), HashSet::from([upper, lower]));
    t.check_invariants();
}

#[test]
fn fullscreen_and_maximize_survive_tree_mutations() {
    let mut t = tree((1920., 1080.), 0.);
    let first_window = TestWindow::new(1);
    let first_state = first_window.clone();
    let first = t.add_tile(
        tile_from(first_window, t.view_size()),
        InsertTarget::Focused,
    );
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);

    assert!(t.set_fullscreen(&1, true));
    assert_eq!(first_state.0.requested_mode.get(), SizingMode::Fullscreen);
    assert!(first_state.0.received_transaction.get());
    assert!(!t.move_direction(first, Direction::Right));
    assert!(t.is_active_pending_fullscreen());
    assert_eq!(first_state.0.requested_mode.get(), SizingMode::Fullscreen);

    assert!(t.set_fullscreen(&1, false));
    assert!(t.set_maximized(&1, true));
    assert_eq!(first_state.0.requested_mode.get(), SizingMode::Maximized);
    t.move_subtree_to_first(first);
    assert_eq!(first_state.0.requested_mode.get(), SizingMode::Maximized);
    assert!(t.geometry(second).is_some());
    t.check_invariants();
}

#[test]
fn stacked_siblings_keep_their_geometry_while_one_is_fullscreen() {
    let mut t = tree((1000., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Stacked);

    assert!(t.set_node_fullscreen(second, Some(FullscreenMode::Workspace)));

    assert_eq!(t.geometry(first).unwrap().loc.y, t.titlebar_height * 2.);
    assert_eq!(
        t.geometry(second),
        Some(Rectangle::from_size(t.view_size()))
    );
}

/// Sway zeroes a fullscreen container's deco_rect (`get_deco_rect`,
/// sway/sway/ipc-json.c:543-553); swayward reports no titlebar box.
#[test]
fn fullscreen_suppresses_titlebar() {
    let mut t = tree((1000., 800.), 0.);
    let id = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    assert!(ipc_deco_rect(&t, 1).is_some());
    assert!(t.set_fullscreen(&1, true));
    assert!(ipc_deco_rect(&t, 1).is_none());
    assert_eq!(t.geometry(id).unwrap().loc.y, 0.);
}

#[test]
fn fullscreen_ignores_default_inner_gaps() {
    let mut t = tree((1000., 800.), 16.);
    let id = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    assert!(t.set_fullscreen(&1, true));

    assert_eq!(t.geometry(id), Some(Rectangle::from_size(t.view_size())));
    assert_eq!(
        t.tiles_with_render_positions().next().unwrap().1,
        Point::default()
    );
}

// random seed 88 step 10: mapping a sibling of a fullscreen view makes sway
// `arrange_container(parent)`, so the fullscreen container reports its tiled
// slot until a workspace arrange (here `layout tabbed`, step 15) resets it.
#[test]
fn mapping_beside_fullscreen_reports_its_tile_slot_until_rearranged() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(fullscreen, Layout::SplitV);
    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    let slot = |t: &TilingTree<TestWindow>| {
        let IpcNode::Split { children, .. } = t.ipc_tree() else {
            panic!("IPC root must be a split");
        };
        let IpcNode::Split { children, .. } = &children[1] else {
            panic!("second child must be the split container");
        };
        let IpcNode::Leaf { rect, percent, .. } = &children[0] else {
            panic!("fullscreen view must be a leaf");
        };
        (rect.size.h, *percent)
    };
    assert_eq!(slot(&t), (360., Some(0.5)));
    t.set_layout(t.root, Layout::Tabbed);
    assert_eq!(slot(&t).0, 720.);
    t.check_invariants();
}

// random seed 50 step 15 (sway-1.12-random): a window moved to another
// workspace while fullscreen takes no share of the destination split, so the
// destination's existing view keeps its full width until fullscreen ends.
#[test]
fn fullscreen_arriving_in_a_tree_leaves_sibling_shares_alone() {
    let mut t = tree((1280., 720.), 0.);
    let existing = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let arriving = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    assert!(t.set_node_fullscreen(arriving, Some(FullscreenMode::Workspace)));
    t.mark_fullscreen_arrived();

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Leaf {
        id, percent, rect, ..
    } = &children[0]
    else {
        panic!("first child must be a leaf");
    };
    assert_eq!(*id, existing);
    assert_eq!(*percent, Some(1.));
    assert_eq!(rect.size.w, 1280.);

    assert!(t.set_node_fullscreen(arriving, None));
    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Leaf { percent, .. } = &children[0] else {
        panic!("first child must be a leaf");
    };
    assert_eq!(*percent, Some(0.5));
    t.check_invariants();
}

// random seed 273 step 16 (sway-1.12-random): a fullscreen view moved into a
// tabbed container leaves the container at its existing size.
#[test]
fn fullscreen_arriving_in_a_tab_keeps_the_tabbed_container_sized() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let tab = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(tab, Layout::Tabbed);
    let arriving = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    assert!(t.set_node_fullscreen(arriving, Some(FullscreenMode::Workspace)));
    t.mark_fullscreen_arrived();

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { percent, rect, .. } = &children[1] else {
        panic!("first child must be the tabbed container");
    };
    assert_eq!(*percent, Some(0.5));
    assert_eq!(rect.size.w, 640.);
    t.check_invariants();
}

// random seed 30 step 16 (sway-1.12-random): `move container to workspace`
// naming the current workspace still arranges the fullscreen container's
// parent split, so the fullscreen container reports its tiled slot.
#[test]
fn arranging_the_fullscreen_parent_reports_the_tile_slot() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(fullscreen, Layout::SplitV);
    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.activate_window(&2);
    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    t.arrange_fullscreen_parent();

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("second child must be the split container");
    };
    let IpcNode::Leaf { id, percent, .. } = &children[0] else {
        panic!("fullscreen view must be a leaf");
    };
    assert_eq!(*id, fullscreen);
    assert_eq!(*percent, Some(0.5));
    t.check_invariants();
}

/// Oracle: fullscreen_floating_stacked_group_keeps_strip_offset. A
/// fullscreen container that is not a view is arranged like any other
/// (`arrange_fullscreen`, sway/desktop/transaction.c:492-509), so its stacked
/// strip still reserves a titlebar row per child (`apply_stacked_layout`,
/// sway/tree/arrange.c:199-210). Random seed 314 step 17.
#[test]
fn fullscreen_stacked_container_keeps_its_strip() {
    let mut t = tree((1000., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(second, Layout::SplitH);
    let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Stacked);
    let nested = t.parent_of_window(&3).unwrap();
    assert_ne!(nested, t.root);
    let before = [first, second, third].map(|id| t.geometry(id).unwrap().loc.y);

    assert!(t.set_node_fullscreen(t.root, Some(FullscreenMode::Workspace)));

    let rows = t.titlebar_height * 2.;
    assert_eq!(before, [rows, rows, rows]);
    assert_eq!(
        [first, second, third].map(|id| t.geometry(id).unwrap().loc.y),
        before,
        "the strip stays under fullscreen"
    );
    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { rect, .. } = &children[1] else {
        panic!("second child must be the nested split");
    };
    assert_eq!(rect.loc.y, t.titlebar_height * 4.);
    t.check_invariants();
}

/// Oracle: fullscreen_tab_child_percent. GET_TREE percent is the child's
/// box over its parent's (sway/ipc-json.c:744-755), so a fullscreen child
/// of a half-width tabbed container reports 2, not its siblings' 1.
/// Random seed 60 step 18.
#[test]
fn fullscreen_tab_child_reports_its_area_over_the_tab_container() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let tabbed = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(tabbed, Layout::Tabbed);
    let fullscreen = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("second child must be the tabbed container");
    };
    let percents = children
        .iter()
        .map(|child| match child {
            IpcNode::Leaf { percent, .. } => *percent,
            IpcNode::Split { .. } => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(percents, [Some(1.), Some(2.)]);
}

// random-v3 seed 40208 step 4 (diff-fam-v3-resize-under-ws-fullscreen): a
// command resize of a top-level container ends in `arrange_workspace`
// (sway/commands/resize.c:166-170), which under workspace fullscreen arranges
// only the fullscreen container (sway/tree/arrange.c:310-316). The hidden
// sibling's fraction changes but its box, and so its percent, does not.
#[test]
fn resize_under_workspace_fullscreen_leaves_sibling_boxes_unarranged() {
    let mut t = tree((1280., 720.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    assert!(t.resize_node_edge_command(
        fullscreen,
        crate::utils::ResizeEdge::LEFT,
        SizeChange::AdjustFixed(20),
    ));

    let percent = |t: &TilingTree<TestWindow>| {
        let IpcNode::Split { children, .. } = t.ipc_tree() else {
            panic!("IPC root must be a split");
        };
        let IpcNode::Leaf { id, percent, .. } = &children[0] else {
            panic!("first child must be a leaf");
        };
        assert_eq!(*id, first);
        *percent
    };
    assert_eq!(percent(&t), Some(0.5));

    // The fraction did change. Sway snapped it against the fullscreen
    // child's output-sized box (sway/commands/resize.c:126-139), so the
    // fractions were 0.5 - 20/1280 and 1 + 20/1280, and unfullscreening
    // normalises them: round(1280 * 0.484375 / 1.5) = 413 px.
    assert!(t.set_node_fullscreen(fullscreen, None));
    assert_eq!(percent(&t), Some(413. / 1280.));
    t.check_invariants();
}

// Oracle: resize_under_workspace_fullscreen_in_wrapper. Resizing a child of a
// container arranges that container (sway/commands/resize.c:166-170), which
// lays the fullscreen child out in its tile slot.
#[test]
fn resize_inside_a_split_under_fullscreen_reports_the_tile_slot() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(fullscreen, Layout::SplitV);
    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.activate_window(&2);
    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));

    assert!(t.resize_node_edge_command(
        fullscreen,
        crate::utils::ResizeEdge::BOTTOM,
        SizeChange::AdjustFixed(20),
    ));

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("second child must be the split container");
    };
    let IpcNode::Leaf { id, percent, .. } = &children[0] else {
        panic!("fullscreen view must be a leaf");
    };
    assert_eq!(*id, fullscreen);
    // Sway snaps against the fullscreen child's 720 px output box and its
    // sibling's 360 px tiled box: fractions 1 + 20/720 and 0.5 - 20/720,
    // normalised over 1.5, give round(720 * 0.6852) = 493 px.
    assert_eq!(*percent, Some(493. / 720.));
    t.check_invariants();
}

// random-v3 seed 40344; oracle resize_beside_tile_slot_under_workspace_fullscreen.
// A view mapped into the fullscreen container's split arranges that split,
// so the fullscreen container's box is its tile slot. A resize beside it
// snaps against that slot, not the output box (sway/commands/resize.c:126-131).
#[test]
fn resize_beside_a_tile_slot_fullscreen_measures_the_slot() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(fullscreen, Layout::SplitH);
    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));
    let mapped = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    t.set_window_width(Some(&3), SizeChange::AdjustProportion(-5.));

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("second child must be the split container");
    };
    let percents = children
        .iter()
        .map(|child| match child {
            IpcNode::Leaf { id, percent, .. } => (*id, *percent),
            IpcNode::Split { .. } => panic!("children must be leaves"),
        })
        .collect::<Vec<_>>();
    // 5 ppt of 1280 is 64 px taken from 640: 576 and 704.
    assert_eq!(
        percents,
        [
            (fullscreen, Some(704. / 1280.)),
            (mapped, Some(576. / 1280.))
        ]
    );
    t.check_invariants();
}

// random-v3 seed 40344; oracle resize_top_level_restores_fullscreen_output_box.
// A resize of a top-level container arranges the workspace, which puts a
// fullscreen container reporting its tile slot back at the output box
// (sway/commands/resize.c:166-170, sway/tree/arrange.c:310-316).
#[test]
fn top_level_resize_restores_the_fullscreen_output_box() {
    let mut t = tree((1280., 720.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let fullscreen = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(fullscreen, Layout::SplitV);
    assert!(t.set_node_fullscreen(fullscreen, Some(FullscreenMode::Workspace)));
    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    t.set_window_width(Some(&3), SizeChange::AdjustProportion(-5.));

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("IPC root must be a split");
    };
    let IpcNode::Split { children, .. } = &children[1] else {
        panic!("second child must be the split container");
    };
    let IpcNode::Leaf { id, percent, .. } = &children[0] else {
        panic!("fullscreen view must be a leaf");
    };
    assert_eq!(*id, fullscreen);
    // The output box over the split's unarranged 640x720 box.
    assert_eq!(*percent, Some(2.));
    t.check_invariants();
}

/// Sway arranges and draws only the fullscreen container, so the strip that holds it is neither
/// drawn nor clickable. The entries stay, because GET_TREE reports their `deco_rect`.
#[test]
fn strips_outside_the_fullscreen_container_are_hidden_and_not_hit() {
    for layout in [Layout::Tabbed, Layout::Stacked] {
        let mut t = tree((1200., 800.), 0.);
        let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        t.set_layout(t.root, layout);
        t.set_focus(first);
        assert!(t.compute_geometry().titlebars[&second].visible);
        let deco_rect = ipc_deco_rect(&t, 2);

        assert!(t.set_node_fullscreen(first, Some(FullscreenMode::Workspace)));

        let geometry = t.compute_geometry();
        assert!(geometry.titlebars.values().all(|bar| !bar.visible));
        assert!(!geometry.uncovered_top_borders.contains_key(&first));
        assert_eq!(ipc_deco_rect(&t, 2), deco_rect);
        let strip = geometry.titlebars[&second].rect;
        let hit = t.window_under(strip.loc + strip.size.downscale(2.).to_point());
        assert!(
            !matches!(hit, Some((window, _)) if window.0.id == 2),
            "{layout:?}"
        );
    }
}

#[test]
fn a_fullscreen_tabbed_container_still_shows_its_own_strip() {
    let mut t = tree((1200., 800.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    let tabbed = t.wrap_node(second, Layout::Tabbed);
    let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert!(t.set_node_fullscreen(tabbed, Some(FullscreenMode::Workspace)));

    let geometry = t.compute_geometry();
    assert!(geometry.titlebars[&second].visible);
    assert!(geometry.titlebars[&third].visible);
}

/// Descendants of tabbed and stacked containers have no gaps (`apply_horiz_layout`,
/// sway/tree/arrange.c), and fullscreen does not change a container's ancestors.
#[test]
fn a_fullscreen_split_below_a_strip_has_no_inner_gap() {
    for (strip, nested, gap) in [
        (Some(Layout::Tabbed), false, 0.),
        (Some(Layout::Stacked), false, 0.),
        (Some(Layout::Tabbed), true, 0.),
        (None, false, 10.),
    ] {
        let mut t = tree((1200., 800.), 10.);
        t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        if let Some(strip) = strip {
            t.set_layout(t.root, strip);
        }
        let left = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        let split = t.wrap_node(left, Layout::SplitH);
        let right = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
        if nested {
            t.wrap_node(split, Layout::SplitV);
        }

        assert!(t.set_node_fullscreen(split, Some(FullscreenMode::Workspace)));

        let geometry = t.compute_geometry();
        let left = geometry.leaf_boxes[&left];
        let right = geometry.leaf_boxes[&right];
        assert_eq!(
            right.loc.x - (left.loc.x + left.size.w),
            gap,
            "{strip:?} nested={nested}"
        );
    }
}
