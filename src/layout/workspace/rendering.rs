use super::*;

impl<W: LayoutElement> Workspace<W> {
    pub fn render_scrolling<R: NiriRenderer>(
        &self,
        ctx: RenderCtx<R>,
        xray_pos: XrayPos,
        focus_ring: bool,
        layer: RenderLayer,
        push: &mut dyn FnMut(WorkspaceRenderElement<R>),
    ) {
        let scrolling_focus_ring = focus_ring && !self.floating_is_active();
        self.tiling
            .render(ctx, xray_pos, scrolling_focus_ring, layer, &mut |elem| {
                push(elem.into())
            });
    }

    pub fn render_floating<R: NiriRenderer>(
        &self,
        ctx: RenderCtx<R>,
        xray_pos: XrayPos,
        focus_ring: bool,
        layer: RenderLayer,
        push: &mut dyn FnMut(WorkspaceRenderElement<R>),
    ) {
        if !self.is_floating_visible() && layer.is_normal() {
            return;
        }

        let view_rect = Rectangle::from_size(self.view_size);
        let workspace_focused = self.is_workspace_focused();
        let floating_focus_ring = focus_ring && (self.floating_is_active() || workspace_focused);
        self.floating.render(
            ctx,
            xray_pos,
            view_rect,
            floating_focus_ring,
            workspace_focused,
            layer,
            &mut |elem| push(elem.into()),
        );
    }

    pub fn render_shadow<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        push: &mut dyn FnMut(ShadowRenderElement),
    ) {
        self.shadow.render(renderer, Point::from((0., 0.)), push);
    }

    pub fn render_background(&self) -> SolidColorRenderElement {
        SolidColorRenderElement::from_buffer(
            &self.background_buffer,
            Point::new(0., 0.),
            1.,
            Kind::Unspecified,
        )
    }

    pub fn render_above_top_layer(&self) -> bool {
        self.fullscreen_window_above_top_layer().is_some()
    }

    pub fn fullscreen_window_above_top_layer(&self) -> Option<&W> {
        if self.tiling.render_above_top_layer() {
            return self.tiling.active_window();
        }

        // A fullscreen floating view is in the tiling tree, but one in a floating group stays in
        // the group. Sway puts both above the top layer (sway/tree/root.c:43-49).
        let id = self.floating.fullscreen_window()?;
        self.floating
            .tiles()
            .map(Tile::window)
            .find(|window| window.id() == id)
    }

    pub fn is_floating_visible(&self) -> bool {
        // If focus is on a fullscreen tiled window, hide the floating windows.
        self.layer_focus.floaters_are_raised() || !self.tiling.render_above_top_layer()
    }
}
