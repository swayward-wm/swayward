use super::*;

impl<W: LayoutElement> FloatingLayout<W> {
    pub fn render<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        xray_pos: XrayPos,
        view_rect: Rectangle<f64, Logical>,
        focus_ring: bool,
        all_focused: bool,
        layer: RenderLayer,
        push: &mut dyn FnMut(FloatingLayoutRenderElement<R>),
    ) {
        let scale = Scale::from(self.scale);
        let active = self.active_window_id.as_ref();
        let active_root = self.active_tree_entry().map(|entry| entry.root);
        // Closing snapshots are still tied to standalone slots, not to group slots.
        let mut closing_order =
            (layer.is_normal() && !self.closing_windows.is_empty()).then(|| {
                let indices: Vec<_> = self
                    .closing_windows
                    .iter()
                    .map(|(index, _)| *index)
                    .collect();
                floating_stack_order(self.standalones().count(), &indices)
                    .into_iter()
                    .peekable()
            });
        let mut draw_closing =
            |ctx: &mut RenderCtx<R>, push: &mut dyn FnMut(FloatingLayoutRenderElement<R>)| {
                if let Some(order) = &mut closing_order {
                    while let Some(FloatingStackElement::Closing(index)) =
                        order.next_if(|element| matches!(element, FloatingStackElement::Closing(_)))
                    {
                        let (_, closing) = &self.closing_windows[index];
                        if let Some(element) = closing.render(ctx.as_gles(), view_rect, scale) {
                            push(element.into());
                        }
                    }
                    order.next();
                }
            };

        // Elements are pushed front to back.
        for (_, root) in self.stacked_roots() {
            let entry = match root {
                FloatingRoot::Group(entry) => {
                    // Only the group holding the active view shows its focus.
                    let ring = focus_ring && (all_focused || Some(entry.root) == active_root);
                    entry
                        .tree
                        .render(ctx.r(), xray_pos, ring, layer, &mut |element| {
                            push(element.into())
                        });
                    continue;
                }
                FloatingRoot::Window(entry) => entry,
            };
            draw_closing(&mut ctx, push);
            let tile = &entry.tile;
            if layer.is_normal() == tile.is_moving_between_workspaces() {
                continue;
            }
            let tile_pos = entry.render_position(self.scale);
            let win = tile.window();
            let focused = all_focused || Some(win.id()) == active;

            if let Some(rect) = self.titlebar_rect(tile, tile_pos, tile.animated_tile_size().w) {
                let titlebar = Titlebar {
                    target: win.id().clone(),
                    rect,
                    ipc_rect: Rectangle::default(),
                    title: win.title(),
                    marks: win.marks(),
                    state: TitlebarState::Unfocused,
                    visible: true,
                };
                if let Some(titlebar) =
                    titlebar.present(ctx.target, win.rules().block_out_from, || {
                        TitlebarState::for_focus(win.is_urgent(), focused, focus_ring, false)
                    })
                {
                    let radius = win.geometry_corner_radius();
                    if let Some(element) = entry.titlebar.render(
                        ctx.renderer,
                        &titlebar,
                        self.scale,
                        &self.options.layout.titlebar,
                        (f64::from(radius.top_left), f64::from(radius.top_right)),
                    ) {
                        push(element.into());
                    }
                }
            }

            let xray_pos = xray_pos.offset(tile_pos);
            tile.render(
                ctx.r(),
                tile_pos,
                xray_pos,
                focus_ring && focused,
                &mut |elem| push(elem.into()),
            );
        }
        draw_closing(&mut ctx, push);
    }
}
