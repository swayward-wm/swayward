use super::{DecorationLayer, *};

/// The size of sway's output box for an output of this logical size. wlroots truncates the
/// mode divided by the scale (wlr_output_effective_resolution,
/// wlroots/types/output/output.c:472-477) where `view_size` keeps the fraction, so 2560 px at
/// scale 1.5 is 1706 wide, not 1706.67.
pub(crate) fn output_box_size(view_size: Size<f64, Logical>) -> Size<f64, Logical> {
    view_size.to_i32_floor::<i32>().to_f64()
}

impl<W: LayoutElement> TilingTree<W> {
    pub fn active_window_visual_rectangle(&self) -> Option<Rectangle<f64, Logical>> {
        let id = self.focus?;
        let tile = self.tile(id)?;
        let mut rect = self.shown_geometry().leaf_boxes.remove(&id)?;
        rect.loc += tile.window_loc();
        rect.size = tile.window_size();
        Rectangle::from_size(self.view_size).intersection(rect)
    }

    /// The output box in the coordinates of the window's geometry, which sway unconstrains
    /// popups against (sway/desktop/xdg_shell.c:44-66).
    pub fn popup_target_rect(&self, window: &W::Id) -> Option<Rectangle<f64, Logical>> {
        let id = self.node_for_window(window)?;
        let tile = self.tile(id)?;
        let mut target = Rectangle::from_size(output_box_size(self.view_size));
        target.loc -= self.shown_geometry().leaf_boxes.remove(&id)?.loc;
        target.loc -= tile.window_loc();
        Some(target)
    }

    pub fn render_above_top_layer(&self) -> bool {
        self.is_active_pending_fullscreen()
    }

    pub fn start_open_animation(&mut self, window: &W::Id) -> bool {
        let Some(id) = self.node_for_window(window) else {
            return false;
        };
        let Some(tile) = self.tile_mut(id) else {
            return false;
        };
        tile.start_open_animation();
        true
    }

    /// Draws every view focused, for a group whose workspace holds the focus.
    pub fn set_all_focused(&mut self, all_focused: bool) {
        self.all_focused = all_focused;
    }

    /// Whether `id` or a view below it is urgent (sway's `container_has_urgent_child`).
    fn has_urgent_in(&self, id: NodeId) -> bool {
        self.leaf_tiles_in(id)
            .any(|(_, tile)| tile.window().is_urgent())
    }

    pub fn update_render_elements(&mut self, is_active: bool, layer: RenderLayer) {
        let geometries = self.shown_geometry();
        let visually_focused: HashSet<NodeId> = self
            .nodes
            .iter()
            .filter(|(id, node)| {
                matches!(node.value, TreeNode::Leaf { .. }) && self.is_visually_focused(**id)
            })
            .map(|(id, _)| *id)
            .collect();
        for (id, node) in &mut self.nodes {
            let TreeNode::Leaf { tile } = &mut node.value else {
                continue;
            };
            tile.set_border_visible(geometries.border_visible.contains(id));
            if layer.is_normal() == tile.is_moving_between_workspaces()
                || (!geometries.visible_leaves.contains(id) && tile.alpha_animation.is_none())
            {
                continue;
            }
            let Some(rect) = geometries.leaf_boxes.get(id) else {
                continue;
            };
            geometries.apply_tile_decorations(*id, tile);
            let mut view_rect = Rectangle::from_size(self.view_size);
            view_rect.loc -= rect.loc + tile.render_offset();
            tile.update_render_elements(is_active && visually_focused.contains(id), view_rect);
        }
        self.update_tab_indicators(is_active, &geometries.leaf_boxes);
    }

    pub fn tiles_with_render_positions(
        &self,
    ) -> impl Iterator<Item = (&Tile<W>, Point<f64, Logical>, bool)> {
        let geometries = self.shown_geometry();
        self.tile_render_positions(geometries.leaf_boxes, geometries.visible_leaves)
    }

    /// Visible-tile render positions from already computed leaf boxes, in depth-first order.
    fn tile_render_positions<'a>(
        &'a self,
        leaf_boxes: HashMap<NodeId, Rectangle<f64, Logical>>,
        visible: HashSet<NodeId>,
    ) -> impl Iterator<Item = (&'a Tile<W>, Point<f64, Logical>, bool)> + 'a {
        let scale = self.scale;
        self.leaf_tiles_in(self.root).filter_map(move |(id, tile)| {
            let rect = leaf_boxes.get(&id)?;
            let pos = (rect.loc + tile.render_offset())
                .to_physical_precise_round(scale)
                .to_logical(scale);
            Some((tile, pos, visible.contains(&id)))
        })
    }

    pub fn tiles_with_render_positions_mut(
        &mut self,
        round: bool,
    ) -> impl Iterator<Item = (&mut Tile<W>, Point<f64, Logical>)> {
        let geometries = self.shown_geometry();
        let scale = self.scale;
        self.nodes.iter_mut().filter_map(move |(id, node)| {
            let TreeNode::Leaf { tile } = &mut node.value else {
                return None;
            };
            let mut pos = geometries.leaf_boxes.get(id)?.loc + tile.render_offset();
            if round {
                pos = pos.to_physical_precise_round(scale).to_logical(scale);
            }
            Some((tile.as_mut(), pos))
        })
    }

    pub fn tiles_with_ipc_layouts(&self) -> impl Iterator<Item = (&Tile<W>, WindowLayout)> {
        let geometries = self.compute_geometry();
        self.iter_depth_first().filter_map(move |(id, node)| {
            let TreeNode::Leaf { tile } = node else {
                return None;
            };
            let mut layout = tile.ipc_layout_template();
            layout.tile_pos_in_workspace_view =
                geometries.leaf_boxes.get(&id).map(|rect| rect.loc.into());
            Some((tile.as_ref(), layout))
        })
    }

    pub fn tab_indicator_focus_target(&self, window: &W::Id) -> Option<&W> {
        let id = self.node_for_window(window)?;
        let candidates = self.nodes.iter().filter_map(|(parent, node)| {
            let TreeNode::Split {
                layout: Layout::Tabbed | Layout::Stacked,
                children,
                ..
            } = &node.value
            else {
                return None;
            };
            children
                .iter()
                .find(|child| self.first_leaf_in(**child) == Some(id))
                .map(|branch| (*parent, *branch))
        });
        let (_, represented) = candidates.max_by_key(|(parent, _)| {
            let mut depth = 0;
            let mut node = *parent;
            while let Some(next) = self.nodes.get(&node).and_then(|node| node.parent) {
                depth += 1;
                node = next;
            }
            depth
        })?;
        let parent = self.nodes.get(&represented)?.parent?;
        let focused = self.focused_leaf_in(parent)?;
        self.tile(focused).map(|tile| tile.window())
    }

    pub fn window_under(&self, pos: Point<f64, Logical>) -> Option<(&W, HitType)> {
        let geometries = self.shown_geometry();
        let titlebar = geometries
            .titlebars
            .iter()
            .filter(|(_, titlebar)| titlebar.visible && titlebar.rect.contains(pos))
            .max_by_key(|(id, _)| self.node_depth(**id))
            .map(|(_, titlebar)| titlebar);
        if let Some(titlebar) = titlebar {
            let (_, tile) = self.leaf_for_window(&titlebar.target)?;
            return Some((
                tile.window(),
                HitType::Activate {
                    is_tab_indicator: true,
                },
            ));
        }
        // Nested tab containers can overlap; as with titlebars, the deepest wins, and HashMap
        // order never decides.
        let mut indicators: Vec<_> = self.tab_indicators.iter().collect();
        indicators.sort_by_key(|(split, _)| (std::cmp::Reverse(self.node_depth(**split)), **split));
        for (split, indicator) in indicators {
            let Some((area, children)) = self.tab_area(*split, &geometries.leaf_boxes) else {
                continue;
            };
            if let Some(index) = indicator.hit(area, children.len(), self.scale, pos) {
                if let Some(tile) = children.get(index).and_then(|id| self.first_tile_in(*id)) {
                    return Some((
                        tile.window(),
                        HitType::Activate {
                            is_tab_indicator: true,
                        },
                    ));
                }
            }
        }
        self.tile_render_positions(geometries.leaf_boxes, geometries.visible_leaves)
            .filter(|(_, _, visible)| *visible)
            .find_map(|(tile, tile_pos, _)| HitType::hit_tile(tile, tile_pos, pos))
    }

    pub fn start_close_animation_for_window(
        &mut self,
        renderer: &mut GlesRenderer,
        window: &W::Id,
        blocker: TransactionBlocker,
    ) {
        let Some(id) = self.node_for_window(window) else {
            return;
        };
        let Some(pos) = self
            .shown_geometry()
            .leaf_boxes
            .remove(&id)
            .and_then(|rect| self.tile(id).map(|tile| rect.loc + tile.render_offset()))
        else {
            return;
        };
        let Some(tile) = self.tile_mut(id) else {
            return;
        };
        let Some(snapshot) = tile.take_unmap_snapshot() else {
            return;
        };
        let size = tile.tile_size();
        let anim = crate::animation::Animation::new(
            self.clock.clone(),
            0.,
            1.,
            0.,
            self.options.animations.window_close.anim,
        );
        let blocker = if self.options.disable_transactions {
            TransactionBlocker::completed()
        } else {
            blocker
        };
        match ClosingWindow::new(
            renderer,
            snapshot,
            Scale::from(self.scale),
            size,
            pos,
            blocker,
            anim,
        ) {
            Ok(closing) => self.closing_windows.push(closing),
            Err(err) => warn!("error creating a closing window animation: {err:?}"),
        }
    }

    pub fn render<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        xray_pos: XrayPos,
        focus_ring: bool,
        layer: RenderLayer,
        push: &mut dyn FnMut(TilingTreeRenderElement<R>),
    ) {
        let scale = Scale::from(self.scale);
        if layer.is_normal() {
            let view = Rectangle::from_size(self.view_size);
            for closing in self.closing_windows.iter().rev() {
                if let Some(elem) = closing.render(ctx.as_gles(), view, scale) {
                    push(elem.into());
                }
            }
            // Tab indicators belong to their container, which never moves between workspaces.
            for indicator in self.tab_indicators.values() {
                indicator.render(ctx.renderer, Point::default(), &mut |element| {
                    push(element.into())
                });
            }
        }
        let geometries = self.shown_geometry();
        self.titlebars.retain(geometries.titlebars.keys().copied());
        // Collected front to back in DECORATION_LAYERS order; see its comment for
        // why the uncovered top border must come before titlebars.
        for decoration_layer in Self::DECORATION_LAYERS {
            match decoration_layer {
                DecorationLayer::UncoveredTopBorders => self.render_uncovered_top_borders(
                    ctx.target,
                    &geometries,
                    focus_ring,
                    layer,
                    push,
                ),
                DecorationLayer::Titlebars => self.render_titlebars(
                    ctx.renderer,
                    ctx.target,
                    &geometries,
                    focus_ring,
                    layer,
                    push,
                ),
                DecorationLayer::Tiles => {
                    self.render_tiles(ctx.r(), &geometries, xray_pos, focus_ring, layer, push)
                }
            }
        }
    }

    /// Where chrome at `loc` draws in `layer`, or `None` when it belongs to the other layer.
    ///
    /// `owner` is the tile the chrome is part of: while that tile moves between workspaces, the
    /// chrome moves with it. Chrome of a container has no owner and is always in the normal layer.
    pub(super) fn chrome_location(
        &self,
        owner: Option<&Tile<W>>,
        loc: Point<f64, Logical>,
        layer: RenderLayer,
    ) -> Option<Point<f64, Logical>> {
        let moving = owner.filter(|tile| tile.is_moving_between_workspaces());
        if layer.is_normal() == moving.is_some() {
            return None;
        }
        Some(moving.map_or(loc, |tile| {
            // Rounded like the tile itself in render_tiles(), so the two stay flush.
            (loc + tile.render_offset())
                .to_physical_precise_round(self.scale)
                .to_logical(self.scale)
        }))
    }

    fn render_uncovered_top_borders<R: NiriRenderer>(
        &self,
        target: crate::render_helpers::RenderTarget,
        geometries: &geometry::Geometry<W::Id>,
        focus_ring: bool,
        layer: RenderLayer,
        push: &mut dyn FnMut(TilingTreeRenderElement<R>),
    ) {
        for (id, parts) in &geometries.uncovered_top_borders {
            let Some(tile) = self.tile(*id) else { continue };
            if target.should_hide(tile.window().rules().block_out_from) {
                continue;
            }
            for (index, mut rect) in parts.iter().copied().enumerate() {
                let Some(loc) = self.chrome_location(Some(tile), rect.loc, layer) else {
                    continue;
                };
                rect.loc = loc;
                if let Some(element) = self.titlebars.render_uncovered_top_border(
                    *id,
                    index,
                    rect,
                    *tile.border().config(),
                    focus_ring && self.is_visually_focused(*id),
                    tile.window().is_urgent(),
                ) {
                    push(element.into());
                }
            }
        }
    }

    fn render_titlebars<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        target: crate::render_helpers::RenderTarget,
        geometries: &geometry::Geometry<W::Id>,
        focus_ring: bool,
        layer: RenderLayer,
        push: &mut dyn FnMut(TilingTreeRenderElement<R>),
    ) {
        for (id, titlebar) in &geometries.titlebars {
            // A strip entry maps to the leaf it labels; anything
            // else is its own leaf.
            let leaf = geometries.titlebar_leaves.get(id).copied().unwrap_or(*id);
            let tile = self.tile(leaf);
            // A strip entry stays with the strip's container, even when it labels a moving leaf.
            let owner = self
                .tile(*id)
                .filter(|_| !geometries.titlebar_owned_by_parent.contains(id));
            let Some(loc) = self.chrome_location(owner, titlebar.rect.loc, layer) else {
                continue;
            };
            let block_out_from = tile.and_then(|tile| tile.window().rules().block_out_from);
            let mut titlebar = titlebar.clone();
            titlebar.rect.loc = loc;
            let Some(titlebar) = titlebar.present(target, block_out_from, || {
                self.titlebar_state(*id, focus_ring)
            }) else {
                continue;
            };
            // Match the decorated box's top corners, so a tab bar does not
            // draw square shoulders above a rounded frame.
            let radius = tile
                .map(|tile| {
                    tile.geometry_corner_radius_for(
                        geometries
                            .titlebar_corners
                            .get(id)
                            .copied()
                            .unwrap_or(DecoratedCorners::NONE),
                    )
                })
                .unwrap_or_default();
            if let Some(element) = self.titlebars.render(
                renderer,
                *id,
                &titlebar,
                self.scale,
                &self.options.layout.titlebar,
                (f64::from(radius.top_left), f64::from(radius.top_right)),
            ) {
                push(element.into());
            }
        }
    }

    fn render_tiles<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        geometries: &geometry::Geometry<W::Id>,
        xray_pos: XrayPos,
        focus_ring: bool,
        layer: RenderLayer,
        push: &mut dyn FnMut(TilingTreeRenderElement<R>),
    ) {
        for (id, tile) in self.leaf_render_order(self.focus) {
            if (!geometries.visible_leaves.contains(&id) && tile.alpha_animation.is_none())
                || layer.is_normal() == tile.is_moving_between_workspaces()
            {
                continue;
            }
            let Some(rect) = geometries.leaf_boxes.get(&id) else {
                continue;
            };
            let tile_pos = (rect.loc + tile.render_offset())
                .to_physical_precise_round(self.scale)
                .to_logical(self.scale);
            let xray = xray_pos.offset(tile_pos);
            tile.render(
                ctx.r(),
                tile_pos,
                xray,
                focus_ring && self.is_visually_focused(id),
                &mut |element| push(element.into()),
            );
        }
    }

    pub fn update_window(&mut self, window: &W::Id, serial: Option<Serial>) -> bool {
        let Some(id) = self.node_for_window(window) else {
            return false;
        };
        let Some(tile) = self.tile_mut(id) else {
            return false;
        };
        if let Some(serial) = serial {
            tile.window_mut().on_commit(serial);
        }
        tile.update_window();
        true
    }

    pub fn refresh(&mut self, is_active: bool, is_focused: bool) {
        self.refresh_with_floating(is_active, is_focused, false);
    }

    pub fn refresh_floating(&mut self, is_active: bool, is_focused: bool) {
        self.refresh_with_floating(is_active, is_focused, true);
    }

    fn refresh_with_floating(&mut self, is_active: bool, is_focused: bool, floating: bool) {
        let focus = self.focus;
        let resize = self
            .interactive_resize
            .as_ref()
            .map(|resize| (resize.window.clone(), resize.data));
        let individual =
            self.options.disable_transactions || self.options.disable_resize_throttling;
        self.settle_resize();
        let visible = self.visible_leaves();
        let mut shared_intent = self.shared_configure_intent(individual, &visible);
        if let Some(held) = &mut self.held_resize {
            if !held.configured && shared_intent != ConfigureIntent::Throttled {
                held.configured = true;
                // Even with no size to change, this makes the windows let go of the transaction.
                if shared_intent == ConfigureIntent::NotNeeded {
                    shared_intent = ConfigureIntent::CanSend;
                }
            }
        }
        let working_area = self.working_area();
        for (id, node) in &mut self.nodes {
            let TreeNode::Leaf { tile } = &mut node.value else {
                continue;
            };
            let window = tile.window_mut();
            let focused = Some(*id) == focus;
            window.set_active_in_column(focused);
            window.set_floating(floating);
            window.set_untiled(false);
            window.set_activated(
                is_active && (!self.options.deactivate_unfocused_windows || focused && is_focused),
            );
            window.set_interactive_resize(
                resize
                    .as_ref()
                    .and_then(|(target, data)| (window.id() == target).then_some(*data)),
            );
            window.set_bounds(super::state::toplevel_bounds(
                &self.options,
                working_area,
                self.gaps,
                window.rules(),
            ));
            // A hidden window is not part of the transaction, so it goes at its own pace.
            let intent = if individual || !visible.contains(id) {
                window.configure_intent()
            } else {
                shared_intent
            };
            if matches!(
                intent,
                ConfigureIntent::CanSend | ConfigureIntent::ShouldSend
            ) {
                window.send_pending_configure();
            }
            window.refresh();
        }
        self.settle_resize();
    }

    fn shared_configure_intent(
        &self,
        individual: bool,
        visible: &HashSet<NodeId>,
    ) -> ConfigureIntent {
        if individual {
            return ConfigureIntent::CanSend;
        }
        visible.iter().filter_map(|id| self.tile(*id)).fold(
            ConfigureIntent::NotNeeded,
            |intent, tile| match (intent, tile.window().configure_intent()) {
                (_, ConfigureIntent::ShouldSend) => ConfigureIntent::ShouldSend,
                (ConfigureIntent::NotNeeded, next) => next,
                (ConfigureIntent::CanSend, ConfigureIntent::Throttled) => {
                    ConfigureIntent::Throttled
                }
                (intent, _) => intent,
            },
        )
    }

    fn first_tile_in(&self, id: NodeId) -> Option<&Tile<W>> {
        self.leaf_tiles_in(id).next().map(|(_, tile)| tile)
    }

    fn tab_area(
        &self,
        id: NodeId,
        geometries: &HashMap<NodeId, Rectangle<f64, Logical>>,
    ) -> Option<(Rectangle<f64, Logical>, Vec<NodeId>)> {
        let TreeNode::Split {
            layout, children, ..
        } = &self.nodes.get(&id)?.value
        else {
            return None;
        };
        if *layout != Layout::Tabbed || children.is_empty() {
            return None;
        }
        let mut area = None;
        for child in children {
            let leaf = self.first_leaf_in(*child)?;
            let rect = *geometries.get(&leaf)?;
            area = Some(area.map_or(rect, |mut area: Rectangle<f64, Logical>| {
                let right = (area.loc.x + area.size.w).max(rect.loc.x + rect.size.w);
                let bottom = (area.loc.y + area.size.h).max(rect.loc.y + rect.size.h);
                area.loc.x = area.loc.x.min(rect.loc.x);
                area.loc.y = area.loc.y.min(rect.loc.y);
                area.size.w = right - area.loc.x;
                area.size.h = bottom - area.loc.y;
                area
            }));
        }
        Some((area?, children.to_vec()))
    }

    /// When the tab a tabbed container shows changes, fades the newly shown tab in and the
    /// previously shown one out (every other tab when the container is new).
    fn animate_tab_switch(&mut self, id: NodeId, children: &[NodeId]) {
        let active = self.shown_child_in(id);
        if self.tab_active.get(&id).copied() == active {
            return;
        }
        let movement = self.options.animations.window_movement.0;
        let previous = self.tab_active.insert(id, active.unwrap_or(id));
        for child in children {
            let Some(leaf) = self.first_leaf_in(*child) else {
                continue;
            };
            if let Some(tile) = self.tile_mut(leaf) {
                if Some(*child) == active {
                    tile.ensure_alpha_animates_to_1();
                } else if previous.is_none() || previous == Some(*child) {
                    tile.animate_alpha(1., 0., movement);
                }
            }
        }
    }

    fn tab_infos(
        &self,
        children: &[NodeId],
        geometries: &HashMap<NodeId, Rectangle<f64, Logical>>,
    ) -> Vec<TabInfo> {
        let config = self.options.layout.tab_indicator;
        children
            .iter()
            .filter_map(|child| {
                let leaf = self.first_leaf_in(*child)?;
                let tile = self.tile(leaf)?;
                let rect = geometries.get(&leaf)?;
                Some(TabInfo::from_tile(
                    tile,
                    rect.loc,
                    self.all_focused
                        || self.focus.is_some_and(|focus| {
                            self.contains_node(*child, focus) || self.contains_node(focus, *child)
                        }),
                    self.has_urgent_in(*child),
                    &config,
                ))
            })
            .collect()
    }

    fn update_tab_indicators(
        &mut self,
        is_active: bool,
        geometries: &HashMap<NodeId, Rectangle<f64, Logical>>,
    ) {
        let tabbed: Vec<_> = self
            .nodes
            .iter()
            .filter_map(|(id, node)| match &node.value {
                TreeNode::Split {
                    layout: Layout::Tabbed,
                    children,
                    ..
                } => Some((*id, children.to_vec())),
                _ => None,
            })
            .collect();
        self.tab_indicators
            .retain(|id, _| tabbed.iter().any(|(tabbed, _)| tabbed == id));
        self.tab_active
            .retain(|id, _| tabbed.iter().any(|(tabbed, _)| tabbed == id));
        for (id, children) in tabbed {
            let Some((area, _)) = self.tab_area(id, geometries) else {
                continue;
            };
            self.animate_tab_switch(id, &children);
            let config = self.options.layout.tab_indicator;
            let tabs = self.tab_infos(&children, geometries);
            let is_new = !self.tab_indicators.contains_key(&id);
            let indicator = self
                .tab_indicators
                .entry(id)
                .or_insert_with(|| TabIndicator::new(config));
            if is_new {
                indicator.start_open_animation(
                    self.clock.clone(),
                    self.options.animations.window_open.anim,
                );
            }
            indicator.update_render_elements(
                true,
                area,
                Rectangle::from_size(self.view_size),
                tabs.len(),
                tabs.into_iter(),
                is_active,
                self.scale,
            );
        }
    }

    /// Which decoration layers the tiling tree collects, front to back.
    ///
    /// Render elements are collected front to back, so an element pushed earlier
    /// is drawn on top. The uncovered top border sits exactly where an inactive
    /// tab's titlebar ring is drawn, so it must be collected before titlebars, or
    /// the ring paints over it and the line breaks under every inactive tab.
    pub(super) const DECORATION_LAYERS: [DecorationLayer; 3] = [
        DecorationLayer::UncoveredTopBorders,
        DecorationLayer::Titlebars,
        DecorationLayer::Tiles,
    ];

    /// Nodes in the order their render elements are collected, front to back.
    ///
    /// The focused node comes first so its decorations sit above sibling shadows. This mirrors
    /// sway's arranged tabbed and stacked scene, where only the active child's border is enabled
    /// (sway/desktop/transaction.c:313-370). Plain depth-first order lets a preceding sibling's
    /// shadow darken the focused border where the two meet.
    pub(super) fn leaf_render_order(
        &self,
        focus: Option<NodeId>,
    ) -> impl Iterator<Item = (NodeId, &Tile<W>)> {
        self.leaf_tiles_in_order(self.root, if self.all_focused { None } else { focus })
    }

    /// Whether `id` sits inside the focused node, so it draws with focused styling.
    ///
    /// Focusing a container (`focus parent`) focuses every view below it, as in sway's
    /// `parent_focused` (sway/tree/view.c).
    pub(super) fn is_visually_focused(&self, id: NodeId) -> bool {
        self.all_focused
            || self
                .focus
                .is_some_and(|focus| self.contains_node(focus, id))
    }

    /// The titlebar colour class of the node `id`, a view or a tab/stack entry's container.
    pub(super) fn titlebar_state(&self, id: NodeId, workspace_focused: bool) -> TitlebarState {
        let urgent = self.has_urgent_in(id);
        let focused = self.is_visually_focused(id);
        let focused_tab_title = !urgent
            && !focused
            && self.focus.is_some_and(|focus| {
                self.contains_node(id, focus)
                    && self
                        .nodes
                        .get(&id)
                        .and_then(|node| node.parent)
                        .and_then(|parent| self.nodes.get(&parent))
                        .is_some_and(|parent| {
                            matches!(
                                parent.value,
                                TreeNode::Split {
                                    layout: Layout::Tabbed | Layout::Stacked,
                                    ..
                                }
                            )
                        })
            });
        TitlebarState::for_focus(urgent, focused, workspace_focused, focused_tab_title)
    }
}
