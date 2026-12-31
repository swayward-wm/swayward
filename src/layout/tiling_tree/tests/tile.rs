use super::*;

/// A decorated tile with a `normal` border (and so a titlebar) at `scale`.
fn decorated_tile(scale: f64, view_size: (f64, f64)) -> (TestWindow, Tile<TestWindow>) {
    let mut options = Options::default();
    options.layout.border.off = false;
    let window = TestWindow::new(1);
    let tile = Tile::new(
        window.clone(),
        Size::from(view_size),
        scale,
        Clock::with_time(Duration::ZERO),
        Rc::new(options),
    );
    assert!(tile.has_sway_titlebar());
    (window, tile)
}

/// The titlebar is on top of a `normal` tile but not of a fullscreen one, and `update_window()`
/// adopts the new sizing mode before it reconstructs the box the animation starts from.
#[test]
fn fullscreen_resize_animates_from_the_box_the_titlebar_was_in() {
    let (window, mut tile) = decorated_tile(1., (1280., 720.));
    let before = tile.tile_size();

    window.commit_animated(Size::from((1280, 720)), SizingMode::Fullscreen);
    tile.update_window();

    assert_eq!(tile.resize_animation_tile_size_from(), Some(before));
}

/// A tab strip takes the titlebar away from its entry, and the tiling tree hands the tile its new
/// edges and tab-strip ownership at configure time, before the client has committed the size the
/// old decorations were drawn around.
#[test]
fn tabbed_resize_animates_from_the_box_the_old_edges_were_in() {
    // A fractional scale, where the titlebar height and the border width round differently.
    let (window, mut tile) = decorated_tile(1.5, (1280., 720.));
    let before = tile.tile_size();

    // What `apply_tile_decorations` does to an entry that joins a tab strip.
    tile.set_border_edges(ResizeEdge::all() - ResizeEdge::TOP);
    tile.set_decorated_box(DecoratedCorners::NONE, true, true);
    window.commit_animated(Size::from((1280, 600)), SizingMode::Normal);
    tile.update_window();

    assert_eq!(tile.resize_animation_tile_size_from(), Some(before));
}

/// Nothing is remembered across an update, so an ordinary resize under unchanged decorations
/// still starts from the box it is in.
#[test]
fn an_undecorated_change_animates_from_the_current_box() {
    let (window, mut tile) = decorated_tile(1., (1280., 720.));
    let before = tile.tile_size();

    window.commit_animated(Size::from((600, 400)), SizingMode::Normal);
    tile.update_window();

    assert_eq!(tile.resize_animation_tile_size_from(), Some(before));
}

#[test]
fn tile_resolves_toggle_rule_before_storing_border_state() {
    let rules = ResolvedWindowRules {
        sway_border: Some(BorderStyle::Toggle),
        ..Default::default()
    };
    let tile = tile_from(TestWindow::with_rules(1, rules), Size::from((500., 500.)));

    assert_eq!(tile.sway_border(), (BorderStyle::None, 0));
}

#[test]
fn tile_activation_region_contains_only_server_decorations() {
    let mut options = Options::default();
    options.layout.border.off = false;
    let tile = Tile::new(
        TestWindow::new(1),
        Size::from((500., 500.)),
        1.,
        Clock::with_time(Duration::ZERO),
        Rc::new(options),
    );
    let border = tile.effective_border_width().unwrap();
    let window = tile.window_loc();
    assert!(matches!(
        tile.hit((window.x - border / 2., window.y + 10.).into()),
        Some(HitType::Activate {
            is_tab_indicator: false
        })
    ));
    assert!(matches!(
        tile.hit((window.x + 10., window.y + 10.).into()),
        Some(HitType::Input { .. })
    ));
}
