use smithay::backend::renderer::Color32F;
use swayward_config::{FloatOrInt, Struts};

use super::*;

/// A corner radius with four distinct corners, so a test can tell which corner went where.
const TEST_RADIUS: swayward_config::CornerRadius = swayward_config::CornerRadius {
    top_left: 11.,
    top_right: 12.,
    bottom_right: 13.,
    bottom_left: 14.,
};

#[test]
fn shipped_config_uses_only_sway_titlebars_for_tabs() {
    let config = swayward_config::Config::load_default();
    assert!(config.layout.tab_indicator.off);

    // The shipped titlebar ring is the top edge of the window outline, so it
    // matches the border below it: same width, and per focus state the same
    // colour. The remaining titlebar colors are an explicit part of the
    // shipped theme and need not match sway's compiled defaults.
    let shipped = &config.layout.titlebar;
    let border = &config.layout.border;
    assert_eq!(f64::from(shipped.border_thickness), border.width);
    use swayward_ipc::command::ClientColorClass;
    assert_eq!(
        shipped.colors(ClientColorClass::Focused).border_color,
        border.active_color
    );
    for inactive in [
        ClientColorClass::FocusedInactive,
        ClientColorClass::Unfocused,
        ClientColorClass::FocusedTabTitle,
    ] {
        assert_eq!(shipped.colors(inactive).border_color, border.inactive_color);
    }
    assert_eq!(
        shipped.colors(ClientColorClass::Urgent).border_color,
        border.urgent_color
    );
    let mut t = tree_with_options((1000., 800.), 0., |options| {
        options.layout = config.layout.clone();
    });
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    t.split(first, Layout::Tabbed);
    t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_eq!(t.compute_geometry().titlebars.len(), 2);
    assert!(t.tab_indicators.values().all(TabIndicator::is_empty));

    // The height is measured text plus padding, and `titlebar::height` asks
    // pango to lay out real glyphs, so the text part depends on which fonts are
    // installed: this machine measures 14px for "Mg" at monospace 10 and the CI
    // runner measures 13. Assert the relation the shipped config is responsible
    // for -- that it contributes exactly `vertical_padding` twice -- rather than
    // a constant that pins someone else's font stack.
    let padding = config.layout.titlebar.vertical_padding;
    let measured = titlebar::height(1., &config.layout.titlebar) - padding * 2.;
    assert_eq!(padding, 8.);
    assert!(
        (13. ..=15.).contains(&measured),
        "measured text height {measured} is outside the plausible range for \
         monospace 10; the shipped titlebar config or the font lookup changed"
    );
}

#[test]
fn border_toggle_enters_csd_when_xdg_decoration_is_present() {
    let window = TestWindow::new(1);
    window.0.has_xdg_decoration.set(true);
    let mut tile = tile_from(window.clone(), Size::from((100., 200.)));

    tile.set_sway_border(BorderStyle::None, None, true).unwrap();
    tile.set_sway_border(BorderStyle::Toggle, None, true)
        .unwrap();
    tile.set_sway_border(BorderStyle::Toggle, None, true)
        .unwrap();
    tile.set_sway_border(BorderStyle::Toggle, None, true)
        .unwrap();

    // The toggles keep the tile's default thickness (sway/commands/border.c:90-92).
    let default_width = tile.sway_border_thickness().1;
    assert_eq!(tile.sway_border(), (BorderStyle::Csd, default_width));
    assert_eq!(window.0.server_side_decoration_requested.get(), Some(false));
    assert!(!tile.has_sway_titlebar());
    assert_eq!(tile.effective_border_width(), None);

    tile.set_sway_border(BorderStyle::Toggle, None, true)
        .unwrap();
    assert_eq!(tile.sway_border(), (BorderStyle::None, 0));
    assert_eq!(window.0.server_side_decoration_requested.get(), Some(true));
}

#[test]
fn titlebar_padding_changes_derived_height() {
    let mut config = swayward_config::Titlebar::default();
    let default_height = titlebar::height(1., &config);
    config.vertical_padding += 3.;
    assert_eq!(titlebar::height(1., &config), default_height + 6.);
}

#[test]
fn titlebar_state_distinguishes_sway_color_classes() {
    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let second = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_focus(first);
    t.split(first, Layout::SplitV);
    let third = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Tabbed);

    assert_eq!(
        t.titlebar_state(third, true),
        titlebar::TitlebarState::Focused
    );
    assert_eq!(
        t.titlebar_state(third, false),
        titlebar::TitlebarState::FocusedInactive
    );
    let container = t.parent_of_node(first).unwrap();
    assert_eq!(
        t.titlebar_state(container, true),
        titlebar::TitlebarState::FocusedTabTitle
    );
    assert_eq!(
        t.titlebar_state(second, true),
        titlebar::TitlebarState::Unfocused
    );
}

#[test]
fn nested_container_titlebars_show_the_tree_and_update_after_close() {
    for parent_layout in [Layout::Tabbed, Layout::Stacked] {
        let mut t = tree((1200., 800.), 0.);
        let plain = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        let outer_first = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        t.set_layout(t.root, parent_layout);
        t.split(outer_first, Layout::SplitV);
        let inner_first = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
        t.split(inner_first, Layout::SplitH);
        let inner_second = t.add_tile(tile(4, t.view_size()), InsertTarget::Focused);
        let inner = t.nodes[&inner_first].parent.unwrap();
        t.set_layout(inner, Layout::Tabbed);

        let geometry = t.compute_geometry();
        assert_eq!(geometry.titlebars[&plain].title, "window 1");
        let outer = t.nodes[&outer_first].parent.unwrap();
        assert_eq!(
            geometry.titlebars[&outer].title,
            "V[window 2 T[window 3 window 4]]"
        );

        t.remove_tile_node(inner_second);
        assert_eq!(
            t.compute_geometry().titlebars[&outer].title,
            "V[window 2 T[window 3]]"
        );
    }
}

#[test]
fn hidden_titlebars_stay_empty_without_changing_visible_labels() {
    let mut t = tree((1200., 800.), 0.);
    let plain = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let first = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Tabbed);
    let outer = t.wrap_node(first, Layout::Tabbed);
    t.set_focus(first);
    let sibling = t.add_tile(tile(4, t.view_size()), InsertTarget::Focused);
    let inner = t.wrap_node(first, Layout::SplitV);
    t.set_focus(first);
    let second = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);

    for formatted in [false, true] {
        let (outer_title, inner_title) = if formatted {
            assert!(t.set_title_format(outer, "outer %title".into()));
            assert!(t.set_title_format(inner, "inner <%title>".into()));
            (
                "outer T[inner <V[window 2 window 3]> window 4]",
                "inner <V[window 2 window 3]>",
            )
        } else {
            ("T[V[window 2 window 3] window 4]", "V[window 2 window 3]")
        };
        for focus in [plain, second] {
            t.set_focus(focus);
            let geometry = t.compute_geometry();
            let show_inner = focus == second;
            for (id, visible, title, target) in [
                (plain, true, "window 1", 1),
                (outer, true, outer_title, 2),
                (inner, show_inner, inner_title, 2),
                (sibling, show_inner, "window 4", 4),
                (first, show_inner, "window 2", 2),
                (second, show_inner, "window 3", 3),
            ] {
                let bar = &geometry.titlebars[&id];
                assert_eq!(bar.visible, visible, "{id:?}, focus {focus:?}");
                assert_eq!(bar.title, if visible { title } else { "" }, "{id:?}");
                assert_eq!(bar.target, target, "{id:?}");
            }
        }
    }
}

#[test]
fn split_children_below_a_parent_strip_draw_their_own_titlebars() {
    for parent_layout in [Layout::Tabbed, Layout::Stacked] {
        let mut t = tree((1200., 800.), 0.);
        let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        t.set_layout(t.root, parent_layout);
        t.split(first, Layout::SplitH);
        t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);

        let geometry = t.compute_geometry();
        let titles = geometry
            .titlebars
            .values()
            .map(|titlebar| titlebar.title.as_str())
            .collect::<HashSet<_>>();
        assert_eq!(
            titles,
            HashSet::from(["H[window 1 window 2]", "window 1", "window 2"])
        );
    }
}

#[test]
fn tabbed_border_covers_only_the_top_edge_uncovered_by_its_own_titlebar() {
    let assert_spans = |t: &TilingTree<TestWindow>, id, expected: &[(f64, f64)]| {
        let geometry = t.compute_geometry();
        let parts = geometry
            .uncovered_top_borders
            .get(&id)
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let spans = parts
            .iter()
            .map(|rect| (rect.loc.x, rect.size.w))
            .collect::<Vec<_>>();
        assert_eq!(spans, expected);
        if let Some(titlebar) = geometry.titlebars.get(&id) {
            for rect in parts {
                assert_eq!(rect.size.h, 4.);
                assert_eq!(
                    rect.loc.y + rect.size.h,
                    titlebar.rect.loc.y + titlebar.rect.size.h
                );
            }
        }
    };

    let mut t = tree((1200., 800.), 0.);
    let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let middle = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    let last = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Tabbed);

    t.set_focus(first);
    assert_spans(&t, first, &[(400., 800.)]);
    t.set_focus(middle);
    assert_spans(&t, middle, &[(0., 400.), (800., 400.)]);
    t.set_focus(last);
    assert_spans(&t, last, &[(0., 800.)]);

    t.set_layout(t.root, Layout::Stacked);
    assert_spans(&t, last, &[]);

    let mut nested = tree((1200., 800.), 0.);
    let left = nested.add_tile(tile(1, nested.view_size()), InsertTarget::Focused);
    nested.set_layout(nested.root, Layout::Tabbed);
    nested.split(left, Layout::SplitH);
    let right = nested.add_tile(tile(2, nested.view_size()), InsertTarget::Focused);
    nested.add_tile_to_existing_parent(tile(3, nested.view_size()), nested.root, false);
    nested.set_focus(left);
    assert_spans(&nested, left, &[]);
    assert_spans(&nested, right, &[]);
}

#[test]
fn uncovered_top_border_setting_does_not_change_geometry() {
    let geometry = |enabled| {
        let mut t = tree_with_options((1200., 800.), 0., |options| {
            options.layout.draw_uncovered_top_border = enabled;
        });
        let first = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
        t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
        t.set_layout(t.root, Layout::Tabbed);
        t.set_focus(first);
        t.compute_geometry()
    };
    let enabled = geometry(true);
    let disabled = geometry(false);

    assert!(!enabled.uncovered_top_borders.is_empty());
    assert!(disabled.uncovered_top_borders.is_empty());
    let values = |map: HashMap<NodeId, Rectangle<f64, Logical>>| {
        let mut values = map.into_values().collect::<Vec<_>>();
        values.sort_by_key(|rect| (rect.loc.x as i64, rect.loc.y as i64));
        values
    };
    assert_eq!(values(enabled.leaf_boxes), values(disabled.leaf_boxes));
    assert_eq!(
        values(enabled.leaf_contents),
        values(disabled.leaf_contents)
    );
    assert_eq!(
        values(enabled.leaf_ipc_rects),
        values(disabled.leaf_ipc_rects)
    );
    assert_eq!(values(enabled.ipc_nodes), values(disabled.ipc_nodes));
}

#[test]
fn normal_titlebar_keeps_the_decorated_box_radius() {
    let configured = TEST_RADIUS;
    let mut t = tree((1200., 800.), 0.);
    let window = TestWindow::with_rules(
        1,
        ResolvedWindowRules {
            geometry_corner_radius: Some(configured),
            clip_to_geometry: Some(true),
            ..Default::default()
        },
    );
    let id = t.add_tile(
        Tile::new(
            window,
            t.view_size(),
            1.,
            t.clock().clone(),
            Rc::new(Options::default()),
        ),
        InsertTarget::Focused,
    );

    let geometry = t.compute_geometry();
    assert!(geometry.titlebars.contains_key(&id));
    assert!(geometry.titlebar_attached.contains(&id));
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_eq!(
        t.tile(id).unwrap().geometry_corner_radius(),
        swayward_config::CornerRadius {
            top_left: 0.,
            top_right: 0.,
            ..configured
        }
    );
    assert_eq!(
        t.tile(id).unwrap().window().geometry_corner_radius(),
        configured
    );
}

#[test]
fn border_owns_the_decorated_box_radius() {
    let configured = TEST_RADIUS;
    let mut t = tree((1200., 800.), 0.);
    let window = TestWindow::with_rules(
        1,
        ResolvedWindowRules {
            geometry_corner_radius: Some(configured),
            clip_to_geometry: Some(true),
            ..Default::default()
        },
    );
    let id = t.add_tile(
        Tile::new(
            window,
            t.view_size(),
            1.,
            t.clock().clone(),
            Rc::new(Options::default()),
        ),
        InsertTarget::Focused,
    );

    t.update_render_elements(true, crate::layout::RenderLayer::Normal);

    let tile = t.tile(id).unwrap();
    let border_radius = tile.decoration_corner_radii().0.unwrap();
    assert_eq!(
        border_radius,
        swayward_config::CornerRadius {
            top_left: 0.,
            top_right: 0.,
            ..configured
        }
    );
}

#[test]
fn decorations_use_the_tile_resolved_radius() {
    let configured = TEST_RADIUS;
    let make_tile = |t: &TilingTree<TestWindow>, id, radius, style| {
        let window = TestWindow::with_rules(
            id,
            ResolvedWindowRules {
                geometry_corner_radius: Some(radius),
                clip_to_geometry: Some(true),
                ..Default::default()
            },
        );
        if style == BorderStyle::Csd {
            window.0.has_xdg_decoration.set(true);
        }
        let mut tile = Tile::new(
            window,
            t.view_size(),
            1.,
            t.clock().clone(),
            Rc::new(Options::default()),
        );
        tile.set_sway_border(style, None, style == BorderStyle::Csd)
            .unwrap();
        tile
    };
    let assert_radii = |t: &TilingTree<TestWindow>, id| {
        let tile = t.tile(id).unwrap();
        let resolved = tile.geometry_corner_radius();
        let (border, shadow) = tile.decoration_corner_radii();
        let expected_border = tile.effective_border_width().map(|_| resolved);
        assert_eq!(border, expected_border);
        assert_eq!(shadow, expected_border.unwrap_or(resolved));
    };

    // A normal border supplies its own titlebar.
    let mut t = tree((1200., 800.), 0.);
    let id = t.add_tile(
        make_tile(&t, 1, configured, BorderStyle::Normal),
        InsertTarget::Focused,
    );
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_radii(&t, id);

    // A parent tab strip supplies the titlebar for titleless border styles.
    for layout in [Layout::Tabbed, Layout::Stacked] {
        for style in [BorderStyle::Pixel, BorderStyle::None, BorderStyle::Csd] {
            let mut t = tree((1200., 800.), 0.);
            let id = t.add_tile(make_tile(&t, 1, configured, style), InsertTarget::Focused);
            t.set_layout(t.root, layout);
            t.update_render_elements(true, crate::layout::RenderLayer::Normal);
            assert_radii(&t, id);
        }
    }

    // Nested tab strips use the same outer radius as workspace-level tabs.
    let mut t = tree((1200., 800.), 0.);
    let id = t.add_tile(
        make_tile(&t, 1, configured, BorderStyle::Pixel),
        InsertTarget::Focused,
    );
    t.split(id, Layout::SplitH);
    t.add_tile(
        make_tile(&t, 2, configured, BorderStyle::Pixel),
        InsertTarget::Focused,
    );
    let parent = t.nodes[&id].parent.unwrap();
    t.set_layout(parent, Layout::Tabbed);
    t.set_focus(id);
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_radii(&t, id);

    // Expanding a square radius must not create rounded decorations.
    let mut t = tree((1200., 800.), 0.);
    let id = t.add_tile(
        make_tile(&t, 1, 0f32.into(), BorderStyle::Normal),
        InsertTarget::Focused,
    );
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_radii(&t, id);
}

#[test]
fn titleless_borders_keep_the_window_top_corners() {
    let configured = TEST_RADIUS;
    for style in [BorderStyle::Pixel, BorderStyle::None] {
        let mut t = tree((1200., 800.), 0.);
        let window = TestWindow::with_rules(
            1,
            ResolvedWindowRules {
                geometry_corner_radius: Some(configured),
                clip_to_geometry: Some(true),
                ..Default::default()
            },
        );
        let mut tile = Tile::new(
            window,
            t.view_size(),
            1.,
            t.clock().clone(),
            Rc::new(Options::default()),
        );
        tile.set_sway_border(style, None, false).unwrap();
        let id = t.add_tile(tile, InsertTarget::Focused);

        let geometry = t.compute_geometry();
        assert!(!geometry.titlebars.contains_key(&id), "{style:?}");
        assert!(!geometry.titlebar_attached.contains(&id), "{style:?}");
        t.update_render_elements(true, crate::layout::RenderLayer::Normal);
        assert_eq!(
            t.tile(id).unwrap().geometry_corner_radius(),
            configured,
            "{style:?}"
        );
    }

    let mut t = tree((1200., 800.), 0.);
    let window = TestWindow::with_rules(
        1,
        ResolvedWindowRules {
            geometry_corner_radius: Some(configured),
            clip_to_geometry: Some(true),
            ..Default::default()
        },
    );
    window.0.has_xdg_decoration.set(true);
    let mut tile = Tile::new(
        window,
        t.view_size(),
        1.,
        t.clock().clone(),
        Rc::new(Options::default()),
    );
    tile.set_sway_border(BorderStyle::Pixel, None, true)
        .unwrap();
    tile.set_sway_border(BorderStyle::Csd, None, true).unwrap();
    let id = t.add_tile(tile, InsertTarget::Focused);

    // A floating CSD view stores `csd`; tiling it restores the saved border
    // (container_set_floating, sway/tree/container.c:995-1003), here a
    // titleless pixel border.
    assert_eq!(t.tile(id).unwrap().sway_border().0, BorderStyle::Pixel);
    let geometry = t.compute_geometry();
    assert!(!geometry.titlebars.contains_key(&id));
    assert!(!geometry.titlebar_attached.contains(&id));
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_eq!(t.tile(id).unwrap().geometry_corner_radius(), configured);
}

#[test]
fn tab_strips_leave_only_the_box_bottom_corners_on_the_child_border() {
    let configured = TEST_RADIUS;
    for layout in [Layout::Tabbed, Layout::Stacked] {
        let mut t = tree((1200., 800.), 0.);
        let window = TestWindow::with_rules(
            1,
            ResolvedWindowRules {
                geometry_corner_radius: Some(configured),
                clip_to_geometry: Some(true),
                ..Default::default()
            },
        );
        let id = t.add_tile(
            Tile::new(
                window,
                t.view_size(),
                1.,
                t.clock().clone(),
                Rc::new(Options::default()),
            ),
            InsertTarget::Focused,
        );
        t.set_layout(t.root, layout);
        t.update_render_elements(true, crate::layout::RenderLayer::Normal);

        assert_eq!(
            t.tile(id).unwrap().geometry_corner_radius(),
            swayward_config::CornerRadius {
                top_left: 0.,
                top_right: 0.,
                bottom_right: configured.bottom_right,
                bottom_left: configured.bottom_left,
            }
        );

        assert!(t.set_fullscreen(&1, true));
        t.update_render_elements(true, crate::layout::RenderLayer::Normal);
        assert_eq!(
            t.tile(id).unwrap().geometry_corner_radius(),
            swayward_config::CornerRadius::default()
        );
    }
}

#[test]
fn tab_strips_leave_only_outer_bottom_corners_on_split_children() {
    // A split below a tab strip is one decorated box. Its child borders can
    // own only the box's outer bottom corners; every interior corner is square.
    let configured = TEST_RADIUS;
    let square = swayward_config::CornerRadius::default();
    let rules = || ResolvedWindowRules {
        geometry_corner_radius: Some(configured),
        clip_to_geometry: Some(true),
        ..Default::default()
    };
    let add = |t: &mut TilingTree<TestWindow>, id: usize| {
        let window = TestWindow::with_rules(id, rules());
        let size = t.view_size();
        let clock = t.clock().clone();
        let mut tile = Tile::new(window, size, 1., clock, Rc::new(Options::default()));
        tile.set_sway_border(BorderStyle::Pixel, None, false)
            .unwrap();
        t.add_tile(tile, InsertTarget::Focused)
    };

    for (split, first_expected, second_expected) in [
        (
            Layout::SplitV,
            square,
            swayward_config::CornerRadius {
                bottom_right: configured.bottom_right,
                bottom_left: configured.bottom_left,
                ..square
            },
        ),
        (
            Layout::SplitH,
            swayward_config::CornerRadius {
                bottom_left: configured.bottom_left,
                ..square
            },
            swayward_config::CornerRadius {
                bottom_right: configured.bottom_right,
                ..square
            },
        ),
    ] {
        let mut t = tree((1200., 800.), 0.);
        let first = add(&mut t, 1);
        t.set_layout(t.root, Layout::Tabbed);
        // Split the tab's single child, then add a second leaf to it.
        t.split(first, split);
        let second = add(&mut t, 2);
        t.update_render_elements(true, crate::layout::RenderLayer::Normal);

        let radius_of =
            |t: &TilingTree<TestWindow>, id| t.tile(id).unwrap().geometry_corner_radius();
        assert_eq!(
            radius_of(&t, first),
            first_expected,
            "{split:?}: first child"
        );
        assert_eq!(
            radius_of(&t, second),
            second_expected,
            "{split:?}: second child"
        );
    }
}

#[test]
fn clipped_window_follows_the_border_inner_arc() {
    // The border owns the box's outer radius and the shader cuts its inner arc
    // at `outer - width`. The window must be clipped to that inner arc; clipping
    // it to the outer radius left a background crescent at every corner.
    let configured = swayward_config::CornerRadius::from(6.);
    let square = swayward_config::CornerRadius::default();
    let add = |t: &mut TilingTree<TestWindow>, id: usize, style, width| {
        let window = TestWindow::with_rules(
            id,
            ResolvedWindowRules {
                geometry_corner_radius: Some(configured),
                clip_to_geometry: Some(true),
                ..Default::default()
            },
        );
        let size = t.view_size();
        let clock = t.clock().clone();
        let mut tile = Tile::new(window, size, 1., clock, Rc::new(Options::default()));
        tile.set_sway_border(style, width, false).unwrap();
        t.add_tile(tile, InsertTarget::Focused)
    };

    // A 3px pixel border: the outline keeps the configured 6, the window gets 3.
    let mut t = tree((1200., 800.), 0.);
    let id = add(&mut t, 1, BorderStyle::Pixel, Some(3));
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    let tile = t.tile(id).unwrap();
    assert_eq!(tile.decoration_corner_radii().0, Some(configured));
    assert_eq!(
        tile.window_clip_radius_for_test(),
        swayward_config::CornerRadius::from(3.)
    );

    // A border at least as wide as the radius leaves the window square.
    let mut t = tree((1200., 800.), 0.);
    let id = add(&mut t, 1, BorderStyle::Pixel, Some(8));
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_eq!(t.tile(id).unwrap().window_clip_radius_for_test(), square);

    // No border: nothing wraps the window, so it keeps the configured radius.
    let mut t = tree((1200., 800.), 0.);
    let id = add(&mut t, 1, BorderStyle::None, None);
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_eq!(
        t.tile(id).unwrap().window_clip_radius_for_test(),
        configured
    );

    // A titlebar squares the top corners; only the bottom ones are inset.
    let mut t = tree((1200., 800.), 0.);
    let id = add(&mut t, 1, BorderStyle::Normal, Some(2));
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    assert_eq!(
        t.tile(id).unwrap().window_clip_radius_for_test(),
        swayward_config::CornerRadius {
            top_left: 0.,
            top_right: 0.,
            bottom_right: 4.,
            bottom_left: 4.,
        }
    );
}

/// A tile with border `style` whose window asks for `TEST_RADIUS` corners.
fn rounded_tile(t: &TilingTree<TestWindow>, id: usize, style: BorderStyle) -> Tile<TestWindow> {
    let rules = ResolvedWindowRules {
        geometry_corner_radius: Some(TEST_RADIUS),
        clip_to_geometry: Some(true),
        ..Default::default()
    };
    let mut tile = Tile::new(
        TestWindow::with_rules(id, rules),
        t.view_size(),
        1.,
        t.clock().clone(),
        t.options.clone(),
    );
    tile.set_sway_border(style, None, false).unwrap();
    tile
}

/// Adds rounded windows `1..=count` with border `style` and lays the root out as `layout`.
fn add_rounded_tiles(
    t: &mut TilingTree<TestWindow>,
    count: usize,
    style: BorderStyle,
    layout: Layout,
) -> Vec<NodeId> {
    let ids = (1..=count)
        .map(|id| t.add_tile(rounded_tile(t, id, style), InsertTarget::Focused))
        .collect();
    t.set_layout(t.root, layout);
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    ids
}

fn leaf_radius(t: &TilingTree<TestWindow>, id: NodeId) -> swayward_config::CornerRadius {
    t.tile(id).unwrap().geometry_corner_radius()
}

const TOP_CORNERS: DecoratedCorners = DecoratedCorners {
    bottom_right: false,
    bottom_left: false,
    ..DecoratedCorners::ALL
};

/// `TEST_RADIUS` on the bottom corners, which is what a leaf below a titlebar keeps.
const BOTTOM_RADIUS: swayward_config::CornerRadius = swayward_config::CornerRadius {
    top_left: 0.,
    top_right: 0.,
    ..TEST_RADIUS
};

#[test]
fn tiled_windows_have_square_corners_without_workspace_gaps() {
    let square = swayward_config::CornerRadius::default();
    for style in [BorderStyle::Normal, BorderStyle::Pixel, BorderStyle::None] {
        for layout in [
            Layout::SplitH,
            Layout::SplitV,
            Layout::Tabbed,
            Layout::Stacked,
        ] {
            for count in [1, 2] {
                let case = format!("{style:?} {layout:?} {count}");
                let mut t = tree_without_gaps_to_edge((1200., 800.), 0.);
                let ids = add_rounded_tiles(&mut t, count, style, layout);

                let geometry = t.compute_geometry();
                let strip = matches!(layout, Layout::Tabbed | Layout::Stacked);
                let titlebars = if strip || style == BorderStyle::Normal {
                    count
                } else {
                    0
                };
                assert_eq!(geometry.titlebars.len(), titlebars, "{case}");
                assert_eq!(geometry.titlebar_corners.len(), titlebars, "{case}");
                for corners in geometry.titlebar_corners.values() {
                    assert_eq!(*corners, DecoratedCorners::NONE, "{case}");
                }
                for id in ids {
                    assert_eq!(leaf_radius(&t, id), square, "{case}");
                    let tile = t.tile(id).unwrap();
                    assert_eq!(tile.window_clip_radius_for_test(), square, "{case}");
                    // The window's own radius is untouched, so it is back once gaps are.
                    assert_eq!(tile.window().geometry_corner_radius(), TEST_RADIUS);
                }
            }
        }
    }
}

#[test]
fn tiled_windows_keep_their_corners_with_workspace_gaps() {
    for (style, radius) in [
        (BorderStyle::Normal, BOTTOM_RADIUS),
        (BorderStyle::Pixel, TEST_RADIUS),
        (BorderStyle::None, TEST_RADIUS),
    ] {
        let mut t = tree((1200., 800.), 10.);
        for id in add_rounded_tiles(&mut t, 2, style, Layout::SplitH) {
            assert_eq!(leaf_radius(&t, id), radius, "{style:?}");
            if style == BorderStyle::Normal {
                assert_eq!(t.compute_geometry().titlebar_corners[&id], TOP_CORNERS);
            }
        }
    }
}

#[test]
fn struts_keep_tiled_corners_without_workspace_gaps() {
    let strut = FloatOrInt(20.);
    let none = Struts::default();
    for struts in [
        Struts {
            left: strut,
            ..none
        },
        Struts {
            right: strut,
            ..none
        },
        Struts { top: strut, ..none },
        Struts {
            bottom: strut,
            ..none
        },
    ] {
        let tree = || {
            tree_with_options_and_gaps_to_edge((1200., 800.), 0., false, |options| {
                options.layout.struts = struts;
                options.layout.smart_borders = swayward_config::SmartBorders::NoGaps;
            })
        };
        let mut t = tree();
        let id = add_rounded_tiles(&mut t, 1, BorderStyle::Pixel, Layout::SplitH)[0];
        assert_eq!(leaf_radius(&t, id), TEST_RADIUS, "{struts:?}");
        // Struts are not gaps to sway, so `smart_borders no_gaps` still hides the border.
        assert_eq!(
            t.compute_geometry().border_edges[&id],
            ResizeEdge::empty(),
            "{struts:?}"
        );

        let mut t = tree();
        let id = add_rounded_tiles(&mut t, 1, BorderStyle::Pixel, Layout::Tabbed)[0];
        assert_eq!(leaf_radius(&t, id), BOTTOM_RADIUS, "{struts:?}");
        assert_eq!(
            t.compute_geometry().titlebar_corners[&id],
            TOP_CORNERS,
            "{struts:?}"
        );
    }
}

/// A floating group is laid out with `gaps_to_edge` unset, but it is not tiled in the
/// workspace, so it stays rounded like a standalone floating window.
#[test]
fn floating_groups_keep_their_corners_without_workspace_gaps() {
    let top_left = DecoratedCorners {
        top_right: false,
        ..TOP_CORNERS
    };
    let top_right = DecoratedCorners {
        top_left: false,
        ..TOP_CORNERS
    };
    for (layout, titlebar_corners) in [
        (Layout::SplitH, [TOP_CORNERS, TOP_CORNERS]),
        (Layout::SplitV, [TOP_CORNERS, TOP_CORNERS]),
        (Layout::Tabbed, [top_left, top_right]),
        (Layout::Stacked, [TOP_CORNERS, DecoratedCorners::NONE]),
    ] {
        let workspace = tree_without_gaps_to_edge((1200., 800.), 0.);
        let first = rounded_tile(&workspace, 1, BorderStyle::Normal);
        let (mut t, root) = TilingTree::from_floating_tile(
            workspace.view_size(),
            Rectangle::new((100., 100.).into(), (600., 400.).into()),
            1.,
            workspace.clock().clone(),
            workspace.options.clone(),
            Box::new(first),
            layout,
        );
        let first = t.focus().unwrap();
        let second = t.add_tile(
            rounded_tile(&workspace, 2, BorderStyle::Normal),
            InsertTarget::Focused,
        );
        assert_eq!(t.resident_root(), Some(root));
        assert_eq!(t.parent_of_node(second), Some(root));
        t.update_render_elements(true, crate::layout::RenderLayer::Normal);

        let geometry = t.compute_geometry();
        for (id, corners) in [first, second].into_iter().zip(titlebar_corners) {
            assert_eq!(geometry.titlebar_corners[&id], corners, "{layout:?}");
            assert_eq!(leaf_radius(&t, id), BOTTOM_RADIUS, "{layout:?}");
        }
    }
}

/// The focus-ring colour each leaf draws after a render update.
fn ring_colors(t: &mut TilingTree<TestWindow>) -> HashMap<NodeId, Color32F> {
    t.update_render_elements(true, crate::layout::RenderLayer::Normal);
    t.windows()
        .map(|(id, _)| (id, t.tile(id).unwrap().border().color()))
        .collect()
}

#[test]
fn focusing_a_container_focuses_every_view_below_it() {
    let mut t = tree((1200., 800.), 0.);
    let a = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let b = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.split(b, Layout::SplitV);
    let c = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.set_focus(c);

    let colors = ring_colors(&mut t);
    let (focused, unfocused) = (colors[&c], colors[&a]);
    assert_ne!(focused, unfocused);
    assert_eq!(colors[&b], unfocused);

    // The split holding b and c.
    assert!(t.focus_parent());
    let split = t.focus().unwrap();
    assert_ne!(split, t.root);
    let colors = ring_colors(&mut t);
    assert_eq!(colors[&a], unfocused);
    assert_eq!(colors[&b], focused);
    assert_eq!(colors[&c], focused);
    assert!(t.is_visually_focused(b) && t.is_visually_focused(c));
    assert!(!t.is_visually_focused(a));

    // Focused views are drawn first, in depth-first order, then the remaining views.
    let order: Vec<_> = t.leaf_render_order(t.focus()).map(|(id, _)| id).collect();
    assert_eq!(order, [b, c, a]);

    // Views below the focused container share its titlebar class.
    assert_eq!(t.titlebar_state(b, true), titlebar::TitlebarState::Focused);
    assert_eq!(t.titlebar_state(c, true), titlebar::TitlebarState::Focused);
    assert_eq!(
        t.titlebar_state(c, false),
        titlebar::TitlebarState::FocusedInactive
    );
    assert_eq!(
        t.titlebar_state(a, true),
        titlebar::TitlebarState::Unfocused
    );

    // The workspace root focuses every view.
    assert!(t.focus_parent());
    assert_eq!(t.focus(), Some(t.root));
    let colors = ring_colors(&mut t);
    assert!([a, b, c].iter().all(|id| colors[id] == focused));
    assert_eq!(t.titlebar_state(a, true), titlebar::TitlebarState::Focused);
    let order: Vec<_> = t.leaf_render_order(t.focus()).map(|(id, _)| id).collect();
    assert_eq!(order, [a, b, c]);
}

#[test]
fn nested_tab_title_is_focused_only_when_its_container_is_focused() {
    let mut t = tree((1200., 800.), 0.);
    let p1 = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let p2 = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Tabbed);
    t.split(p2, Layout::SplitV);
    let inner = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.split(inner, Layout::SplitH);
    let deep = t.add_tile(tile(4, t.view_size()), InsertTarget::Focused);
    t.set_focus(deep);

    let p = t.parent_of_node(p2).unwrap();
    let s = t.parent_of_node(inner).unwrap();
    assert_ne!(s, p);
    assert_eq!(
        t.titlebar_state(p, true),
        titlebar::TitlebarState::FocusedTabTitle
    );
    // Focusing the nested split S keeps P's tab a tab title.
    t.set_focus(s);
    assert_eq!(
        t.titlebar_state(p, true),
        titlebar::TitlebarState::FocusedTabTitle
    );
    assert_eq!(t.titlebar_state(s, true), titlebar::TitlebarState::Focused);
    assert_eq!(
        t.titlebar_state(p1, true),
        titlebar::TitlebarState::Unfocused
    );
    // Focusing P itself focuses its tab.
    t.set_focus(p);
    assert_eq!(t.titlebar_state(p, true), titlebar::TitlebarState::Focused);
}

#[test]
fn a_later_urgent_descendant_makes_the_tab_title_urgent() {
    let mut t = tree((1200., 800.), 0.);
    let p1 = t.add_tile(tile(1, t.view_size()), InsertTarget::Focused);
    let p2 = t.add_tile(tile(2, t.view_size()), InsertTarget::Focused);
    t.set_layout(t.root, Layout::Tabbed);
    t.split(p2, Layout::SplitV);
    let second = t.add_tile(tile(3, t.view_size()), InsertTarget::Focused);
    t.set_focus(p1);
    let p = t.parent_of_node(p2).unwrap();
    assert_eq!(
        t.titlebar_state(p, true),
        titlebar::TitlebarState::Unfocused
    );

    // p2 is the first leaf of P; the urgent one is the second.
    t.tile(second).unwrap().window().0.urgent.set(true);
    assert_eq!(t.titlebar_state(p, true), titlebar::TitlebarState::Urgent);
    assert_eq!(t.titlebar_state(p1, true), titlebar::TitlebarState::Focused);
}

/// `view_autoconfigure` applies `hide_edge_borders` and `smart_borders` only to a view that is
/// neither floating nor inside a floating container (sway/tree/view.c:377-401).
#[test]
fn floating_groups_keep_every_border_edge() {
    for (hide_edge_borders, smart_borders) in [
        (
            swayward_config::HideEdgeBorders::Both,
            swayward_config::SmartBorders::Off,
        ),
        (
            swayward_config::HideEdgeBorders::None,
            swayward_config::SmartBorders::On,
        ),
    ] {
        let workspace = tree_with_options((1200., 800.), 0., |options| {
            options.layout.hide_edge_borders = hide_edge_borders;
            options.layout.smart_borders = smart_borders;
        });
        let (t, _) = TilingTree::from_floating_tile(
            workspace.view_size(),
            Rectangle::new((100., 100.).into(), (600., 400.).into()),
            1.,
            workspace.clock().clone(),
            workspace.options.clone(),
            Box::new(tile(1, workspace.view_size())),
            Layout::SplitH,
        );

        let leaf = t.focus().unwrap();
        assert_eq!(
            t.compute_geometry().border_edges[&leaf],
            ResizeEdge::all(),
            "{hide_edge_borders:?} {smart_borders:?}"
        );
    }
}
