use super::*;

#[test]
fn directional_focus_follows_parent_axis_and_wraps() {
    for (layout, backward, forward) in [
        (Layout::SplitH, Direction::Left, Direction::Right),
        (Layout::Tabbed, Direction::Left, Direction::Right),
        (Layout::SplitV, Direction::Up, Direction::Down),
        (Layout::Stacked, Direction::Up, Direction::Down),
    ] {
        let mut t = tree((1200., 800.), 0.);
        let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        let middle = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        let last = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
        t.set_layout(t.root, layout);

        assert!(t.focus_direction(backward));
        assert_eq!(t.focus(), Some(middle));
        assert!(t.focus_direction(backward));
        assert_eq!(t.focus(), Some(first));
        assert!(t.focus_direction(backward));
        assert_eq!(t.focus(), Some(last));
        assert!(t.focus_direction(forward));
        assert_eq!(t.focus(), Some(first));
        t.check_invariants();
    }
}

#[test]
fn disabled_directional_focus_does_not_record_a_wrap_candidate() {
    let mut t = tree_with_options((1200., 800.), 0., |options| {
        options.layout.focus_wrapping = swayward_config::FocusWrapping::No;
    });
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_focus(first);

    assert!(!t.focus_left());
    assert_eq!(t.focus(), Some(first));
    t.check_invariants();
}

#[test]
fn directional_focus_defers_the_innermost_wrap_while_walking_ancestors() {
    let make_tree = |inner_first: bool| {
        let mut tree = tree((1200., 800.), 0.);
        let first = tree.add_tile(tile(1, tree.view_size()), InsertTarget::Focused);
        let focused = tree.add_tile(tile(2, tree.view_size()), InsertTarget::Focused);
        let outer = tree.add_tile(tile(3, tree.view_size()), InsertTarget::Focused);
        let inner = tree.alloc(Node {
            parent: Some(tree.root),
            value: TreeNode::Split {
                layout: Layout::SplitH,
                children: SplitChildren::from_shares([(first, 0.5), (focused, 0.5)]),
                meta: SplitMeta::default(),
            },
        });
        tree.nodes.get_mut(&first).unwrap().parent = Some(inner);
        tree.nodes.get_mut(&focused).unwrap().parent = Some(inner);
        tree.nodes.get_mut(&outer).unwrap().parent = Some(tree.root);
        tree.nodes.get_mut(&tree.root).unwrap().value = TreeNode::Split {
            layout: Layout::SplitH,
            children: SplitChildren::from_shares(
                (if inner_first {
                    [inner, outer]
                } else {
                    [outer, inner]
                })
                .map(|child| (child, 0.5)),
            ),
            meta: SplitMeta::default(),
        };
        tree.set_focus(focused);
        (tree, first, focused, outer)
    };

    let (mut sibling_tree, _, _, outer) = make_tree(true);
    assert!(sibling_tree.focus_right());
    assert_eq!(sibling_tree.focus(), Some(outer));
    sibling_tree.check_invariants();

    let (mut wrap_tree, inner_wrap, _, _) = make_tree(false);
    assert!(wrap_tree.focus_right());
    assert_eq!(wrap_tree.focus(), Some(inner_wrap));
    wrap_tree.check_invariants();
}

#[test]
fn directional_focus_escalates_to_an_ancestor_and_descends_by_focus_history() {
    let mut t = tree((1200., 800.), 0.);
    let left = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let top_right = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(top_right, Layout::SplitV);
    let bottom_right = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    assert!(t.focus_left());
    assert_eq!(t.focus(), Some(left));
    assert!(t.focus_right());
    assert_eq!(t.focus(), Some(bottom_right));
    t.set_focus(top_right);
    assert!(t.focus_down());
    assert_eq!(t.focus(), Some(bottom_right));
    t.check_invariants();
}

#[test]
fn parent_and_child_focus_walk_the_tree_and_layout_the_selected_parent() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(second, Layout::SplitV);
    let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    let nested = t.nodes[&third].parent.unwrap();

    assert!(t.focus_parent());
    assert_eq!(t.focus(), Some(nested));
    assert_eq!(t.active_window().map(|window| *window.id()), Some(3));
    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("root must be a split");
    };
    assert!(matches!(
        &children[1],
        IpcNode::Split {
            id,
            focused: true,
            children,
            ..
        } if *id == nested && children.iter().all(|child| matches!(child, IpcNode::Leaf { focused: false, .. }))
    ));
    // The selected parent is the workspace, so sway keeps the workspace layout
    // and wraps its children in a tabbed container (sway/commands/layout.c:178-183).
    t.set_focused_layout(Layout::Tabbed);
    let TreeNode::Split {
        layout: Layout::SplitH,
        children: root_children,
        ..
    } = &t.nodes[&t.root].value
    else {
        panic!("the workspace must keep its split layout");
    };
    let [wrapper] = root_children.as_slice() else {
        panic!("the workspace children must be wrapped");
    };
    let wrapper = *wrapper;
    assert!(matches!(
        &t.nodes[&wrapper].value,
        TreeNode::Split {
            layout: Layout::Tabbed,
            children,
            ..
        } if children.as_slice() == [first, nested]
    ));
    assert!(matches!(
        t.nodes[&nested].value,
        TreeNode::Split {
            layout: Layout::SplitV,
            ..
        }
    ));
    assert_eq!(t.focus(), Some(nested));
    assert!(t.focus_parent());
    assert_eq!(t.focus(), Some(wrapper));
    assert!(t.focus_parent());
    assert_eq!(t.focus(), Some(t.root));
    assert!(!t.focus_parent());
    assert!(t.focus_child());
    assert_eq!(t.focus(), Some(wrapper));
    assert!(t.focus_child());
    assert_eq!(t.focus(), Some(nested));
    assert!(t.focus_child());
    assert_eq!(t.focus(), Some(third));
    assert!(!t.focus_child());
    assert!(t.geometry(first).is_some());
    t.check_invariants();
}

#[test]
fn focus_next_sibling_stops_at_container_while_bare_next_descends() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(second, Layout::SplitV);
    let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    let nested = t.nodes[&third].parent.unwrap();

    t.set_focus(first);
    assert!(t.focus_next_prev_sibling(true, true));
    assert_eq!(t.focus(), Some(nested));

    t.set_focus(first);
    assert!(t.focus_right());
    assert_eq!(t.focus(), Some(third));
    t.check_invariants();
}

#[test]
fn split_parent_preserves_stacked_child_focus_axis() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_focused_layout(Layout::Stacked);

    assert!(t.focus_parent());
    t.split_focused(Layout::SplitH);
    assert!(t.focus_child());
    assert!(t.focus_down());
    assert_eq!(t.focus(), Some(first));
    assert!(t.focus_up());
    assert_eq!(t.focus(), Some(second));
    t.check_invariants();
}

#[test]
fn layout_toggle_with_a_workspace_parent_wraps_the_children() {
    // `layout toggle split` on a view under the workspace keeps the workspace
    // layout and wraps its children (sway/commands/layout.c:178-183).
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.toggle_focused_layout(&swayward_ipc::command::LayoutToggle::Split);
    let TreeNode::Split {
        layout: Layout::SplitH,
        children,
        ..
    } = &t.nodes[&t.root].value
    else {
        panic!("the workspace must keep its split layout");
    };
    let [wrapper] = children.as_slice() else {
        panic!("the workspace children must be wrapped");
    };
    assert!(matches!(
        &t.nodes[wrapper].value,
        TreeNode::Split {
            layout: Layout::SplitV,
            children,
            ..
        } if children.as_slice() == [first, second]
    ));
    assert_eq!(t.focus(), Some(second));
    t.check_invariants();
}

#[test]
fn layout_default_restores_the_same_previous_split_as_toggle() {
    for previous in [Layout::SplitH, Layout::SplitV] {
        let setup = || {
            let mut tree = tree((1200., 800.), 0.);
            tree.add_tile(tile(1, tree.view_size()), InsertTarget::Focused);
            tree.add_tile(tile(2, tree.view_size()), InsertTarget::Focused);
            tree.set_layout(tree.root, previous);
            tree.set_focused_layout(Layout::Tabbed);
            tree
        };
        let mut direct = setup();
        let mut toggle = setup();

        direct.restore_focused_split_layout();
        toggle.toggle_focused_layout_split();

        assert_eq!(
            direct.ipc_tree().nodes().len(),
            toggle.ipc_tree().nodes().len()
        );
        assert!(matches!(
            direct.nodes[&direct.root].value,
            TreeNode::Split { layout, .. } if layout == previous
        ));
        assert!(matches!(
            toggle.nodes[&toggle.root].value,
            TreeNode::Split { layout, .. } if layout == previous
        ));
        direct.check_invariants();
    }
}

#[test]
fn bare_layout_toggle_restores_the_previous_split() {
    let mut t = tree((1200., 800.), 0.);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::SplitV);
    t.set_focused_layout(Layout::Tabbed);

    t.toggle_focused_layout(&swayward_ipc::command::LayoutToggle::Default);

    assert!(matches!(
        t.nodes[&t.root].value,
        TreeNode::Split {
            layout: Layout::SplitV,
            ..
        }
    ));
    t.check_invariants();
}

/// The wrapper `layout tabbed` creates around the workspace children starts with no
/// `prev_split_layout` (`container_create`, sway/tree/container.c:112), so `layout toggle split`
/// falls back to the default orientation, not the workspace axis
/// (sway/commands/layout.c:29-45,176-183).
#[test]
fn layout_toggle_on_a_fresh_workspace_wrapper_uses_the_default_orientation() {
    for previous in [Layout::SplitH, Layout::SplitV] {
        let mut t = tree((1200., 800.), 0.);
        t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        t.set_layout(t.root, previous);
        t.set_focused_layout(Layout::Tabbed);

        t.toggle_focused_layout_split();

        let wrapper = t.nodes[&t.focus().unwrap()].parent.unwrap();
        assert!(matches!(
            t.nodes[&wrapper].value,
            TreeNode::Split {
                layout: Layout::SplitH,
                ..
            }
        ));
        t.check_invariants();
    }
}

#[test]
fn layout_toggle_targets_the_parent_and_flattens_one_singleton_ancestor() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    let focused = t.alloc(Node {
        parent: None,
        value: TreeNode::Split {
            layout: Layout::SplitV,
            children: SplitChildren::from_shares([(first, 0.5), (second, 0.5)]),
            meta: SplitMeta::default(),
        },
    });
    let parent = t.alloc(Node {
        parent: None,
        value: TreeNode::Split {
            layout: Layout::Stacked,
            children: SplitChildren::new([focused]),
            meta: SplitMeta::default(),
        },
    });
    let grandparent = t.alloc(Node {
        parent: Some(t.root),
        value: TreeNode::Split {
            layout: Layout::SplitV,
            children: SplitChildren::new([parent]),
            meta: SplitMeta::default(),
        },
    });
    t.nodes.get_mut(&first).unwrap().parent = Some(focused);
    t.nodes.get_mut(&second).unwrap().parent = Some(focused);
    t.nodes.get_mut(&focused).unwrap().parent = Some(parent);
    t.nodes.get_mut(&parent).unwrap().parent = Some(grandparent);
    t.nodes.get_mut(&t.root).unwrap().value = TreeNode::Split {
        layout: Layout::SplitV,
        children: SplitChildren::new([grandparent]),
        meta: SplitMeta::default(),
    };
    t.set_focus(focused);
    t.set_title_format(focused, "child format".into());
    t.pending_modes.insert(
        parent,
        PendingMode {
            fullscreen: Some(FullscreenMode::Workspace),
            maximized: false,
        },
    );

    let remapped = t.toggle_focused_layout_split();

    assert_eq!(remapped, vec![(parent, focused)]);
    assert_eq!(t.ipc_tree().nodes().len(), 5);
    assert!(!t.nodes.contains_key(&parent));
    assert!(t.nodes.contains_key(&focused));
    assert_eq!(t.nodes[&focused].parent, Some(grandparent));
    assert!(matches!(
        t.nodes[&grandparent].value,
        TreeNode::Split {
            layout: Layout::SplitH,
            ..
        }
    ));
    assert!(matches!(
        t.nodes[&focused].value,
        TreeNode::Split {
            layout: Layout::SplitV,
            ..
        }
    ));
    assert_eq!(t.fullscreen_mode(focused), Some(FullscreenMode::Workspace));
    assert_eq!(
        t.split_meta(focused).unwrap().title_format.as_deref(),
        Some("child format")
    );
}

#[test]
fn focus_child_uses_the_most_recent_descendant() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(second, Layout::SplitV);
    let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    let nested = t.nodes[&third].parent.unwrap();
    t.set_focus(second);

    assert!(t.focus_parent());
    assert_eq!(t.focus(), Some(nested));
    assert!(t.focus_child());
    assert_eq!(t.focus(), Some(second));
    assert!(t.geometry(first).is_some());
    t.check_invariants();
}

#[test]
fn collapse_squashes_redundant_perpendicular_singleton_pairs() {
    for (grandparent_layout, container_layout, child_layout, should_squash) in [
        (Layout::SplitH, Layout::SplitV, Layout::SplitH, true),
        (Layout::Tabbed, Layout::SplitV, Layout::SplitH, true),
        (Layout::SplitV, Layout::SplitH, Layout::SplitV, true),
        (Layout::Stacked, Layout::SplitH, Layout::SplitV, true),
        (Layout::SplitH, Layout::SplitH, Layout::SplitV, false),
        (Layout::SplitV, Layout::SplitV, Layout::SplitH, false),
        (Layout::SplitV, Layout::SplitH, Layout::SplitH, false),
    ] {
        let mut t = tree((1200., 800.), 0.);
        let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        let child = t.alloc(Node {
            parent: None,
            value: TreeNode::Split {
                layout: child_layout,
                children: SplitChildren::from_shares([(first, 0.5), (second, 0.5)]),
                meta: SplitMeta::default(),
            },
        });
        let container = t.alloc(Node {
            parent: Some(t.root),
            value: TreeNode::Split {
                layout: container_layout,
                children: SplitChildren::new([child]),
                meta: SplitMeta::default(),
            },
        });
        t.nodes.get_mut(&first).unwrap().parent = Some(child);
        t.nodes.get_mut(&second).unwrap().parent = Some(child);
        t.nodes.get_mut(&child).unwrap().parent = Some(container);
        t.nodes.get_mut(&t.root).unwrap().value = TreeNode::Split {
            layout: grandparent_layout,
            children: SplitChildren::new([container]),
            meta: SplitMeta::default(),
        };

        t.compact_tree();

        let expected_nodes = if should_squash { 3 } else { 5 };
        assert_eq!(
            t.ipc_tree().nodes().len(),
            expected_nodes,
            "grandparent={grandparent_layout:?}, container={container_layout:?}, child={child_layout:?}"
        );
    }
}

#[test]
fn opening_a_window_after_a_focused_split_adds_its_sibling() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(second, Layout::SplitV);
    let split = t.nodes[&second].parent.unwrap();
    t.set_focus(split);

    let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    let IpcNode::Split { children, .. } = t.ipc_tree() else {
        panic!("root must be a split");
    };
    assert!(matches!(
        &children[..],
        [
            IpcNode::Leaf { id: left, .. },
            IpcNode::Split {
                id,
                children: nested,
                ..
            },
            IpcNode::Leaf { id: right, .. },
        ] if *left == first && *id == split
            && matches!(&nested[..], [IpcNode::Leaf { id, .. }] if *id == second)
            && *right == third
    ));
    t.check_invariants();
}

#[test]
fn workspace_layout_wraps_each_inserted_window() {
    for (workspace_layout, expected) in [
        (swayward_config::WorkspaceLayout::Stacking, Layout::Stacked),
        (swayward_config::WorkspaceLayout::Tabbed, Layout::Tabbed),
    ] {
        let mut options = Options::default();
        options.layout.workspace_layout = workspace_layout;
        let mut tree = TilingTree::new(
            Size::from((1000., 1000.)),
            Rectangle::from_size(Size::from((1000., 1000.))),
            false,
            1.,
            Clock::with_time(Duration::ZERO),
            Rc::new(options),
        );

        tree.add_tile(tile(1, tree.view_size()), InsertTarget::Focused);
        tree.add_tile(tile(2, tree.view_size()), InsertTarget::Focused);

        let TreeNode::Split { children, .. } = &tree.nodes[&tree.root].value else {
            unreachable!()
        };
        assert_eq!(children.len(), 1);
        let TreeNode::Split {
            layout, children, ..
        } = &tree.nodes[&children[0]].value
        else {
            panic!("workspace layout must wrap the inserted leaf")
        };
        assert_eq!(*layout, expected);
        assert_eq!(children.len(), 2);
    }
}

#[test]
fn split_descendant_of_stacked_container_has_no_inner_gap() {
    let mut t = tree((500., 300.), 10.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    let split = t.alloc(Node {
        parent: Some(t.root),
        value: TreeNode::Split {
            layout: Layout::SplitH,
            children: SplitChildren::from_shares([(first, 0.5), (second, 0.5)]),
            meta: SplitMeta::default(),
        },
    });
    t.nodes.get_mut(&first).unwrap().parent = Some(split);
    t.nodes.get_mut(&second).unwrap().parent = Some(split);
    t.nodes.get_mut(&t.root).unwrap().value = TreeNode::Split {
        layout: Layout::Stacked,
        children: SplitChildren::new([split]),
        meta: SplitMeta::default(),
    };

    assert_eq!(t.geometry(first).unwrap().size.w, 250.);
    assert_eq!(t.geometry(second).unwrap().loc.x, 250.);
}

#[test]
fn deeply_nested_split_descendant_of_stacked_container_has_no_inner_gap() {
    let mut t = tree((500., 300.), 10.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    let split = t.alloc(Node {
        parent: None,
        value: TreeNode::Split {
            layout: Layout::SplitH,
            children: SplitChildren::from_shares([(first, 0.5), (second, 0.5)]),
            meta: SplitMeta::default(),
        },
    });
    let middle = t.alloc(Node {
        parent: Some(t.root),
        value: TreeNode::Split {
            layout: Layout::SplitV,
            children: SplitChildren::new([split]),
            meta: SplitMeta::default(),
        },
    });
    t.nodes.get_mut(&first).unwrap().parent = Some(split);
    t.nodes.get_mut(&second).unwrap().parent = Some(split);
    t.nodes.get_mut(&split).unwrap().parent = Some(middle);
    t.nodes.get_mut(&t.root).unwrap().value = TreeNode::Split {
        layout: Layout::Stacked,
        children: SplitChildren::new([middle]),
        meta: SplitMeta::default(),
    };

    assert_eq!(t.geometry(first).unwrap().size.w, 250.);
    assert_eq!(t.geometry(second).unwrap().loc.x, 250.);
}

#[test]
fn inner_gaps_shrink_and_floor_on_both_split_axes() {
    let mut horizontal = tree_with_options((205., 300.), 10., |options| {
        options.layout.default_orientation = swayward_config::DefaultOrientation::Horizontal;
    });
    let first = horizontal.add_tile(tile(1, horizontal.view_size()), InsertTarget::Focused);
    let second = horizontal.add_tile(tile(2, horizontal.view_size()), InsertTarget::Focused);
    let geometry = horizontal.compute_geometry();
    assert_eq!(geometry.ipc_nodes[&first].size.w, 100.);
    assert_eq!(geometry.ipc_nodes[&second].loc.x, 105.);

    let mut vertical = tree((500., 125.), 10.);
    let first = vertical.add_tile(tile(1, vertical.view_size()), InsertTarget::Focused);
    let second = vertical.add_tile(tile(2, vertical.view_size()), InsertTarget::Focused);
    vertical.nodes.get_mut(&vertical.root).unwrap().value = TreeNode::Split {
        layout: Layout::SplitV,
        children: SplitChildren::from_shares([(first, 0.5), (second, 0.5)]),
        meta: SplitMeta::default(),
    };
    let geometry = vertical.compute_geometry();
    assert_eq!(geometry.ipc_nodes[&first].size.h, 60.);
    assert_eq!(geometry.ipc_nodes[&second].loc.y, 65.);
}

#[test]
fn opening_a_window_preserves_intentional_nested_splits() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_focus(first);
    t.split(first, Layout::SplitV);
    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.set_focus(first);
    t.split(first, Layout::SplitH);
    t.add_tile(tile(4, t.view_size()), InsertTarget::Focused);

    assert_eq!(t.ipc_tree().nodes().len(), 7);
}

#[test]
fn focus_top_skips_hidden_tabs() {
    // Every tab shares the shown tab's box, so a geometric pick that includes the hidden tabs
    // lands on one chosen by HashMap order. Build several trees (each with its own hash seed).
    for _ in 0..32 {
        let mut t = tree((1200., 800.), 0.);
        let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        t.split(first, Layout::Tabbed);
        t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
        t.set_focus(third);

        t.focus_top();
        assert_eq!(t.focus, Some(third));
        t.focus_bottom();
        assert_eq!(t.focus, Some(third));
    }
}

// random-v3 seeds 40347 and 40379 (family diff-fam-v3-layout-misc): with the
// workspace itself focused there is no container, so `layout` sets the
// workspace layout directly even when it is tabbed or stacked
// (sway/commands/layout.c:184-188); only a focused container wraps the
// workspace children (sway/commands/layout.c:178-183).
#[test]
fn layout_on_a_focused_stacked_workspace_sets_its_layout() {
    let mut t = tree((1200., 800.), 0.);
    let only = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    assert!(t.focus_parent());
    assert_eq!(t.focus(), Some(t.root));
    t.set_focused_layout(Layout::Stacked);
    t.set_focused_layout(Layout::SplitH);
    assert!(matches!(
        &t.nodes[&t.root].value,
        TreeNode::Split {
            layout: Layout::SplitH,
            children,
            ..
        } if children.as_slice() == [only]
    ));
    t.check_invariants();
}

// random-v3 seeds 40321 and 40063 (family diff-fam-v3-layout-misc): i3 does not
// split a singleton under an H/V parent, for a container as for a view; sway
// sets the parent's layout instead (`container_split`,
// sway/tree/container.c:1510-1529).
#[test]
fn splitting_a_lone_container_under_a_split_sets_the_parent_layout() {
    let mut t = tree((1200., 800.), 0.);
    let _first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split_focused(Layout::SplitV);
    assert!(t.focus_parent());
    // `split v` on the V[second] container, which has a sibling, wraps it.
    t.split_focused(Layout::SplitV);
    let inner = t.nodes[&second].parent.unwrap();
    let outer = t.nodes[&inner].parent.unwrap();
    assert_eq!(t.focus(), Some(inner));
    // `split toggle` on the lone inner container under a V parent splits H,
    // which changes the outer container's layout instead of wrapping again.
    t.toggle_focused_split();
    assert_eq!(t.nodes[&second].parent, Some(inner));
    assert_eq!(t.nodes[&inner].parent, Some(outer));
    assert_eq!(t.split_layout(outer), Some(Layout::SplitH));
    assert_eq!(t.split_layout(inner), Some(Layout::SplitV));
    assert_eq!(t.focus(), Some(inner));
    t.check_invariants();
}

/// `ipc_nodes` and `ipc_root_is_leaf` read what `ipc_tree` serializes, for a
/// nested workspace tree and for floating groups with a resident root.
#[test]
fn ipc_nodes_mirror_the_serialized_tree() {
    fn assert_mirrors(t: &TilingTree<TestWindow>) {
        let tree = t.ipc_tree();
        let expected: Vec<_> = tree
            .nodes()
            .into_iter()
            .map(|(node, kind)| (node, kind, tree.window_for_node(node).cloned()))
            .collect();
        let actual: Vec<_> = t
            .ipc_nodes()
            .into_iter()
            .map(|(node, window)| {
                let kind = if window.is_some() {
                    IpcNodeKind::Leaf
                } else {
                    IpcNodeKind::Split
                };
                (node, kind, window.cloned())
            })
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(t.ipc_root_is_leaf(), matches!(tree, IpcNode::Leaf { .. }));
    }

    let mut t = tree((1200., 800.), 0.);
    assert_mirrors(&t);
    t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split_focused(Layout::SplitV);
    t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.split_focused(Layout::Tabbed);
    t.add_tile(tile(4, t.view_size()), InsertTarget::Focused);
    t.add_tile(tile(5, t.view_size()), InsertTarget::Focused);
    assert_mirrors(&t);

    let workspace = tree((1200., 800.), 0.);
    let (mut group, _) = TilingTree::from_floating_tile(
        workspace.view_size(),
        Rectangle::new((100., 100.).into(), (600., 400.).into()),
        1.,
        workspace.clock().clone(),
        workspace.options.clone(),
        Box::new(tile(6, workspace.view_size())),
        Layout::SplitH,
    );
    assert_mirrors(&group);
    group.add_tile(tile(7, workspace.view_size()), InsertTarget::Focused);
    group.split_focused(Layout::SplitV);
    group.add_tile(tile(8, workspace.view_size()), InsertTarget::Focused);
    assert_mirrors(&group);
}

/// `[a, nested [b, c]]` under the workspace, focus history cleared.
fn tree_with_nested_sibling() -> (TilingTree<TestWindow>, [NodeId; 4]) {
    let mut t = tree((1200., 800.), 0.);
    let a = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let b = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(b, Layout::SplitV);
    let c = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    let nested = t.nodes[&c].parent.unwrap();
    assert_eq!(t.nodes[&nested].parent, Some(t.root));
    assert_eq!(t.nodes[&b].parent, Some(nested));
    t.focus_history.clear();
    (t, [a, nested, b, c])
}

#[test]
fn focused_child_in_takes_the_newest_direct_child() {
    let mut t = tree((1200., 800.), 0.);
    let ids: Vec<_> = (1..=4)
        .map(|id| t.add_tile(tile(id, t.view_size()), InsertTarget::Focused))
        .collect();
    t.set_focus(ids[1]);

    assert!(t.focus_parent());
    assert_eq!(t.focus(), Some(t.root));
    assert_eq!(t.focus_history.first(), Some(&t.root));
    assert_eq!(t.focused_child_in(t.root), Some(ids[1]));
    check_focused_child_parity(&t);
    assert!(t.focus_child());
    assert_eq!(t.focus(), Some(ids[1]));
    check_focused_child_parity(&t);
    t.check_invariants();
}

#[test]
fn focused_child_in_ranks_a_split_by_its_own_entry_before_its_descendants() {
    // A directional move raises nothing, so `c` can be newer than `nested`'s own entry.
    let (mut t, [a, nested, b, c]) = tree_with_nested_sibling();
    t.focus_history = vec![c, a, nested, b];
    assert_eq!(t.focused_child_in(t.root), Some(a));
    check_focused_child_parity(&t);

    // Without its own entry, `nested` ranks by its newest descendant.
    t.focus_history = vec![c, a, b];
    assert_eq!(t.focused_child_in(t.root), Some(nested));
    check_focused_child_parity(&t);

    // The workspace's own entry at the head does not count for its children.
    t.focus_history = vec![t.root, nested, c, a];
    assert_eq!(t.focused_child_in(t.root), Some(nested));
    assert_eq!(t.focused_child_in(nested), Some(c));
    check_focused_child_parity(&t);
}

#[test]
fn focused_child_in_skips_stale_wrappers() {
    let (mut t, [a, nested, b, c]) = tree_with_nested_sibling();

    // A stale direct child's own entry does not count.
    t.ipc_stale_nodes.insert(nested);
    t.focus_history = vec![nested, a, b];
    assert_eq!(t.focused_child_in(t.root), Some(a));
    check_focused_child_parity(&t);

    // Nor do its descendants' entries.
    t.focus_history = vec![c, a];
    assert_eq!(t.focused_child_in(t.root), Some(a));
    check_focused_child_parity(&t);

    // With nothing counted, tree order decides.
    t.focus_history = vec![c, b];
    assert_eq!(t.focused_child_in(t.root), Some(a));
    assert_eq!(t.focused_child_in(nested), Some(c));
    check_focused_child_parity(&t);
}

#[test]
fn children_in_focus_order_matches_naive_ranking_on_random_trees() {
    fn naive(t: &TilingTree<TestWindow>, children: &[NodeId], skip_stale: bool) -> Vec<NodeId> {
        let rank = |child| {
            if skip_stale && t.ipc_stale_nodes.contains(&child) {
                return usize::MAX;
            }
            let mut entries = t
                .focus_history
                .iter()
                .copied()
                .filter(|entry| !skip_stale || !t.ipc_stale_nodes.contains(entry));
            entries
                .clone()
                .position(|entry| entry == child)
                .or_else(|| entries.position(|entry| t.contains_node(child, entry)))
                .unwrap_or(usize::MAX)
        };
        let mut ranked = children.to_vec();
        ranked.sort_by_cached_key(|&child| rank(child));
        ranked
    }

    let layouts = [
        Layout::SplitH,
        Layout::SplitV,
        Layout::Tabbed,
        Layout::Stacked,
    ];
    for seed in 0..96 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let mut t = tree((1200., 800.), 0.);
        let mut siblings = Vec::new();
        // Transfers restore only the views' history. Make both narrow and wide
        // sibling lists, then move one subtree beneath another.
        for i in 0..rng.usize(4..=24) {
            let mut source = tree((1200., 800.), 0.);
            source.add_tile(tile(i * 2 + 1, source.view_size()), InsertTarget::Focused);
            source.add_tile(tile(i * 2 + 2, source.view_size()), InsertTarget::Focused);
            source.set_layout(source.root, layouts[rng.usize(..layouts.len())]);
            let (subtree, _) = source.detach_subtree(source.root).unwrap();
            siblings.push(t.attach_subtree_at_workspace_end(subtree).0);
        }
        rng.shuffle(&mut siblings);
        let (moved, destination) = (siblings[0], siblings[1]);
        assert!(t.move_subtree_to_node(moved, destination));
        assert_eq!(t.parent_of_node(moved), Some(destination));
        t.check_invariants();

        let nodes: Vec<_> = t.iter_depth_first().map(|(id, _)| id).collect();
        t.focus_history.clear();
        t.ipc_stale_nodes.clear();
        for &id in &nodes {
            if rng.u8(0..4) == 0 {
                t.ipc_stale_nodes.insert(id);
            }
            if rng.bool() {
                t.focus_history.push(id);
                if rng.bool() {
                    t.focus_history.push(id);
                }
            }
        }
        // A dead history entry cannot rank any child.
        t.focus_history.push(NodeId(u64::MAX));
        rng.shuffle(&mut t.focus_history);

        for parent in nodes {
            let Some(children) = t.split_children(parent) else {
                continue;
            };
            for skip_stale in [false, true] {
                assert_eq!(
                    t.children_in_focus_order(children, |entry| {
                        skip_stale && t.ipc_stale_nodes.contains(&entry)
                    }),
                    naive(&t, children, skip_stale),
                    "seed {seed}, parent {parent:?}, skip_stale {skip_stale}",
                );
            }
        }
    }
}

#[test]
fn focused_child_in_matches_the_full_ranking_on_random_trees() {
    let layouts = [
        Layout::SplitH,
        Layout::SplitV,
        Layout::Tabbed,
        Layout::Stacked,
    ];
    for seed in 0..300 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let mut t = tree((1200., 800.), 0.);
        for id in 0..rng.usize(2..24) {
            t.add_tile(tile(id + 1, t.view_size()), InsertTarget::Focused);
            let leaves: Vec<_> = t.windows().map(|(id, _)| id).collect();
            match rng.u8(0..6) {
                0 => t.split(leaves[rng.usize(..leaves.len())], layouts[rng.usize(..4)]),
                1 => t.set_focus(leaves[rng.usize(..leaves.len())]),
                2 => {
                    t.focus_parent();
                }
                3 => {
                    t.focus_child();
                }
                _ => {}
            }
            check_focused_child_parity(&t);
        }
        let mut nodes: Vec<_> = t.nodes.keys().copied().collect();
        nodes.sort_unstable();
        for _ in 0..20 {
            match rng.u8(0..4) {
                0 => rng.shuffle(&mut t.focus_history),
                1 => {
                    let split = nodes[rng.usize(..nodes.len())];
                    if t.is_split(split) {
                        t.focus_history.retain(|entry| *entry != split);
                        t.focus_history.insert(0, split);
                    }
                }
                2 => {
                    let split = nodes[rng.usize(..nodes.len())];
                    if t.is_split(split) && !t.ipc_stale_nodes.remove(&split) {
                        t.ipc_stale_nodes.insert(split);
                    }
                }
                _ => {
                    let entry = nodes[rng.usize(..nodes.len())];
                    t.focus_history.retain(|candidate| *candidate != entry);
                }
            }
            check_focused_child_parity(&t);
        }
    }
}
