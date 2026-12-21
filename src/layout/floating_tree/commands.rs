use smithay::utils::Coordinate;

use super::*;
use crate::layout::tiling_tree::Layout as TreeLayout;

#[derive(Clone, Copy)]
enum Axis {
    Width,
    Height,
}

impl Axis {
    fn get<N: Coordinate>(self, size: Size<N, Logical>) -> N {
        match self {
            Self::Width => size.w,
            Self::Height => size.h,
        }
    }

    fn set<N: Coordinate>(self, size: &mut Size<N, Logical>, value: N) {
        match self {
            Self::Width => size.w = value,
            Self::Height => size.h = value,
        }
    }

    fn window_dimension<W: LayoutElement>(self, tile: &Tile<W>, outer: f64) -> f64 {
        match self {
            Self::Width => tile.window_width_for_tile_width(outer),
            Self::Height => tile.window_height_for_tile_height(outer),
        }
    }
}

impl<W: LayoutElement> FloatingLayout<W> {
    pub fn add_tile(&mut self, mut tile: Tile<W>, activate: bool) {
        tile.update_config(self.view_size, self.scale, self.options.clone());
        tile.set_sway_csd_floating(true);
        tile.set_border_edges(ResizeEdge::all());
        tile.set_decorated_box(
            crate::layout::tile::DecoratedCorners::ALL,
            tile.has_sway_titlebar(),
            false,
        );

        // Restore the previous floating window size, and in case the tile is fullscreen,
        // unfullscreen it.
        let floating_size = tile.layers.floating_window_size;
        let win = tile.window_mut();
        let mut size = if !win.pending_sizing_mode().is_normal() {
            // If the window was fullscreen or maximized without a floating size, ask for (0, 0).
            floating_size.unwrap_or_default()
        } else {
            // If the window wasn't fullscreen without a floating size (e.g. it was tiled before),
            // ask for the current size. If the current size is unknown (the window was only ever
            // fullscreen until now), fall back to (0, 0).
            floating_size.unwrap_or_else(|| win.expected_size().unwrap_or_default())
        };

        if win.pending_sizing_mode().is_normal() && size.w > 1 && size.h > 1 {
            size = constrain_floating_size(
                size,
                self.options.layout.floating_minimum_size,
                self.options.layout.floating_maximum_size,
                self.view_size,
                win.min_size(),
                win.max_size(),
            );
        } else {
            let min_size = win.min_size();
            let max_size = win.max_size();
            size.w = ensure_min_max_size_maybe_zero(size.w, min_size.w, max_size.w);
            size.h = ensure_min_max_size_maybe_zero(size.h, min_size.h, max_size.h);
        }

        win.request_size_once(size, true);

        if activate || self.is_empty() {
            self.active_window_id = Some(win.id().clone());
        }

        let pos = if tile.layers.floating_pos.is_some() {
            self.stored_or_default_tile_pos(&tile).unwrap()
        } else if tile.window().pending_sizing_mode().is_normal() {
            // Sway centres the natural size clamped by `floating_minimum_size` and
            // `floating_maximum_size` alone, not by the client's size hints
            // (`floating_natural_resize`, sway/tree/container.c:833-847): a view that
            // maps at 1x1 is centred as 75x50.
            let natural = floating_size.unwrap_or_else(|| tile.window().natural_size());
            let (minimum, maximum) = floating_constraints(
                self.options.layout.floating_minimum_size,
                self.options.layout.floating_maximum_size,
                self.view_size,
            );
            let content = Size::from((
                f64::from(natural.w).min(maximum.w).max(minimum.w),
                f64::from(natural.h).min(maximum.h).max(minimum.h),
            ));
            self.centered_content_tile_pos(&tile, content)
        } else if size.w > 1 && size.h > 1 {
            self.centered_content_tile_pos(&tile, size.to_f64())
        } else {
            let tile_size = size.to_f64() + tile.tile_size() - tile.window_size();
            center_preferring_top_left_in_area(self.working_area, tile_size)
        };

        let data = Data::new(self.view_size, self.working_area, &tile, pos);
        // A new root goes on top. Sway has no transient stacking: a dialog
        // takes its place in `workspace->floating` like any other container
        // (`container_set_floating`, sway/tree/container.c:941-954).
        let stamp = self.bump_stamp();
        self.insert_root(
            0,
            FloatingRoot::Window(FloatingEntry {
                tile: Box::new(tile),
                data,
                stamp,
                titlebar: Box::default(),
            }),
        );
    }

    /// Sway centers a floating view's content box, not its decorated container, on the
    /// workspace, or on the output when the content is larger than the workspace
    /// (`container_floating_resize_and_center`, sway/tree/container.c:878-893).
    fn centered_content_tile_pos(
        &self,
        tile: &Tile<W>,
        content: Size<f64, Logical>,
    ) -> Point<f64, Logical> {
        let area = if content.w > self.working_area.size.w || content.h > self.working_area.size.h {
            Rectangle::from_size(self.view_size)
        } else {
            self.working_area
        };
        // Sway keeps the half pixel and truncates it when it reports the box
        // (`container_get_box` into an int `wlr_box`, sway/ipc-json.c:241-247); flooring
        // gives the same integers.
        let mut content_loc = area.loc + (area.size.to_point() - content.to_point()).downscale(2.);
        content_loc.x = content_loc.x.floor();
        content_loc.y = content_loc.y.floor();
        // Floating tiles draw all four borders, so left equals bottom.
        let side = tile.tile_width_for_window_width(0.) / 2.;
        let top = tile.tile_height_for_window_height(0.) - side;
        content_loc - Point::from((side, top))
    }

    pub fn remove_tile(
        &mut self,
        id: &W::Id,
        transaction: crate::utils::transaction::Transaction,
    ) -> RemovedTile<W> {
        self.interactive_resize_end(Some(id));
        if let Some(idx) = self.idx_of(id) {
            return self.remove_tile_by_idx(idx);
        }

        let (tree_idx, _) = self
            .tree_entry_for_window(id)
            .expect("window must belong to a floating entry");
        let tree = &mut self.group_mut(tree_idx).tree;
        let tile = tree
            .remove_tile(id, transaction)
            .expect("floating tree window must remain present until removal");
        if tree.is_empty() {
            self.remove_root(tree_idx);
        }
        if Some(tile.window().id()) == self.active_window_id.as_ref() {
            self.active_window_id = self.fallback_active_window();
        }
        removed_floating_tile(tile, self.working_area)
    }

    fn remove_tile_by_idx(&mut self, idx: usize) -> RemovedTile<W> {
        let FloatingEntry {
            mut tile,
            data,
            stamp,
            ..
        } = self.remove_standalone(idx);
        tile.layers.floating_stamp = Some(stamp);

        if Some(tile.window().id()) == self.active_window_id.as_ref() {
            self.active_window_id = self.fallback_active_window();
        }

        // Store the floating position.
        tile.layers.floating_pos = Some(data.pos);

        removed_floating_tile(*tile, self.working_area)
    }

    pub fn start_close_animation_for_window(
        &mut self,
        renderer: &mut GlesRenderer,
        id: &W::Id,
        blocker: TransactionBlocker,
    ) {
        if let Some((idx, _)) = self.tree_entry_for_window(id) {
            let entry = self.group_mut(idx);
            entry
                .tree
                .start_close_animation_for_window(renderer, id, blocker);
            return;
        }

        let Some(idx) = self.idx_of(id) else {
            return;
        };
        let slot = self.standalone_slot(idx);
        let entry = self.standalone_mut(idx);
        let Some(snapshot) = entry.tile.take_unmap_snapshot() else {
            return;
        };
        let size = entry.tile.tile_size();
        let pos = entry.data.logical_pos + entry.tile.render_offset();
        self.start_close_animation_at(renderer, snapshot, size, pos, blocker, slot);
    }

    pub fn activate_window_without_raising(&mut self, id: &W::Id) -> bool {
        let Some(target) = self.target_for_window(id) else {
            return false;
        };
        if !matches!(target, FloatingTarget::Standalone(_)) {
            self.group_mut(target.root_index()).tree.activate_window(id);
        }
        self.active_window_id = Some(id.clone());
        true
    }

    /// Makes `id` the active floating view without touching its group's focus
    /// stack, for a view that arrived already holding seat focus: sway's
    /// `seat_set_focus` returns early for the focused node, so its new
    /// ancestors are not raised (sway/input/seat.c:1146-1150).
    pub fn adopt_focused_window(&mut self, id: &W::Id) -> bool {
        if !self.has_window(id) {
            return false;
        }
        self.active_window_id = Some(id.clone());
        true
    }

    pub fn activate_window(&mut self, id: &W::Id) -> bool {
        let Some(target) = self.target_for_window(id) else {
            return false;
        };
        let mut root = self.remove_root(target.root_index());
        if let FloatingRoot::Group(entry) = &mut root {
            entry.tree.activate_window(id);
        }
        root.set_stamp(self.bump_stamp());
        self.insert_root(0, root);
        self.active_window_id = Some(id.clone());
        true
    }

    /// Closing snapshots keep their historic slot among standalone roots, even
    /// when a group crosses that slot in the live stack.
    fn standalone_slot(&self, index: usize) -> usize {
        self.roots[..index]
            .iter()
            .filter(|root| matches!(root, FloatingRoot::Window(_)))
            .count()
    }

    pub(super) fn insert_root(&mut self, index: usize, root: FloatingRoot<W>) {
        if matches!(root, FloatingRoot::Window(_)) && !self.closing_windows.is_empty() {
            let slot = self.standalone_slot(index);
            for (closing, _) in &mut self.closing_windows {
                *closing += usize::from(*closing >= slot);
            }
        }
        self.roots.insert(index, root);
    }

    pub(super) fn remove_root(&mut self, index: usize) -> FloatingRoot<W> {
        if matches!(self.roots[index], FloatingRoot::Window(_)) && !self.closing_windows.is_empty()
        {
            let slot = self.standalone_slot(index);
            for (closing, _) in &mut self.closing_windows {
                *closing -= usize::from(*closing > slot);
            }
        }
        self.roots.remove(index)
    }

    pub(super) fn remove_standalone(&mut self, index: usize) -> FloatingEntry<W> {
        let FloatingRoot::Window(entry) = self.remove_root(index) else {
            unreachable!()
        };
        entry
    }

    /// Starts a close animation for a tile that was not in this layout's stack, such as one
    /// being dragged; it renders in front.
    pub fn start_close_animation_for_tile(
        &mut self,
        renderer: &mut GlesRenderer,
        snapshot: TileRenderSnapshot,
        tile_size: Size<f64, Logical>,
        tile_pos: Point<f64, Logical>,
        blocker: TransactionBlocker,
    ) {
        self.start_close_animation_at(renderer, snapshot, tile_size, tile_pos, blocker, 0);
    }

    fn start_close_animation_at(
        &mut self,
        renderer: &mut GlesRenderer,
        snapshot: TileRenderSnapshot,
        tile_size: Size<f64, Logical>,
        tile_pos: Point<f64, Logical>,
        blocker: TransactionBlocker,
        stack_index: usize,
    ) {
        let anim = Animation::new(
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

        let scale = Scale::from(self.scale);
        let res = ClosingWindow::new(
            renderer, snapshot, scale, tile_size, tile_pos, blocker, anim,
        );
        match res {
            Ok(closing) => {
                self.closing_windows.push((stack_index, closing));
            }
            Err(err) => {
                warn!("error creating a closing window animation: {err:?}");
            }
        }
    }

    pub fn toggle_window_width(&mut self, id: Option<&W::Id>, forwards: bool) {
        let Some(id) = id.or(self.active_window_id.as_ref()).cloned() else {
            return;
        };
        let Some(idx) = self.idx_of(&id) else {
            return;
        };

        let available_size = self.working_area.size.w;

        let len = self.options.layout.preset_column_widths.len();
        let tile = &self.standalone(idx).tile;
        let preset_idx = if let Some(idx) = tile.layers.floating_preset_width_idx {
            (idx + if forwards { 1 } else { len - 1 }) % len
        } else {
            let current_window = tile.window_expected_or_current_size().w;
            let current_tile = tile.tile_expected_or_current_size().w;

            let mut it = self
                .options
                .layout
                .preset_column_widths
                .iter()
                .map(|preset| resolve_preset_size(*preset, available_size));

            if forwards {
                it.position(|resolved| {
                    match resolved {
                        // Some allowance for fractional scaling purposes.
                        ResolvedSize::Tile(resolved) => current_tile + 1. < resolved,
                        ResolvedSize::Window(resolved) => current_window + 1. < resolved,
                    }
                })
                .unwrap_or(0)
            } else {
                it.rposition(|resolved| {
                    match resolved {
                        // Some allowance for fractional scaling purposes.
                        ResolvedSize::Tile(resolved) => resolved + 1. < current_tile,
                        ResolvedSize::Window(resolved) => resolved + 1. < current_window,
                    }
                })
                .unwrap_or(len - 1)
            }
        };

        let preset = self.options.layout.preset_column_widths[preset_idx];
        self.set_window_width(
            Some(&id),
            SizeChange::from(preset),
            true,
            self.view_size.to_i32_round(),
        );

        self.standalone_mut(idx)
            .tile
            .layers
            .floating_preset_width_idx = Some(preset_idx);

        self.interactive_resize_end(Some(&id));
    }

    pub fn start_open_animation(&mut self, id: &W::Id) -> bool {
        let Some(idx) = self.idx_of(id) else {
            return false;
        };

        self.standalone_mut(idx).tile.start_open_animation();
        true
    }

    pub fn toggle_window_height(&mut self, id: Option<&W::Id>, forwards: bool) {
        let Some(id) = id.or(self.active_window_id.as_ref()).cloned() else {
            return;
        };
        let Some(idx) = self.idx_of(&id) else {
            return;
        };

        let available_size = self.working_area.size.h;

        let len = self.options.layout.preset_window_heights.len();
        let tile = &self.standalone(idx).tile;
        let preset_idx = if let Some(idx) = tile.layers.floating_preset_height_idx {
            (idx + if forwards { 1 } else { len - 1 }) % len
        } else {
            let current_window = tile.window_expected_or_current_size().h;
            let current_tile = tile.tile_expected_or_current_size().h;

            let mut it = self
                .options
                .layout
                .preset_window_heights
                .iter()
                .map(|preset| resolve_preset_size(*preset, available_size));

            if forwards {
                it.position(|resolved| {
                    match resolved {
                        // Some allowance for fractional scaling purposes.
                        ResolvedSize::Tile(resolved) => current_tile + 1. < resolved,
                        ResolvedSize::Window(resolved) => current_window + 1. < resolved,
                    }
                })
                .unwrap_or(0)
            } else {
                it.rposition(|resolved| {
                    match resolved {
                        // Some allowance for fractional scaling purposes.
                        ResolvedSize::Tile(resolved) => resolved + 1. < current_tile,
                        ResolvedSize::Window(resolved) => resolved + 1. < current_window,
                    }
                })
                .unwrap_or(len - 1)
            }
        };

        let preset = self.options.layout.preset_window_heights[preset_idx];
        self.set_window_height(
            Some(&id),
            SizeChange::from(preset),
            true,
            self.view_size.to_i32_round(),
        );

        self.standalone_mut(idx)
            .tile
            .layers
            .floating_preset_height_idx = Some(preset_idx);

        self.interactive_resize_end(Some(&id));
    }

    pub fn set_window_border(
        &mut self,
        id: &W::Id,
        style: swayward_ipc::command::BorderStyle,
        width: Option<u16>,
    ) -> bool {
        self.change_decorations_keeping_content(id, |tile| {
            tile.set_sway_border(style, width, true).is_ok()
        })
    }

    /// See [`Tile::use_client_decorations_from_map`]. A floating root keeps the content
    /// box it was centred on: sway marks the view CSD before `container_set_floating`
    /// centres it (sway/tree/view.c:904-911, sway/tree/container.c:955-968).
    pub fn use_client_decorations_from_map(&mut self, id: &W::Id) -> bool {
        self.change_decorations_keeping_content(id, |tile| {
            tile.use_client_decorations_from_map(true);
            true
        })
    }

    /// Runs `change` on the floating root `id` and moves the container so the content
    /// stays put, as sway keeps a floating view's content box and moves the container
    /// around it (`container_set_geometry_from_content`, sway/commands/border.c:94-96,
    /// sway/tree/container.c:1018-1039). Returns what `change` returned, or false
    /// when `id` is not a floating root.
    fn change_decorations_keeping_content(
        &mut self,
        id: &W::Id,
        change: impl FnOnce(&mut Tile<W>) -> bool,
    ) -> bool {
        let Some(index) = self.idx_of(id) else {
            return false;
        };
        let entry = self.standalone_mut(index);
        let content_before = entry.tile.window_loc();
        let changed = change(&mut entry.tile);
        if changed {
            entry.data.update(&entry.tile);
            if entry.tile.sizing_mode().is_normal() {
                let shift = entry.tile.window_loc() - content_before;
                let pos = entry.data.logical_pos - shift;
                entry.data.set_logical_pos(pos);
            }
        }
        changed
    }

    pub fn set_window_width(
        &mut self,
        id: Option<&W::Id>,
        change: SizeChange,
        animate: bool,
        automatic_maximum: Size<i32, Logical>,
    ) -> bool {
        self.set_window_dimension(id, Axis::Width, change, animate, automatic_maximum)
    }

    pub fn set_window_height(
        &mut self,
        id: Option<&W::Id>,
        change: SizeChange,
        animate: bool,
        automatic_maximum: Size<i32, Logical>,
    ) -> bool {
        self.set_window_dimension(id, Axis::Height, change, animate, automatic_maximum)
    }

    fn set_window_dimension(
        &mut self,
        id: Option<&W::Id>,
        axis: Axis,
        change: SizeChange,
        animate: bool,
        automatic_maximum: Size<i32, Logical>,
    ) -> bool {
        let Some(id) = id.or(self.active_window_id.as_ref()) else {
            return false;
        };
        match self.target_for_window(id) {
            Some(FloatingTarget::Standalone(index)) => {
                self.resize_standalone(index, axis, change, animate, automatic_maximum)
            }
            Some(target) => {
                // Resident group views are sized by their tree.
                let id = id.clone();
                let tree = &mut self.group_mut(target.root_index()).tree;
                match axis {
                    Axis::Width => tree.set_window_width(Some(&id), change),
                    Axis::Height => tree.set_window_height(Some(&id), change),
                }
            }
            None => false,
        }
    }

    fn resize_standalone(
        &mut self,
        index: usize,
        axis: Axis,
        change: SizeChange,
        animate: bool,
        automatic_maximum: Size<i32, Logical>,
    ) -> bool {
        let available = axis.get(self.working_area.size);
        let minimum = self.options.layout.floating_minimum_size;
        let maximum = self.options.layout.floating_maximum_size;
        let entry = self.standalone_mut(index);
        let tile = &mut entry.tile;
        match axis {
            Axis::Width => tile.layers.floating_preset_width_idx = None,
            Axis::Height => tile.layers.floating_preset_height_idx = None,
        }
        let win = tile.window();
        let current_window = axis.get(win.expected_size().unwrap_or_else(|| win.size()));
        let current_tile = axis.get(tile.tile_expected_or_current_size());

        const MAX_PX: f64 = 100000.;
        const MAX_F: f64 = 10000.;
        let value = match change {
            SizeChange::SetFixed(value) => f64::from(value),
            SizeChange::SetProportion(prop) => {
                axis.window_dimension(tile, available * (prop / 100.).clamp(0., MAX_F))
            }
            SizeChange::AdjustFixed(delta) => f64::from(current_window.saturating_add(delta)),
            SizeChange::AdjustProportion(delta) => {
                let prop = (current_tile / available + delta / 100.).clamp(0., MAX_F);
                axis.window_dimension(tile, available * prop)
            }
        };
        let value = value.round().clamp(1., MAX_PX) as i32;
        let win = tile.window_mut();
        let mut requested = win.expected_size().unwrap_or_default();
        axis.set(&mut requested, value);
        let size = constrain_floating_size(
            requested,
            minimum,
            maximum,
            automatic_maximum.to_f64(),
            win.min_size(),
            win.max_size(),
        );
        win.request_size_once(size, animate);

        let held = f64::from(axis.get(constrain_floating_size(
            Size::from((value, value)),
            minimum,
            maximum,
            automatic_maximum.to_f64(),
            Size::default(),
            Size::default(),
        )));
        match axis {
            Axis::Width => tile.resize_floating_content(Some(held), None),
            Axis::Height => tile.resize_floating_content(None, Some(held)),
        }
        entry.data.update(tile);
        current_window != axis.get(size)
    }

    pub fn set_window_outer_width(
        &mut self,
        id: &W::Id,
        change: SizeChange,
        automatic_maximum: Size<i32, Logical>,
    ) {
        self.set_window_outer_dimension(id, Axis::Width, change, automatic_maximum);
    }

    pub fn set_window_outer_height(
        &mut self,
        id: &W::Id,
        change: SizeChange,
        automatic_maximum: Size<i32, Logical>,
    ) {
        self.set_window_outer_dimension(id, Axis::Height, change, automatic_maximum);
    }

    fn set_window_outer_dimension(
        &mut self,
        id: &W::Id,
        axis: Axis,
        change: SizeChange,
        automatic_maximum: Size<i32, Logical>,
    ) {
        let Some(index) = self.idx_of(id) else { return };
        let tile = &self.standalone(index).tile;
        let to_window =
            |value| SizeChange::SetFixed(axis.window_dimension(tile, value).round() as i32);
        let change = match change {
            SizeChange::SetFixed(value) => to_window(f64::from(value)),
            SizeChange::SetProportion(value) => {
                to_window((axis.get(self.working_area.size) * value / 100.).trunc())
            }
            change => change,
        };
        let before = tile.tile_expected_or_current_size();
        self.resize_standalone(index, axis, change, true, automatic_maximum);
        self.recenter_after_resize_set(index, before);
    }

    /// Sway's `resize set` on a floating view moves the container by half the growth, so
    /// the box keeps its centre (`con->pending.x -= grow_width / 2`, integer division,
    /// sway/commands/resize.c:360-362 and :381-383).
    fn recenter_after_resize_set(&mut self, idx: usize, before: Size<f64, Logical>) {
        let entry = self.standalone_mut(idx);
        if !entry.tile.sizing_mode().is_normal() {
            return;
        }
        let after = entry.tile.tile_expected_or_current_size();
        let shift = Point::from((
            ((after.w - before.w).trunc() / 2.).trunc(),
            ((after.h - before.h).trunc() / 2.).trunc(),
        ));
        if shift != Point::from((0., 0.)) {
            // Animate the recentre: a bare set_logical_pos jumps the old-size
            // content to the new spot before the client commits the new size.
            let pos = entry.data.logical_pos - shift;
            self.move_and_animate(idx, pos);
        }
    }

    /// `resize set` on a view inside a floating group resizes it as a tiled
    /// child of the group, converting ppt against the group's splits
    /// (`resize_set_tiled`, sway/commands/resize.c:286-336, reached because
    /// `container_is_floating` is false for the child, resize.c:523).
    /// Returns false when `window` is not inside a group.
    pub fn set_tree_window_size_sway(
        &mut self,
        window: &W::Id,
        width: Option<SizeChange>,
        height: Option<SizeChange>,
    ) -> bool {
        let Some((idx, _)) = self.tree_entry_for_window(window) else {
            return false;
        };
        self.group_mut(idx)
            .tree
            .set_window_size_sway(window, width, height);
        true
    }

    pub fn resize_window_edge(
        &mut self,
        id: Option<&W::Id>,
        edge: ResizeEdge,
        change: SizeChange,
    ) -> bool {
        let Some(id) = id.or(self.active_window_id.as_ref()).cloned() else {
            return false;
        };
        // A floating group's child is not itself floating, so sway resizes it
        // inside the group like a tiled child (`container_is_floating`,
        // sway/commands/resize.c:523-550).
        if let Some((idx, _)) = self.tree_entry_for_window(&id) {
            let entry = self.group_mut(idx);
            return entry.tree.resize_window_edge(Some(&id), edge, change);
        }
        let Some(idx) = self.idx_of(&id) else {
            return false;
        };
        let old_size = self.standalone(idx).tile.tile_expected_or_current_size();
        let axis = if edge.intersects(ResizeEdge::LEFT_RIGHT) {
            Axis::Width
        } else {
            Axis::Height
        };
        self.resize_standalone(idx, axis, change, true, self.view_size.to_i32_round());
        let new_size = self.standalone(idx).tile.tile_expected_or_current_size();
        if old_size == new_size {
            return false;
        }
        let mut offset = Point::from((0., 0.));
        if edge.contains(ResizeEdge::LEFT) {
            offset.x = old_size.w - new_size.w;
        }
        if edge.contains(ResizeEdge::TOP) {
            offset.y = old_size.h - new_size.h;
        }
        let pos = self.standalone(idx).data.logical_pos + offset;
        self.standalone_mut(idx).data.set_logical_pos(pos);
        true
    }

    fn focus_directional(
        &mut self,
        direction: Direction,
        distance: impl Fn(Point<f64, Logical>, Point<f64, Logical>) -> f64,
        wrap: bool,
    ) -> bool {
        let Some(target) = self.active_target() else {
            return false;
        };
        let center = match target {
            FloatingTarget::GroupChild { group, .. } => {
                let entry = self.group_mut(group);
                let moved = entry.tree.focus_direction(direction);
                self.active_window_id =
                    entry.tree.active_window().map(|window| window.id().clone());
                return moved;
            }
            FloatingTarget::GroupRoot(group) => self.group(group).center(),
            FloatingTarget::Standalone(index) => self.standalone(index).data.center(),
        };
        let candidates = || {
            self.stacked_roots().filter_map(|(index, root)| {
                if index == target.root_index() {
                    return None;
                }
                let (id, other, group) = match root {
                    FloatingRoot::Window(entry) => {
                        (entry.tile.window().id(), entry.data.center(), false)
                    }
                    FloatingRoot::Group(entry) => {
                        (entry.tree.active_window()?.id(), entry.center(), true)
                    }
                };
                Some((id, distance(center, other), group))
            })
        };
        // Break equal distances in favor of standalone windows, as before the stacks merged.
        let compare = |a: &(&W::Id, f64, bool), b: &(&W::Id, f64, bool)| {
            a.1.total_cmp(&b.1).then(a.2.cmp(&b.2))
        };
        // Without wrap sway skips only negative distances (sway/commands/focus.c:243-258).
        let nearest = if wrap {
            candidates()
                .filter(|(_, dist, _)| *dist > 0.)
                .min_by(compare)
                .or_else(|| {
                    candidates()
                        .filter(|(_, dist, _)| *dist <= 0.)
                        .min_by(compare)
                })
        } else {
            candidates()
                .filter(|(_, dist, _)| *dist >= 0.)
                .min_by(compare)
        };
        let Some((id, _, _)) = nearest else {
            return false;
        };
        let id = id.clone();
        self.activate_window(&id)
    }

    /// A floating root takes its axis from the workspace layout; a group child
    /// uses its split's layout (sway/commands/focus.c:17-58).
    pub fn focus_next_or_prev(&mut self, next: bool, workspace_layout: TreeLayout) -> bool {
        if let Some(FloatingTarget::GroupChild { group, .. }) = self.active_target() {
            let entry = self.group_mut(group);
            let moved = entry.tree.focus_next_or_prev(next);
            self.active_window_id = entry.tree.active_window().map(|window| window.id().clone());
            return moved;
        }
        // Sway moves among floaters without wrapping (sway/commands/focus.c:458-460).
        let direction = match (next, workspace_layout) {
            (false, TreeLayout::SplitH | TreeLayout::Tabbed) => Direction::Left,
            (true, TreeLayout::SplitH | TreeLayout::Tabbed) => Direction::Right,
            (false, TreeLayout::SplitV | TreeLayout::Stacked) => Direction::Up,
            (true, TreeLayout::SplitV | TreeLayout::Stacked) => Direction::Down,
        };
        self.focus_direction_without_wrap(direction)
    }

    pub fn focus_left(&mut self) -> bool {
        self.focus_directional(Direction::Left, |focus, other| focus.x - other.x, true)
    }

    /// Sway's `node_get_in_direction_floating`: the nearest floater that way, never a wrap
    /// (sway/commands/focus.c:226-258).
    pub fn focus_direction_without_wrap(&mut self, direction: Direction) -> bool {
        match direction {
            Direction::Left => {
                self.focus_directional(direction, |focus, other| focus.x - other.x, false)
            }
            Direction::Right => {
                self.focus_directional(direction, |focus, other| other.x - focus.x, false)
            }
            Direction::Up => {
                self.focus_directional(direction, |focus, other| focus.y - other.y, false)
            }
            Direction::Down => {
                self.focus_directional(direction, |focus, other| other.y - focus.y, false)
            }
        }
    }

    pub fn focus_right(&mut self) -> bool {
        self.focus_directional(Direction::Right, |focus, other| other.x - focus.x, true)
    }

    pub fn focus_up(&mut self) -> bool {
        self.focus_directional(Direction::Up, |focus, other| focus.y - other.y, true)
    }

    pub fn focus_down(&mut self) -> bool {
        self.focus_directional(Direction::Down, |focus, other| other.y - focus.y, true)
    }

    pub fn focus_leftmost(&mut self) {
        let result = self
            .tiles_with_offsets()
            .min_by(|(_, pos_a), (_, pos_b)| f64::total_cmp(&pos_a.x, &pos_b.x));
        if let Some((tile, _)) = result {
            let id = tile.window().id().clone();
            self.activate_window(&id);
        }
    }

    pub fn focus_rightmost(&mut self) {
        let result = self
            .tiles_with_offsets()
            .max_by(|(_, pos_a), (_, pos_b)| f64::total_cmp(&pos_a.x, &pos_b.x));
        if let Some((tile, _)) = result {
            let id = tile.window().id().clone();
            self.activate_window(&id);
        }
    }

    pub fn focus_topmost(&mut self) {
        let result = self
            .tiles_with_offsets()
            .min_by(|(_, pos_a), (_, pos_b)| f64::total_cmp(&pos_a.y, &pos_b.y));
        if let Some((tile, _)) = result {
            let id = tile.window().id().clone();
            self.activate_window(&id);
        }
    }

    pub fn focus_bottommost(&mut self) {
        let result = self
            .tiles_with_offsets()
            .max_by(|(_, pos_a), (_, pos_b)| f64::total_cmp(&pos_a.y, &pos_b.y));
        if let Some((tile, _)) = result {
            let id = tile.window().id().clone();
            self.activate_window(&id);
        }
    }

    fn move_to(&mut self, idx: usize, new_pos: Point<f64, Logical>, animate: bool) {
        if animate {
            self.move_and_animate(idx, new_pos);
        } else {
            self.standalone_mut(idx).data.set_logical_pos(new_pos);
        }

        self.interactive_resize_end(None);
    }

    fn move_by(&mut self, amount: Point<f64, Logical>) {
        let Some(active_id) = &self.active_window_id else {
            return;
        };
        if let Some((idx, _)) = self.tree_entry_for_window(active_id) {
            let entry = self.group_mut(idx);
            entry.translate(entry.rect.loc + amount);
            return;
        }
        let idx = self.idx_of(active_id).unwrap();

        let new_pos = self.standalone(idx).data.logical_pos + amount;
        self.move_to(idx, new_pos, true)
    }

    pub fn move_left(&mut self) {
        self.move_by(Point::from((-DIRECTIONAL_MOVE_PX, 0.)));
    }

    pub fn move_right(&mut self) {
        self.move_by(Point::from((DIRECTIONAL_MOVE_PX, 0.)));
    }

    pub fn move_up(&mut self) {
        self.move_by(Point::from((0., -DIRECTIONAL_MOVE_PX)));
    }

    pub fn move_down(&mut self) {
        self.move_by(Point::from((0., DIRECTIONAL_MOVE_PX)));
    }

    pub fn move_window(
        &mut self,
        id: Option<&W::Id>,
        x: PositionChange,
        y: PositionChange,
        animate: bool,
    ) {
        let Some(id) = id.or(self.active_window_id.as_ref()) else {
            return;
        };
        if let Some((idx, _)) = self.tree_entry_for_window(id) {
            let area = self.working_area;
            let entry = self.group_mut(idx);
            let pos = Point::from((
                apply_position_change(entry.rect.loc.x, x, area.size.w, area.loc.x),
                apply_position_change(entry.rect.loc.y, y, area.size.h, area.loc.y),
            ));
            entry.translate(pos);
            return;
        }
        let idx = self.idx_of(id).unwrap();

        let mut pos = self.standalone(idx).data.logical_pos;

        let available_width = self.working_area.size.w;
        let available_height = self.working_area.size.h;
        let working_area_loc = self.working_area.loc;

        pos.x = apply_position_change(pos.x, x, available_width, working_area_loc.x);
        pos.y = apply_position_change(pos.y, y, available_height, working_area_loc.y);

        self.move_to(idx, pos, animate);
    }

    pub fn center_window(&mut self, id: Option<&W::Id>) {
        let Some(id) = id.or(self.active_window_id.as_ref()).cloned() else {
            return;
        };
        if let Some((idx, _)) = self.tree_entry_for_window(&id) {
            let area = self.working_area;
            let entry = self.group_mut(idx);
            entry.translate(center_preferring_top_left_in_area(area, entry.rect.size));
            return;
        }
        let Some(idx) = self.idx_of(&id) else {
            return;
        };

        let new_pos =
            center_preferring_top_left_in_area(self.working_area, self.standalone(idx).data.size);
        self.move_to(idx, new_pos, true);
    }

    pub fn update_window(&mut self, id: &W::Id, serial: Option<Serial>) -> bool {
        if let Some((idx, _)) = self.tree_entry_for_window(id) {
            let entry = self.group_mut(idx);
            return entry.tree.update_window(id, serial);
        }
        let Some(tile_idx) = self.idx_of(id) else {
            return false;
        };

        let entry = self.standalone_mut(tile_idx);
        let tile = &mut entry.tile;
        let data = &mut entry.data;

        let resize = tile.window_mut().interactive_resize_data();

        // Do this before calling update_window() so it can get up-to-date info.
        if let Some(serial) = serial {
            tile.window_mut().on_commit(serial);
        }

        let prev_size = data.size;

        tile.update_window();
        data.update(tile);

        // When resizing by top/left edge, update the position accordingly.
        if let Some(resize) = resize {
            let mut offset = Point::from((0., 0.));
            if resize.edges.contains(ResizeEdge::LEFT) {
                offset.x += prev_size.w - data.size.w;
            }
            if resize.edges.contains(ResizeEdge::TOP) {
                offset.y += prev_size.h - data.size.h;
            }
            data.set_logical_pos(data.logical_pos + offset);
        }

        true
    }
}

impl<W: LayoutElement> FloatingLayout<W> {
    /// Moves floating root `moved` directly above `anchor` in the stacking
    /// order. Sway inserts a container moved onto a floating view into
    /// `workspace->floating` right after the view (`container_add_sibling`,
    /// sway/tree/container.c:1410-1423), and that list is the stacking order.
    pub fn restack_above(&mut self, moved: &StackSlot<W::Id>, anchor: &StackSlot<W::Id>) {
        if moved == anchor {
            return;
        }
        let Some((from, _)) = self
            .stacked_roots()
            .find(|(_, root)| root.matches_slot(moved))
        else {
            return;
        };
        let Some((to, _)) = self
            .stacked_roots()
            .find(|(_, root)| root.matches_slot(anchor))
        else {
            return;
        };
        let root = self.remove_root(from);
        self.insert_root(to - usize::from(from < to), root);

        // Preserve the IPC stamp sequence: restacking renumbers every live root bottom to top.
        self.next_stamp += self.roots.len() as u64;
        for (index, root) in self.roots.iter_mut().enumerate() {
            root.set_stamp(self.next_stamp - index as u64);
        }
    }
}
