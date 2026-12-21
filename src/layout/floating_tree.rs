use std::cmp::max;
use std::rc::Rc;

use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Logical, Point, Rectangle, Scale, Serial, Size};
use swayward_config::utils::MergeWith as _;
use swayward_config::{PresetSize, RelativeTo};
use swayward_ipc::{PositionChange, SizeChange, WindowLayout};

use super::closing_window::{ClosingWindow, ClosingWindowRenderElement};
use super::tile::{Tile, TileRenderElement, TileRenderSnapshot};
use super::tiling_tree::{
    output_box_size, DetachedSubtree, Direction, NodeId, TilingTree, TilingTreeRenderElement,
};
use super::titlebar::{self, Titlebar, TitlebarSlot, TitlebarState};
use super::workspace::{InteractiveResize, ResolvedSize};
use super::{
    ConfigureIntent, InteractiveResizeData, LayoutElement, Options, RemovedTile, SizeFrac,
};
use crate::animation::{Animation, Clock};
use crate::layout::RenderLayer;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::xray::XrayPos;
use crate::render_helpers::RenderCtx;
use crate::swayward_render_elements;
use crate::utils::transaction::TransactionBlocker;
use crate::utils::{
    center_preferring_top_left_in_area, clamp_preferring_top_left_in_area, ensure_min_max_size,
    ensure_min_max_size_maybe_zero, ResizeEdge,
};
use crate::window::ResolvedWindowRules;

/// By how many logical pixels the directional move commands move floating windows.
pub const DIRECTIONAL_MOVE_PX: f64 = 50.;

fn remap_rect_center(
    rect: Rectangle<f64, Logical>,
    old_area: Rectangle<f64, Logical>,
    new_area: Rectangle<f64, Logical>,
) -> Rectangle<f64, Logical> {
    if old_area.size.w <= 0. || old_area.size.h <= 0. {
        return Rectangle::new(
            new_area.loc + (new_area.size.to_point() - rect.size.to_point()).downscale(2.),
            rect.size,
        );
    }
    let old_center = rect.loc + rect.size.downscale(2.);
    let relative = old_center - old_area.loc;
    let new_center = Point::from((
        new_area.loc.x + relative.x * new_area.size.w / old_area.size.w,
        new_area.loc.y + relative.y * new_area.size.h / old_area.size.h,
    ));
    Rectangle::new(new_center - rect.size.downscale(2.), rect.size)
}

/// A tile leaving the floating layer, remembering its floating size and the
/// working area its stored position is relative to.
fn removed_floating_tile<W: LayoutElement>(
    mut tile: Tile<W>,
    working_area: Rectangle<f64, Logical>,
) -> RemovedTile<W> {
    if let Some(size) = tile.window().expected_size() {
        tile.floating_window_size = Some(size);
    }
    RemovedTile {
        tile,
        is_floating: true,
        floating_working_area: Some(working_area),
    }
}

pub(super) fn apply_position_change(
    current: f64,
    change: PositionChange,
    available: f64,
    origin: f64,
) -> f64 {
    const MAX_PROPORTION: f64 = 10000.;

    match change {
        PositionChange::SetFixed(value) => value + origin,
        PositionChange::AdjustFixed(delta) => current + delta,
        PositionChange::SetProportion(proportion) if proportion.is_finite() => {
            available * (proportion / 100.).clamp(0., MAX_PROPORTION) + origin
        }
        PositionChange::AdjustProportion(delta) if delta.is_finite() => {
            let current_proportion = (current - origin) / available.max(1.);
            available * (current_proportion + delta / 100.).clamp(0., MAX_PROPORTION) + origin
        }
        PositionChange::SetProportion(_) | PositionChange::AdjustProportion(_) => current,
    }
}

/// The floating layer: single-window roots and nested container roots.
#[derive(Debug)]
pub struct FloatingLayout<W: LayoutElement> {
    /// Single-window root entries in top-to-bottom order.
    entries: Vec<FloatingEntry<W>>,

    /// Nested container roots, created by `floating enable` on a container.
    tree_entries: Vec<FloatingTreeEntry<W>>,

    /// Source of [`FloatingEntry::stamp`] and [`FloatingTreeEntry::stamp`].
    ///
    /// Sway keeps one list of floating containers whichever kind they are
    /// (`workspace->floating`): a new one is appended and a raised one moves
    /// to the end (sway/tree/workspace.c:961-971, container.c:1625-1637). Each
    /// root records when it last reached the top, and [`Self::stacking`]
    /// merges the two vectors by it, so a single window and a group stack
    /// against each other while each vector keeps its own order.
    next_stamp: u64,

    /// Id of the active window.
    ///
    /// The active window is not necessarily the topmost window. Focus-follows-mouse should
    /// activate a window, but not bring it to the top, because that's very annoying.
    ///
    /// Removing the active window hands activation to another floating window, so this is
    /// `Some()` while `entries` or `tree_entries` holds a window.
    active_window_id: Option<W::Id>,

    /// Ongoing interactive resize.
    interactive_resize: Option<InteractiveResize<W>>,

    /// Ongoing pointer resize of a floating group root.
    tree_resize: Option<TreeResize<W>>,

    /// Windows in the closing animation, each with the front-to-back index in `entries` it
    /// closed at. Sway keeps a destroying view's saved buffer in its own scene tree, so the
    /// closing window stays in its stack slot (`view_save_buffer`, sway/tree/view.c:1268-1287,
    /// called from sway/desktop/transaction.c:843-846).
    closing_windows: Vec<(usize, ClosingWindow)>,

    /// View size for this space.
    view_size: Size<f64, Logical>,

    /// Working area for this space.
    working_area: Rectangle<f64, Logical>,

    /// Working area before gaps; its origin moving remaps floaters (see
    /// [`Self::update_config`]).
    output_area: Rectangle<f64, Logical>,

    /// Global location of the output last configured, if any.
    output_loc: Option<Point<f64, Logical>>,

    /// Scale of the output the space is on (and rounds its sizes to).
    scale: f64,

    /// The workspace tiling tree's arrange epoch last seen; see
    /// [`Self::sync_workspace_arrange`].
    seen_arrange_epoch: u64,

    /// Clock for driving animations.
    clock: Clock,

    /// Configurable properties of the layout.
    options: Rc<Options>,
}

swayward_render_elements! {
    FloatingLayoutRenderElement<R> => {
        Tile = TileRenderElement<R>,
        ClosingWindow = ClosingWindowRenderElement,
        Titlebar = crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement,
        Tree = TilingTreeRenderElement<R>,
    }
}

/// A floating root, as listed by [`FloatingLayout::stacking`].
#[derive(Debug, Clone, PartialEq)]
pub enum StackSlot<I> {
    Window(I),
    Tree(NodeId),
}

/// A single-window floating root.
#[derive(Debug)]
struct FloatingEntry<W: LayoutElement> {
    tile: Tile<W>,
    data: Data,
    /// When this root last reached the top; see [`FloatingLayout::next_stamp`].
    stamp: u64,
    /// Lives with the entry, so raising a window keeps its titlebar buffer.
    /// Boxed so the cache keeps one address as the entry moves in the stack.
    titlebar: Box<TitlebarSlot>,
}

/// A nested container root resident in the floating layer.
#[derive(Debug)]
struct FloatingTreeEntry<W: LayoutElement> {
    /// When this root last reached the top; see [`FloatingLayout::next_stamp`].
    stamp: u64,
    tree: TilingTree<W>,
    root: NodeId,
    rect: Rectangle<f64, Logical>,
    pos: Point<f64, SizeFrac>,
    sticky: bool,
    /// Global position of the root when sway last arranged the children.
    ///
    /// arrange_workspace skips arrange_floating while the workspace has a
    /// fullscreen container (sway/sway/tree/arrange.c:310-321), and
    /// floating_fix_coordinates moves only the floater itself
    /// (sway/sway/tree/container.c:818-831). Until the next arrange, the
    /// children keep the global rects they had, which GET_TREE reports.
    ipc_anchor: Option<Point<f64, Logical>>,
    /// When focus last entered this group through a view that has since left it. Sway raises
    /// the group on the seat's focus stack whenever focus enters a descendant
    /// (`seat_set_raw_focus`, sway/input/seat.c), and it keeps that place after the view
    /// leaves.
    entered_by_departed: Option<std::time::Duration>,
}

/// A pointer resize of a floating group root, sway's `seatop_resize_floating_event`
/// (sway/input/seatop_resize_floating.c:12-19) on the toplevel ancestor.
#[derive(Debug)]
struct TreeResize<W: LayoutElement> {
    /// The view the drag started on.
    window: W::Id,
    root: NodeId,
    edges: ResizeEdge,
    /// The root's box when the drag started.
    original: Rectangle<f64, Logical>,
    /// The automatic floating maximum, the output layout box.
    automatic_maximum: Size<f64, Logical>,
}

/// A nested floating root detached for scratchpad or workspace transfer.
#[derive(Debug)]
pub struct RemovedFloatingTree<W: LayoutElement> {
    pub(super) tree: TilingTree<W>,
    root: NodeId,
    window_ids: Vec<W::Id>,
    rect: Rectangle<f64, Logical>,
    working_area: Rectangle<f64, Logical>,
    sticky: bool,
}

impl<W: LayoutElement> RemovedFloatingTree<W> {
    pub fn ipc_tree(&self) -> super::tiling_tree::IpcNode<W::Id> {
        self.tree.ipc_tree()
    }

    pub fn is_sticky(&self) -> bool {
        self.sticky
    }

    pub fn contains_window(&self, window: &W::Id) -> bool {
        self.window_ids.contains(window)
    }

    pub fn window_ids(&self) -> &[W::Id] {
        &self.window_ids
    }

    pub fn windows(&self) -> impl Iterator<Item = &W> {
        self.tree.windows().map(|(_, window)| window)
    }

    pub(super) fn remove_window(
        &mut self,
        window: &W::Id,
        transaction: crate::utils::transaction::Transaction,
    ) -> Option<RemovedTile<W>> {
        let tile = self.tree.remove_tile(window, transaction)?;
        self.window_ids.retain(|id| id != window);
        Some(removed_floating_tile(tile, self.working_area))
    }

    pub fn into_subtree(mut self) -> Option<DetachedSubtree<W>> {
        let root = self.tree.resident_root()?;
        self.tree.set_split_sticky(root, self.sticky);
        self.tree.detach_resident_root(root)
    }
}

/// Root geometry for a floating entry.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Data {
    /// Position relative to the working area.
    pos: Point<f64, SizeFrac>,

    /// Cached position in logical coordinates.
    ///
    /// Not rounded to physical pixels.
    logical_pos: Point<f64, Logical>,

    /// Cached actual size of the tile.
    size: Size<f64, Logical>,

    /// Output size used for off-screen allowances.
    view_size: Size<f64, Logical>,

    /// Working area used for conversions.
    working_area: Rectangle<f64, Logical>,
}

impl Data {
    pub fn new<W: LayoutElement>(
        view_size: Size<f64, Logical>,
        working_area: Rectangle<f64, Logical>,
        tile: &Tile<W>,
        logical_pos: Point<f64, Logical>,
    ) -> Self {
        let mut rv = Self {
            pos: Point::default(),
            logical_pos: Point::default(),
            size: Size::default(),
            view_size,
            working_area,
        };
        rv.update(tile);
        rv.set_logical_pos(logical_pos);
        rv
    }

    pub fn scale_by_working_area(
        area: Rectangle<f64, Logical>,
        pos: Point<f64, SizeFrac>,
    ) -> Point<f64, Logical> {
        let mut logical_pos = Point::from((pos.x, pos.y));
        logical_pos.x *= area.size.w;
        logical_pos.y *= area.size.h;
        logical_pos += area.loc;
        logical_pos
    }

    pub fn logical_to_size_frac_in_working_area(
        area: Rectangle<f64, Logical>,
        logical_pos: Point<f64, Logical>,
    ) -> Point<f64, SizeFrac> {
        let pos = logical_pos - area.loc;
        let mut pos = Point::from((pos.x, pos.y));
        pos.x /= f64::max(area.size.w, 1.0);
        pos.y /= f64::max(area.size.h, 1.0);
        pos
    }

    /// Moves to a new working area, keeping the window at `logical_pos`.
    pub fn update_config(
        &mut self,
        view_size: Size<f64, Logical>,
        working_area: Rectangle<f64, Logical>,
        logical_pos: Point<f64, Logical>,
    ) {
        self.view_size = view_size;
        self.working_area = working_area;
        self.set_logical_pos(logical_pos);
    }

    pub fn update<W: LayoutElement>(&mut self, tile: &Tile<W>) {
        let size = tile.tile_size();
        if self.size == size {
            return;
        }

        self.size = size;
    }

    /// Stores `logical_pos` exactly; `pos` is derived from it, never the reverse.
    ///
    /// Ordinary moves and drags in sway never clamp a floating window's position.
    /// `container_floating_move_to` translates to the requested coordinates with no
    /// bounds check (`sway/sway/tree/container.c:1113-1145`), and the drag seatop
    /// feeds it raw cursor coordinates (`sway/sway/input/seatop_move_floating.c:40`),
    /// so a window dragged off the screen edge stays there. Initial placement
    /// centers rather than clamps (`container_floating_resize_and_center`, :850-894;
    /// output remapping uses `floating_fix_coordinates`, :818-831).
    ///
    /// niri clamped here instead, keeping a Mutter-derived slice of every window
    /// on screen. That is the opposite rule, and it silently moved windows a sway
    /// client had positioned deliberately. Round-tripping through the working-area
    /// fraction also drifted by an ulp, so re-applying a position moved it.
    pub fn set_logical_pos(&mut self, logical_pos: Point<f64, Logical>) {
        self.pos = Self::logical_to_size_frac_in_working_area(self.working_area, logical_pos);
        self.logical_pos = logical_pos;
    }

    pub fn center(&self) -> Point<f64, Logical> {
        self.logical_pos + self.size.downscale(2.)
    }

    #[cfg(test)]
    fn verify_invariants(&self) {
        assert!(self.logical_pos.x.is_finite());
        assert!(self.logical_pos.y.is_finite());
        assert!(self.size.w.is_finite());
        assert!(self.size.h.is_finite());
        assert!(self.size.w >= 0.);
        assert!(self.size.h >= 0.);

        assert_eq!(
            self.pos,
            Self::logical_to_size_frac_in_working_area(self.working_area, self.logical_pos),
            "working-area fraction must be up to date"
        );
    }
}

/// Sway's floating size constraints, from `floating_minimum_size` and
/// `floating_maximum_size`: -1 means none, 0 automatic (75x50 minimum, the
/// output layout box as maximum) and N a fixed bound
/// (floating_calculate_constraints, sway/tree/container.c:779-816). An absent
/// maximum is infinite.
pub(super) fn floating_constraints(
    minimum: swayward_config::FloatingSize,
    maximum: swayward_config::FloatingSize,
    automatic_maximum: Size<f64, Logical>,
) -> (Size<f64, Logical>, Size<f64, Logical>) {
    let min = |value: i32, automatic: f64| match value {
        -1 => 0.,
        0 => automatic,
        value => f64::from(value),
    };
    let max = |value: i32, automatic: f64| match value {
        -1 => f64::INFINITY,
        0 => automatic,
        value => f64::from(value),
    };
    (
        Size::from((min(minimum.width, 75.), min(minimum.height, 50.))),
        Size::from((
            max(maximum.width, automatic_maximum.w),
            max(maximum.height, automatic_maximum.h),
        )),
    )
}

/// Sway's `resize_adjust_floating` on a box (sway/commands/resize.c:180-230): the size is
/// clamped to the floating `(min, max)` constraints, a width or height change keeps the
/// centre, and LEFT or TOP keeps the opposite edge. `None` when the clamp leaves nothing to
/// change ("Cannot resize any further").
pub(super) fn adjust_floating_box(
    mut rect: Rectangle<f64, Logical>,
    edge: Option<ResizeEdge>,
    horizontal: bool,
    amount: i32,
    (min, max): (Size<f64, Logical>, Size<f64, Logical>),
) -> Option<Rectangle<f64, Logical>> {
    let clamp_grow = |current: f64, min: f64, max: f64| {
        let grown = current + f64::from(amount);
        if grown < min {
            min - current
        } else if grown > max {
            max - current
        } else {
            f64::from(amount)
        }
    };
    let (grow_w, grow_h) = if horizontal {
        (clamp_grow(rect.size.w, min.w, max.w), 0.)
    } else {
        (0., clamp_grow(rect.size.h, min.h, max.h))
    };
    if grow_w == 0. && grow_h == 0. {
        return None;
    }
    match edge {
        None if horizontal => rect.loc.x -= (grow_w / 2.).trunc(),
        None => rect.loc.y -= (grow_h / 2.).trunc(),
        Some(edge) if edge.contains(ResizeEdge::LEFT) => rect.loc.x -= grow_w,
        Some(edge) if edge.contains(ResizeEdge::TOP) => rect.loc.y -= grow_h,
        Some(_) => {}
    }
    rect.size.w += grow_w;
    rect.size.h += grow_h;
    Some(rect)
}

fn constrain_floating_size(
    mut size: Size<i32, Logical>,
    minimum: swayward_config::FloatingSize,
    maximum: swayward_config::FloatingSize,
    automatic_maximum: Size<f64, Logical>,
    client_minimum: Size<i32, Logical>,
    client_maximum: Size<i32, Logical>,
) -> Size<i32, Logical> {
    let (minimum, maximum) = floating_constraints(minimum, maximum, automatic_maximum);
    // ensure_min_max_size reads a bound of 0 as none.
    let bound = |value: f64| {
        if value.is_finite() {
            value.round() as i32
        } else {
            0
        }
    };
    let minimum = Size::<i32, Logical>::from((bound(minimum.w), bound(minimum.h)));
    let maximum = Size::<i32, Logical>::from((bound(maximum.w), bound(maximum.h)));
    size.w = ensure_min_max_size(size.w, minimum.w, maximum.w);
    size.h = ensure_min_max_size(size.h, minimum.h, maximum.h);
    size.w = ensure_min_max_size(size.w, client_minimum.w, client_maximum.w);
    size.h = ensure_min_max_size(size.h, client_minimum.h, client_maximum.h);
    size
}

impl<W: LayoutElement> FloatingLayout<W> {
    pub fn new(
        view_size: Size<f64, Logical>,
        working_area: Rectangle<f64, Logical>,
        output_area: Rectangle<f64, Logical>,
        output_loc: Option<Point<f64, Logical>>,
        scale: f64,
        clock: Clock,
        options: Rc<Options>,
    ) -> Self {
        Self {
            entries: Vec::new(),
            tree_entries: Vec::new(),
            next_stamp: 0,
            active_window_id: None,
            interactive_resize: None,
            tree_resize: None,
            closing_windows: Vec::new(),
            view_size,
            working_area,
            output_area,
            output_loc,
            scale,
            seen_arrange_epoch: 0,
            clock,
            options,
        }
    }

    /// `output_area` is the working area before gaps, sway's workspace box
    /// before `workspace_add_gaps`, and `output_loc` the global location of
    /// the output, `None` while the workspace has none.
    ///
    /// Sway keeps a floater's absolute position when the output resizes or
    /// rescales. arrange_workspace moves floaters only when the workspace
    /// origin moves, and then keeps each center at the same fraction of the
    /// old gapped box within the new ungapped one (sway/sway/tree/arrange.c:277-304,
    /// floating_fix_coordinates in sway/sway/tree/container.c:818-831).
    pub fn update_config(
        &mut self,
        view_size: Size<f64, Logical>,
        working_area: Rectangle<f64, Logical>,
        output_area: Rectangle<f64, Logical>,
        output_loc: Option<Point<f64, Logical>>,
        scale: f64,
        options: Rc<Options>,
    ) {
        // Positions are output-local; sway compares global workspace origins.
        let remap = match (self.output_loc, output_loc) {
            (Some(old_loc), Some(new_loc))
                if old_loc + self.output_area.loc != new_loc + output_area.loc =>
            {
                Some((old_loc, new_loc))
            }
            _ => None,
        };
        let old_area = self.working_area;
        let place = |rect: Rectangle<f64, Logical>| match remap {
            Some((old_loc, new_loc)) => {
                let old_box = Rectangle::new(old_area.loc + old_loc, old_area.size);
                let new_box = Rectangle::new(output_area.loc + new_loc, output_area.size);
                let rect = Rectangle::new(rect.loc + old_loc, rect.size);
                remap_rect_center(rect, old_box, new_box).loc - new_loc
            }
            None => rect.loc,
        };
        for (tile, data) in self
            .entries
            .iter_mut()
            .map(|entry| (&mut entry.tile, &mut entry.data))
        {
            tile.update_config(view_size, scale, options.clone());
            data.update(tile);
            let pos = place(Rectangle::new(data.logical_pos, data.size));
            data.update_config(view_size, working_area, pos);
        }
        for entry in &mut self.tree_entries {
            entry.rect.loc = place(entry.rect);
            entry.pos = Data::logical_to_size_frac_in_working_area(working_area, entry.rect.loc);
            entry
                .tree
                .update_config(view_size, entry.rect, false, scale, options.clone());
        }

        self.view_size = view_size;
        self.working_area = working_area;
        self.output_area = output_area;
        if output_loc.is_some() {
            self.output_loc = output_loc;
        }
        self.scale = scale;
        self.options = options;
    }

    pub fn update_shaders(&mut self) {
        for entry in &mut self.entries {
            entry.tile.update_shaders();
        }
        for entry in &mut self.tree_entries {
            entry.tree.update_shaders();
        }
    }

    pub fn advance_animations(&mut self) {
        for entry in &mut self.entries {
            entry.tile.advance_animations();
        }
        for entry in &mut self.tree_entries {
            entry.tree.advance_animations();
        }

        self.closing_windows.retain_mut(|(_, closing)| {
            closing.advance_animations();
            closing.are_animations_ongoing()
        });
    }

    pub fn are_animations_ongoing(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.tile.are_animations_ongoing())
            || self
                .tree_entries
                .iter()
                .any(|entry| entry.tree.are_animations_ongoing())
            || !self.closing_windows.is_empty()
    }

    pub fn are_transitions_ongoing(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.tile.are_transitions_ongoing())
            || self
                .tree_entries
                .iter()
                .any(|entry| entry.tree.are_transitions_ongoing())
            || !self.closing_windows.is_empty()
    }

    pub fn update_render_elements(
        &mut self,
        is_active: bool,
        view_rect: Rectangle<f64, Logical>,
        layer: RenderLayer,
        workspace_focused: bool,
    ) {
        let active = self.active_window_id.clone();
        let active_root = self.active_tree_entry().map(|entry| entry.root);
        for entry in &mut self.tree_entries {
            entry.tree.set_all_focused(workspace_focused);
            let entry_active = is_active && (workspace_focused || Some(entry.root) == active_root);
            entry.tree.update_render_elements(entry_active, layer);
        }
        for (tile, offset) in self.tiles_with_offsets_mut() {
            // Skip tiles belonging to a different render layer.
            if layer.is_normal() == tile.is_moving_between_workspaces() {
                continue;
            }

            tile.set_border_edges(ResizeEdge::all());
            tile.set_border_visible(true);
            tile.set_decorated_box(
                super::tile::DecoratedCorners::ALL,
                tile.has_sway_titlebar(),
                false,
            );
            let id = tile.window().id();
            let is_active = is_active && (workspace_focused || Some(id) == active.as_ref());

            let mut tile_view_rect = view_rect;
            tile_view_rect.loc -= offset + tile.render_offset();
            tile.update_render_elements(is_active, tile_view_rect);
        }
    }

    pub fn tiles(&self) -> impl Iterator<Item = &Tile<W>> + '_ {
        self.entries.iter().map(|entry| &entry.tile).chain(
            self.tree_entries
                .iter()
                .flat_map(|entry| entry.tree.tiles()),
        )
    }

    pub fn tiles_mut(&mut self) -> impl Iterator<Item = &mut Tile<W>> + '_ {
        self.entries.iter_mut().map(|entry| &mut entry.tile).chain(
            self.tree_entries
                .iter_mut()
                .flat_map(|entry| entry.tree.tiles_mut()),
        )
    }

    /// Each single-window entry's window and the address of its titlebar
    /// cache, in stacking order.
    #[cfg(test)]
    pub(super) fn titlebar_slots(&self) -> Vec<(W::Id, *const TitlebarSlot)> {
        self.entries
            .iter()
            .map(|entry| (entry.tile.window().id().clone(), &raw const *entry.titlebar))
            .collect()
    }

    pub fn tiles_with_offsets(&self) -> impl Iterator<Item = (&Tile<W>, Point<f64, Logical>)> + '_ {
        self.entries
            .iter()
            .map(|entry| (&entry.tile, entry.data.logical_pos))
    }

    pub fn tiles_with_offsets_mut(
        &mut self,
    ) -> impl Iterator<Item = (&mut Tile<W>, Point<f64, Logical>)> + '_ {
        self.entries
            .iter_mut()
            .map(|entry| (&mut entry.tile, entry.data.logical_pos))
    }

    pub fn tiles_with_render_positions(
        &self,
    ) -> impl Iterator<Item = (&Tile<W>, Point<f64, Logical>)> {
        let scale = self.scale;
        self.tiles_with_offsets().map(move |(tile, offset)| {
            let pos = offset + tile.render_offset();
            // Round to physical pixels.
            let pos = pos.to_physical_precise_round(scale).to_logical(scale);
            (tile, pos)
        })
    }

    pub fn tiles_with_render_positions_mut(
        &mut self,
        round: bool,
    ) -> impl Iterator<Item = (&mut Tile<W>, Point<f64, Logical>)> {
        let scale = self.scale;
        self.tiles_with_offsets_mut().map(move |(tile, offset)| {
            let mut pos = offset + tile.render_offset();
            // Round to physical pixels.
            if round {
                pos = pos.to_physical_precise_round(scale).to_logical(scale);
            }
            (tile, pos)
        })
    }

    pub fn ipc_decoration_rect(
        &self,
        tile: &Tile<W>,
        layout: &WindowLayout,
    ) -> Option<Rectangle<f64, Logical>> {
        let pos = layout.tile_pos_in_workspace_view?.into();
        self.titlebar_rect(tile, pos, layout.tile_size.0)
    }

    fn titlebar_rect(
        &self,
        tile: &Tile<W>,
        tile_pos: Point<f64, Logical>,
        width: f64,
    ) -> Option<Rectangle<f64, Logical>> {
        if !tile.has_sway_titlebar() {
            return None;
        }
        let height = titlebar::height(self.scale, &self.options.layout.titlebar);
        Some(Rectangle::new(
            Point::from((tile_pos.x, tile_pos.y)),
            Size::from((width, height)),
        ))
    }

    pub fn tiles_with_ipc_layouts(&self) -> impl Iterator<Item = (&Tile<W>, WindowLayout)> {
        let scale = self.scale;
        self.tiles_with_offsets().map(move |(tile, offset)| {
            // Do not include animated render offset here to avoid IPC spam.
            let pos = offset;
            // Round to physical pixels.
            let pos = pos.to_physical_precise_round(scale).to_logical(scale);

            let layout = WindowLayout {
                tile_size: tile.tile_expected_or_current_size().into(),
                window_size: tile.window().ipc_size().into(),
                tile_pos_in_workspace_view: Some(pos.into()),
                ..tile.ipc_layout_template()
            };
            (tile, layout)
        })
    }

    pub fn new_window_toplevel_bounds(&self, rules: &ResolvedWindowRules) -> Size<i32, Logical> {
        let border_config = self.options.layout.border.merged_with(&rules.border);
        compute_toplevel_bounds(border_config, self.working_area.size)
    }

    /// Returns the geometry of the active window relative to and clamped to the working area.
    ///
    /// During animations, assumes the final tile position.
    pub fn active_window_visual_rectangle(&self) -> Option<Rectangle<f64, Logical>> {
        let active_id = self.active_window_id.as_ref()?;
        if let Some(rect) = self
            .active_tree_entry()
            .and_then(|entry| entry.tree.active_window_visual_rectangle())
        {
            return Some(rect);
        }
        let (tile, offset) = self
            .tiles_with_offsets()
            .find(|(tile, _)| tile.window().id() == active_id)?;

        let window_pos = offset + tile.window_loc();
        let window_size = tile.window_size();
        let window_rect = Rectangle::new(window_pos, window_size);

        self.working_area.intersection(window_rect)
    }

    pub fn window_under(&self, pos: Point<f64, Logical>) -> Option<(&W, super::HitType)> {
        let positions = self.tiles_with_render_positions().collect::<Vec<_>>();
        for slot in self.stacking() {
            let (tile, tile_pos) = match slot {
                StackSlot::Tree(root) => {
                    let hit = self
                        .tree_entries
                        .iter()
                        .find(|entry| entry.root == root)
                        .and_then(|entry| entry.tree.window_under(pos));
                    if hit.is_some() {
                        return hit;
                    }
                    continue;
                }
                StackSlot::Window(window) => {
                    let Some(&(tile, tile_pos)) = positions
                        .iter()
                        .find(|(tile, _)| tile.window().id() == &window)
                    else {
                        continue;
                    };
                    (tile, tile_pos)
                }
            };
            if self
                .titlebar_rect(tile, tile_pos, tile.animated_tile_size().w)
                .is_some_and(|rect| rect.contains(pos))
            {
                return Some((
                    tile.window(),
                    super::HitType::Activate {
                        is_tab_indicator: true,
                    },
                ));
            }
            if let Some(hit) = super::HitType::hit_tile(tile, tile_pos, pos) {
                return Some(hit);
            }
        }
        None
    }

    pub fn popup_target_rect(&self, id: &W::Id) -> Option<Rectangle<f64, Logical>> {
        if let Some(rect) = self
            .tree_entries
            .iter()
            .find_map(|entry| entry.tree.popup_target_rect(id))
        {
            return Some(rect);
        }
        for (tile, pos) in self.tiles_with_offsets() {
            if tile.window().id() == id {
                // The output box, as for tiled windows (sway/desktop/xdg_shell.c:44-66), so
                // the popup may cover a bar.
                let mut target = Rectangle::from_size(output_box_size(self.view_size));
                target.loc -= pos;
                target.loc -= tile.window_loc();

                return Some(target);
            }
        }
        None
    }

    fn idx_of(&self, id: &W::Id) -> Option<usize> {
        self.entries
            .iter()
            .map(|entry| &entry.tile)
            .position(|tile| tile.window().id() == id)
    }

    fn contains(&self, id: &W::Id) -> bool {
        self.has_window(id)
    }

    /// The index of the nested tree holding `window`, and the window's leaf node there.
    fn tree_entry_for_window(&self, window: &W::Id) -> Option<(usize, NodeId)> {
        self.tree_entries
            .iter()
            .enumerate()
            .find_map(|(idx, entry)| entry.tree.node_for_window(window).map(|node| (idx, node)))
    }

    fn tree_entry_with_window(&self, window: &W::Id) -> Option<&FloatingTreeEntry<W>> {
        let (idx, _) = self.tree_entry_for_window(window)?;
        self.tree_entries.get(idx)
    }

    fn tree_entry_with_window_mut(&mut self, window: &W::Id) -> Option<&mut FloatingTreeEntry<W>> {
        let (idx, _) = self.tree_entry_for_window(window)?;
        self.tree_entries.get_mut(idx)
    }

    /// The nested tree holding the active window.
    fn active_tree_entry(&self) -> Option<&FloatingTreeEntry<W>> {
        self.tree_entry_with_window(self.active_window_id.as_ref()?)
    }

    fn active_tree_entry_mut(&mut self) -> Option<&mut FloatingTreeEntry<W>> {
        let (idx, _) = self.tree_entry_for_window(self.active_window_id.as_ref()?)?;
        self.tree_entries.get_mut(idx)
    }

    /// Pick the next floating focus when the active entry disappears.
    ///
    /// Sway asks the seat focus stack for the inactive container
    /// (`seat_get_focus_inactive`, sway/sway/input/seat.c). Swayward stores
    /// recursive floating roots and standalone windows separately; use one
    /// fallback order everywhere so removal API choice cannot change focus.
    fn fallback_active_window(&self) -> Option<W::Id> {
        self.entries
            .first()
            .map(|entry| entry.tile.window().id().clone())
            .or_else(|| {
                self.tree_entries
                    .iter()
                    .find_map(|entry| entry.tree.active_window().map(|window| window.id().clone()))
            })
    }

    pub fn active_window(&self) -> Option<&W> {
        let id = self.active_window_id.as_ref()?;
        self.entries
            .iter()
            .map(|entry| &entry.tile)
            .find(|tile| tile.window().id() == id)
            .map(Tile::window)
            .or_else(|| {
                self.tree_entries
                    .iter()
                    .find_map(|entry| entry.tree.windows().find(|(_, window)| window.id() == id))
                    .map(|(_, window)| window)
            })
    }

    pub fn active_window_mut(&mut self) -> Option<&mut W> {
        let id = self.active_window_id.as_ref()?;
        if let Some(tile) = self
            .entries
            .iter_mut()
            .map(|entry| &mut entry.tile)
            .find(|tile| tile.window().id() == id)
        {
            return Some(tile.window_mut());
        }
        self.tree_entries.iter_mut().find_map(|entry| {
            entry
                .tree
                .tiles_mut()
                .find(|tile| tile.window().id() == id)
                .map(Tile::window_mut)
        })
    }

    pub fn has_window(&self, id: &W::Id) -> bool {
        self.entries
            .iter()
            .map(|entry| &entry.tile)
            .any(|tile| tile.window().id() == id)
            || self.tree_entry_for_window(id).is_some()
    }

    pub fn window_is_floating_root(&self, id: &W::Id) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.tile.window().id() == id)
    }

    pub fn window_is_tree_root(&self, window: &W::Id) -> bool {
        self.tree_entry_for_window(window)
            .is_some_and(|(idx, node)| self.tree_entries[idx].root == node)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.tree_entries.is_empty()
    }

    /// Apply a split command to the active floating container. Sway wraps a
    /// standalone floating view in a new split container (`container_split`,
    /// sway/tree/container.c:1565-1620), so a lone leaf is promoted into a
    /// resident floating tree with its geometry kept.
    pub fn split_active(&mut self, layout: super::tiling_tree::Layout) {
        self.interactive_resize = None;
        let Some(active) = self.active_window_id.clone() else {
            return;
        };
        if let Some((idx, _)) = self.tree_entry_for_window(&active) {
            if let Some(entry) = self.tree_entries.get_mut(idx) {
                entry.tree.split_focused(layout);
                // Splitting the group root wraps it in a new floating container that takes
                // its place, and its sticky flag stays on the now-tiled child
                // (`container_split`, sway/tree/container.c:1542-1552).
                if let Some(root) = entry
                    .tree
                    .resident_root()
                    .filter(|root| *root != entry.root)
                {
                    let old_root = std::mem::replace(&mut entry.root, root);
                    entry.tree.set_split_sticky(old_root, entry.sticky);
                    entry.sticky = false;
                }
            }
            return;
        }
        self.split_standalone(&active, layout);
    }

    /// `container_split` on a named container in a floating group, as a criteria
    /// command runs it (`do_split`, sway/commands/split.c:12-33). With `toggle` the
    /// layout comes from the parent (`cmd_split`, sway/commands/split.c:64-71); a group
    /// root's parent layout is the workspace's, which the caller passes as `layout`.
    pub fn split_tree_node(
        &mut self,
        node: NodeId,
        layout: super::tiling_tree::Layout,
        toggle: bool,
    ) -> bool {
        self.interactive_resize = None;
        let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.tree.contains(node))
        else {
            return false;
        };
        if toggle && node != entry.root {
            entry.tree.toggle_split(node);
        } else {
            entry.tree.split(node, layout);
        }
        if let Some(root) = entry
            .tree
            .resident_root()
            .filter(|root| *root != entry.root)
        {
            let old_root = std::mem::replace(&mut entry.root, root);
            entry.tree.set_split_sticky(old_root, entry.sticky);
            entry.sticky = false;
        }
        true
    }

    /// `split none` on `node`, a container below a floating group's root. Sway's
    /// `container_flatten` replaces each singleton ancestor with `node`, up to and including
    /// the floating root (sway/commands/split.c:35-50, sway/tree/container.c:526-538,1471-1491):
    /// a split that takes the root's place becomes the group's root, and a view becomes a
    /// standalone floater in the root's stack slot and box. `None` when sway refuses, because
    /// `node` is a floating root or has siblings.
    pub fn flatten_tree_node(&mut self, node: NodeId) -> Option<Vec<(NodeId, NodeId)>> {
        let idx = self
            .tree_entries
            .iter()
            .position(|entry| entry.tree.contains(node))?;
        let entry = self.tree_entries.get_mut(idx)?;
        if node == entry.root {
            return None;
        }
        // A fullscreen view that would become a standalone floater moves into swayward's
        // parked fullscreen slot, which this path does not model; refuse rather than drop
        // the mode.
        if entry.tree.fullscreen_node().is_some()
            && !entry.tree.is_split(node)
            && entry.tree.windows().nth(1).is_none()
        {
            return None;
        }
        self.interactive_resize = None;
        let remapped = entry.tree.flatten_ancestors(node)?;
        let Some(root) = entry.tree.resident_root() else {
            return Some(remapped);
        };
        if root == entry.root {
            return Some(remapped);
        }
        if entry.tree.is_split(root) {
            entry.sticky = entry.tree.is_split_sticky(root);
            entry.root = root;
            return Some(remapped);
        }
        let entry = self.tree_entries.remove(idx);
        let mut tree = entry.tree;
        let Some(mut tile) = tree.remove_tile_node(root) else {
            return Some(remapped);
        };
        tile.set_sway_csd_floating(true);
        tile.set_border_edges(ResizeEdge::all());
        tile.set_decorated_box(
            super::tile::DecoratedCorners::ALL,
            tile.has_sway_titlebar(),
            false,
        );
        let data = Data::new(self.view_size, self.working_area, &tile, entry.rect.loc);
        let index = self
            .entries
            .iter()
            .position(|other| other.stamp < entry.stamp)
            .unwrap_or(self.entries.len());
        self.insert_entry(
            index,
            FloatingEntry {
                tile,
                data,
                stamp: entry.stamp,
                titlebar: Box::default(),
            },
        );
        Some(remapped)
    }

    /// [`Self::flatten_tree_node`] on the focused container of the active group.
    pub fn flatten_focused_tree_node(&mut self) -> Option<Vec<(NodeId, NodeId)>> {
        let focus = self.active_tree_entry()?.tree.focus()?;
        self.flatten_tree_node(focus)
    }

    /// `container_split` on `id`, a view in the floating layer: a group child or root
    /// splits inside its group, a standalone view becomes a new group.
    pub fn split_window(
        &mut self,
        id: &W::Id,
        layout: super::tiling_tree::Layout,
        toggle: bool,
    ) -> bool {
        if let Some((_, node)) = self.tree_entry_for_window(id) {
            return self.split_tree_node(node, layout, toggle);
        }
        self.interactive_resize = None;
        self.split_standalone(id, layout)
    }

    fn split_standalone(&mut self, id: &W::Id, layout: super::tiling_tree::Layout) -> bool {
        let Some(index) = self.idx_of(id) else {
            return false;
        };
        let previous_active = self.active_window_id.clone();
        let active = id.clone();
        let FloatingEntry {
            tile, data, stamp, ..
        } = self.remove_entry(index);
        // Sway's split copies the container's pending box (sway/tree/container.c:1543-1548),
        // which `container_floating_resize_and_center` set when the view floated, before
        // the client commits that size. `data.size` still holds the last committed tile.
        let rect = Rectangle::new(data.logical_pos, tile.tile_expected_or_current_size());
        let mut tree = TilingTree::new(
            self.view_size,
            rect,
            false,
            self.scale,
            self.clock.clone(),
            self.options.clone(),
        );
        tree.add_tile(tile, super::tiling_tree::InsertTarget::Focused);
        tree.split_focused(layout);
        let Some(root) = tree.parent_of_window(&active) else {
            return false;
        };
        let Some((subtree, _)) = tree.detach_subtree(root) else {
            return false;
        };
        // `container_replace` puts the wrapper in the view's slot in `floating_nodes`
        // (sway/tree/container.c:1484-1488), so the group keeps the view's stamp.
        self.add_tree_with_stamp(subtree, rect, stamp);
        // `container_split` moves focus only when the view held it
        // (sway/tree/container.c:1532-1560).
        if previous_active.as_ref() != Some(&active) {
            self.active_window_id = previous_active;
        }
        true
    }

    pub fn add_tree(
        &mut self,
        subtree: DetachedSubtree<W>,
        rect: Rectangle<f64, Logical>,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let stamp = self.bump_stamp();
        self.add_tree_with_stamp(subtree, rect, stamp)
    }

    /// [`Self::add_tree`] at `stamp`'s place in the stack rather than on top.
    fn add_tree_with_stamp(
        &mut self,
        subtree: DetachedSubtree<W>,
        rect: Rectangle<f64, Logical>,
        stamp: u64,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let (tree, root, remapped) = TilingTree::from_detached_subtree(
            self.view_size,
            rect,
            self.scale,
            self.clock.clone(),
            self.options.clone(),
            subtree,
        );
        debug_assert!(!tree.is_empty());
        debug_assert!(!self
            .tree_entries
            .iter()
            .any(|entry| entry.tree.contains(root)));
        self.active_window_id = tree.active_window().map(|window| window.id().clone());
        let sticky = tree.is_split_sticky(root);
        let index = self
            .tree_entries
            .iter()
            .position(|entry| entry.stamp < stamp)
            .unwrap_or(self.tree_entries.len());
        self.tree_entries.insert(
            index,
            FloatingTreeEntry {
                stamp,
                tree,
                root,
                rect,
                pos: Data::logical_to_size_frac_in_working_area(self.working_area, rect.loc),
                sticky,
                ipc_anchor: None,
                entered_by_departed: None,
            },
        );
        (root, remapped)
    }

    pub fn add_removed_tree(
        &mut self,
        removed: RemovedFloatingTree<W>,
        remap_position: bool,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let rect = if remap_position {
            remap_rect_center(removed.rect, removed.working_area, self.working_area)
        } else {
            removed.rect
        };
        let mut tree = removed.tree;
        tree.update_config(
            self.view_size,
            rect,
            false,
            self.scale,
            self.options.clone(),
        );
        let root = removed.root;
        self.active_window_id = tree.active_window().map(|window| window.id().clone());
        let stamp = self.bump_stamp();
        self.tree_entries.insert(
            0,
            FloatingTreeEntry {
                stamp,
                tree,
                root,
                rect,
                pos: Data::logical_to_size_frac_in_working_area(self.working_area, rect.loc),
                sticky: removed.sticky,
                ipc_anchor: None,
                entered_by_departed: None,
            },
        );
        (root, Vec::new())
    }

    pub fn remove_tree(&mut self, root: NodeId) -> Option<DetachedSubtree<W>> {
        self.remove_tree_for_transfer(root)?.into_subtree()
    }

    pub fn remove_tree_for_transfer(&mut self, root: NodeId) -> Option<RemovedFloatingTree<W>> {
        let index = self
            .tree_entries
            .iter()
            .position(|entry| entry.root == root)?;
        let entry = self.tree_entries.remove(index);
        let window_ids: Vec<_> = entry
            .tree
            .windows()
            .map(|(_, window)| window.id().clone())
            .collect();
        if self
            .active_window_id
            .as_ref()
            .is_some_and(|active| window_ids.contains(active))
        {
            self.active_window_id = self.fallback_active_window();
        }
        Some(RemovedFloatingTree {
            tree: entry.tree,
            root,
            window_ids,
            rect: entry.rect,
            working_area: self.working_area,
            sticky: entry.sticky,
        })
    }

    pub(in crate::layout) fn bump_stamp(&mut self) -> u64 {
        self.next_stamp += 1;
        self.next_stamp
    }

    /// Every floating root, top to bottom: both vectors merged by stamp, each
    /// keeping its own order.
    pub fn stacking(&self) -> Vec<StackSlot<W::Id>> {
        let mut windows = self.entries.iter().peekable();
        let mut trees = self.tree_entries.iter().peekable();
        let mut stacking = Vec::with_capacity(self.entries.len() + self.tree_entries.len());
        loop {
            let tree_first = match (windows.peek(), trees.peek()) {
                (None, None) => break,
                (Some(_), None) => false,
                (None, Some(_)) => true,
                (Some(window), Some(tree)) => tree.stamp > window.stamp,
            };
            if tree_first {
                if let Some(tree) = trees.next() {
                    stacking.push(StackSlot::Tree(tree.root));
                }
            } else if let Some(window) = windows.next() {
                stacking.push(StackSlot::Window(window.tile.window().id().clone()));
            }
        }
        stacking
    }

    /// [`Self::stacking`] with each root's stamp.
    pub fn stacking_stamps(&self) -> Vec<(StackSlot<W::Id>, u64)> {
        let stamp = |slot: &StackSlot<W::Id>| match slot {
            StackSlot::Tree(root) => self
                .tree_entries
                .iter()
                .find(|entry| entry.root == *root)
                .map(|entry| entry.stamp),
            StackSlot::Window(id) => self
                .entries
                .iter()
                .find(|entry| entry.tile.window().id() == id)
                .map(|entry| entry.stamp),
        };
        self.stacking()
            .into_iter()
            .map(|slot| {
                let stamp = stamp(&slot).unwrap_or_default();
                (slot, stamp)
            })
            .collect()
    }

    /// Floating roots bottom to top: `Some(root)` for a group, `None` for a
    /// single window.
    #[cfg(test)]
    pub(super) fn stacking_order(&self) -> Vec<Option<NodeId>> {
        self.stacking()
            .into_iter()
            .rev()
            .map(|slot| match slot {
                StackSlot::Tree(root) => Some(root),
                StackSlot::Window(_) => None,
            })
            .collect()
    }

    /// Focuses the most recently focused view of group `root`.
    pub fn focus_tree_view(&mut self, root: NodeId) {
        if let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.root == root)
        {
            entry.tree.focus_inactive_leaf_of(root);
            self.active_window_id = entry.tree.active_window().map(|window| window.id().clone());
        }
    }

    /// Focuses the most recently focused view below `node` in group `root`. Returns false when
    /// `node` is gone or holds no view.
    pub fn focus_tree_view_in(&mut self, root: NodeId, node: NodeId) -> bool {
        let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.root == root)
        else {
            return false;
        };
        if !entry.tree.contains(node)
            || !entry
                .tree
                .windows()
                .any(|(id, _)| entry.tree.contains_node(node, id))
        {
            return false;
        }
        entry.tree.focus_inactive_leaf_of(node);
        self.active_window_id = entry.tree.active_window().map(|window| window.id().clone());
        true
    }

    /// The focused node of the group holding the active view.
    pub fn focused_tree_node(&self) -> Option<NodeId> {
        self.active_tree_entry()?.tree.focus()
    }

    /// Makes `window` active again, with its group focused on `node` when it is in one.
    /// Returns false when the window or the node is gone.
    pub fn restore_tree_focus(&mut self, window: &W::Id, node: Option<NodeId>) -> bool {
        match node {
            Some(node) => {
                let Some(entry) = self.tree_entry_with_window_mut(window) else {
                    return false;
                };
                if !entry.tree.contains(node) {
                    return false;
                }
                if entry.tree.focus() != Some(node) {
                    entry.tree.set_focus(node);
                }
            }
            None if self.idx_of(window).is_none() => return false,
            None => {}
        }
        self.active_window_id = Some(window.clone());
        true
    }

    /// Records that focus entered the group holding `window` at `stamp`, before the view leaves
    /// it.
    pub fn record_departing_focus(&mut self, window: &W::Id, stamp: std::time::Duration) {
        if let Some(entry) = self.tree_entry_with_window_mut(window) {
            entry.entered_by_departed = entry.entered_by_departed.max(Some(stamp));
        }
    }

    /// When focus last entered group `root` through a view that has since left it.
    pub fn tree_entered_by_departed(&self, root: NodeId) -> Option<std::time::Duration> {
        self.tree_entries
            .iter()
            .find(|entry| entry.root == root)
            .and_then(|entry| entry.entered_by_departed)
    }

    /// The rectangle of the floating root holding `window`, in workspace view coordinates.
    pub fn root_rect_for_window(&self, window: &W::Id) -> Option<Rectangle<f64, Logical>> {
        if let Some(idx) = self.idx_of(window) {
            let data = &self.entries.get(idx)?.data;
            return Some(Rectangle::new(data.logical_pos, data.size));
        }
        self.tree_entry_with_window(window).map(|entry| entry.rect)
    }

    pub fn tree_rect(&self, root: NodeId) -> Option<Rectangle<f64, Logical>> {
        self.tree_entries
            .iter()
            .find(|entry| entry.root == root)
            .map(|entry| entry.rect)
    }

    pub fn tree_root_for_window(&self, window: &W::Id) -> Option<NodeId> {
        self.tree_entry_with_window(window).map(|entry| entry.root)
    }

    pub fn tree_roots(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.tree_entries.iter().map(|entry| entry.root)
    }

    pub fn transfer_window_ids(&self) -> Vec<W::Id> {
        self.entries
            .iter()
            .map(|entry| entry.tile.window().id().clone())
            .chain(self.tree_entries.iter().filter_map(|entry| {
                entry
                    .tree
                    .tiles()
                    .next()
                    .map(|tile| tile.window().id().clone())
            }))
            .collect()
    }

    pub fn ipc_trees(
        &self,
    ) -> impl Iterator<Item = (NodeId, super::tiling_tree::IpcNode<W::Id>, bool)> + '_ {
        self.tree_entries
            .iter()
            .map(|entry| (entry.root, entry.tree.ipc_tree(), entry.sticky))
    }

    /// Records where each root's children were arranged. `frozen` is true
    /// while sway would skip arranging them; a root without a record takes
    /// its current position either way.
    pub fn refresh_ipc_anchors(&mut self, origin: Point<f64, Logical>, frozen: bool) {
        // Positions are output-local, so an output move alone carries every
        // floater along; floating_fix_coordinates does the same for an
        // unchanged box size. Record the location so a later resize does not
        // read the move as a workspace origin change.
        self.output_loc = Some(origin);
        for entry in &mut self.tree_entries {
            if !frozen || entry.ipc_anchor.is_none() {
                entry.ipc_anchor = Some(origin + entry.rect.loc);
            }
        }
    }

    /// How far the children's reported rects sit from where the root's
    /// current position lays them out (see `FloatingTreeEntry::ipc_anchor`).
    pub fn tree_ipc_shift(
        &self,
        root: NodeId,
        origin: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let entry = self.tree_entries.iter().find(|entry| entry.root == root)?;
        Some(entry.ipc_anchor? - (origin + entry.rect.loc))
    }

    pub fn tree_root_for_node(&self, node: NodeId) -> Option<NodeId> {
        self.tree_entries
            .iter()
            .find(|entry| entry.tree.contains(node))
            .map(|entry| entry.root)
    }

    pub fn focused_leaf_is_only_child_of_tree_root(&self) -> bool {
        self.active_tree_entry()
            .is_some_and(|entry| entry.tree.focused_leaf_is_only_child_of_resident_root())
    }

    /// A floating group holds a global fullscreen node sway no longer
    /// tracks as `root->fullscreen_global`.
    pub fn global_fullscreen_orphaned(&self) -> bool {
        self.tree_entries
            .iter()
            .any(|entry| entry.tree.global_fullscreen_orphaned())
    }

    /// See [`TilingTree::orphan_global_fullscreen`].
    pub fn orphan_tree_global_fullscreen(&mut self, root: NodeId) {
        if let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.root == root)
        {
            entry.tree.orphan_global_fullscreen();
        }
    }

    pub fn fullscreen_mode(&self) -> Option<super::tiling_tree::FullscreenMode> {
        self.tree_entries.iter().find_map(|entry| {
            let fullscreen = entry.tree.fullscreen_node()?;
            entry.tree.fullscreen_mode(fullscreen)
        })
    }

    pub fn fullscreen_mode_for_window(
        &self,
        window: &W::Id,
    ) -> Option<super::tiling_tree::FullscreenMode> {
        let (idx, node) = self.tree_entry_for_window(window)?;
        let tree = &self.tree_entries[idx].tree;
        let fullscreen = tree.fullscreen_node()?;
        tree.contains_node(fullscreen, node)
            .then(|| tree.fullscreen_mode(fullscreen))
            .flatten()
    }

    /// The fullscreen mode `node` holds itself in a floating group, not one
    /// it inherits from a fullscreen ancestor.
    pub fn node_own_fullscreen_mode(
        &self,
        node: NodeId,
    ) -> Option<super::tiling_tree::FullscreenMode> {
        self.tree_entries
            .iter()
            .find(|entry| entry.tree.contains(node))
            .and_then(|entry| entry.tree.fullscreen_mode(node))
    }

    /// The fullscreen mode `window`'s own leaf holds in a floating group.
    pub fn window_own_fullscreen_mode(
        &self,
        window: &W::Id,
    ) -> Option<super::tiling_tree::FullscreenMode> {
        let (idx, node) = self.tree_entry_for_window(window)?;
        self.tree_entries[idx].tree.fullscreen_mode(node)
    }

    pub fn fullscreen_contains_window(&self, window: &W::Id) -> bool {
        self.tree_entry_for_window(window)
            .is_some_and(|(idx, node)| {
                let tree = &self.tree_entries[idx].tree;
                tree.fullscreen_node()
                    .is_some_and(|fullscreen| tree.contains_node(fullscreen, node))
            })
    }

    pub fn fullscreen_window(&self) -> Option<&W::Id> {
        self.tree_entries
            .iter()
            .find_map(|entry| entry.tree.fullscreen_window())
    }

    pub fn disable_fullscreen(&mut self) {
        for entry in &mut self.tree_entries {
            if let Some(fullscreen) = entry.tree.fullscreen_node() {
                entry.tree.set_node_fullscreen(fullscreen, None);
                return;
            }
        }
    }

    /// [`TilingTree::yield_fullscreen`] for the group holding the fullscreen.
    pub fn yield_fullscreen(&mut self) {
        if let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.tree.fullscreen_node().is_some())
        {
            entry.tree.yield_fullscreen();
        }
    }

    /// The workspace was arranged since `epoch` was last seen (see
    /// [`TilingTree::arrange_epoch`]), which puts a fullscreen group back at the output box
    /// (sway/tree/arrange.c:310-316, 349-355).
    pub fn sync_workspace_arrange(&mut self, epoch: u64) {
        if std::mem::replace(&mut self.seen_arrange_epoch, epoch) == epoch {
            return;
        }
        for entry in &mut self.tree_entries {
            entry.tree.forget_fullscreen_pending_box();
        }
    }

    /// The workspace has no fullscreen container left, so the next arrange reaches every
    /// group again.
    pub fn forget_yielded_fullscreen(&mut self) {
        for entry in &mut self.tree_entries {
            entry.tree.forget_floating_fullscreen();
        }
    }

    pub fn set_window_fullscreen(
        &mut self,
        window: &W::Id,
        mode: Option<super::tiling_tree::FullscreenMode>,
    ) -> bool {
        let Some((idx, node)) = self.tree_entry_for_window(window) else {
            return false;
        };
        self.tree_entries[idx].tree.set_node_fullscreen(node, mode)
    }

    /// The focused node's own fullscreen mode in the active floating tree.
    pub fn focused_fullscreen_mode(&self) -> Option<super::tiling_tree::FullscreenMode> {
        let entry = self.active_tree_entry()?;
        entry.tree.fullscreen_mode(entry.tree.focus()?)
    }

    pub fn set_focused_fullscreen(
        &mut self,
        mode: Option<super::tiling_tree::FullscreenMode>,
    ) -> bool {
        let Some(entry) = self.active_tree_entry_mut() else {
            return false;
        };
        let Some(focus) = entry.tree.focus() else {
            return false;
        };
        entry.tree.set_node_fullscreen(focus, mode)
    }

    pub fn focused_container_node(&self) -> Option<NodeId> {
        let entry = self.active_tree_entry()?;
        entry.tree.focus().filter(|node| entry.tree.is_split(*node))
    }

    pub fn set_tree_window_border(
        &mut self,
        id: &W::Id,
        style: swayward_ipc::command::BorderStyle,
        width: Option<u16>,
    ) -> bool {
        self.tree_entry_with_window_mut(id)
            .is_some_and(|entry| entry.tree.set_window_border(id, style, width))
    }

    /// Whether a new view should map into the active floating group: sway
    /// maps it beside the seat's focus-inactive container when that is
    /// inside a floating container but is not the floating root itself
    /// (`view_map`, sway/tree/view.c:849-901).
    pub fn maps_into_focused_group(&self) -> bool {
        self.active_tree_entry().is_some_and(|entry| {
            entry.tree.focus().is_some_and(|focus| {
                focus != entry.root && entry.tree.contains_node(entry.root, focus)
            })
        })
    }

    /// Maps `tile` into the active floating group beside its focused child. An unactivated
    /// tile ranks last and leaves the focus where it was.
    /// Check [`Self::maps_into_focused_group`] first.
    pub fn add_tile_to_focused_group(&mut self, tile: Tile<W>, activate: bool) {
        let id = tile.window().id().clone();
        let Some(entry) = self.active_tree_entry_mut() else {
            warn!("add_tile_to_focused_group: no active floating group");
            return;
        };
        entry.tree.add_tile_with_activation(
            tile,
            super::tiling_tree::InsertTarget::Focused,
            activate,
        );
        if activate {
            self.active_window_id = Some(id);
        }
    }

    pub fn focused_tree_child(&self) -> bool {
        self.active_tree_entry()
            .and_then(|entry| entry.tree.focus().map(|focus| focus != entry.root))
            .unwrap_or(false)
    }

    /// Whether the focused floating group root is itself fullscreen.
    pub fn focused_tree_root_is_fullscreen(&self) -> bool {
        self.active_tree_entry().is_some_and(|entry| {
            entry.tree.focus() == Some(entry.root)
                && entry.tree.fullscreen_node() == Some(entry.root)
        })
    }

    pub fn focused_child_tree_mut(&mut self) -> Option<&mut TilingTree<W>> {
        self.active_tree_entry_mut()
            .filter(|entry| entry.tree.focus().is_some_and(|focus| focus != entry.root))
            .map(|entry| &mut entry.tree)
    }

    /// The group tree holding `window` below its root, with the window's leaf.
    pub fn child_tree_for_window_mut(
        &mut self,
        window: &W::Id,
    ) -> Option<(&mut TilingTree<W>, NodeId)> {
        let (idx, node) = self.tree_entry_for_window(window)?;
        let entry = self.tree_entries.get_mut(idx)?;
        (entry.root != node).then_some((&mut entry.tree, node))
    }

    pub fn move_focused_tree_child(&mut self, direction: Direction) -> Option<bool> {
        let entry = self.active_tree_entry_mut()?;
        let focus = entry.tree.focus().filter(|focus| *focus != entry.root)?;
        Some(entry.tree.move_node_direction(focus, direction))
    }

    pub fn move_tree_window(&mut self, window: &W::Id, direction: Direction) -> Option<bool> {
        let (idx, node) = self.tree_entry_for_window(window)?;
        Some(
            self.tree_entries[idx]
                .tree
                .move_node_direction(node, direction),
        )
    }

    pub fn window_in_node(&self, node: NodeId) -> Option<&W::Id> {
        self.tree_entries.iter().find_map(|entry| {
            entry
                .tree
                .windows()
                .find(|(leaf, _)| entry.tree.contains_node(node, *leaf))
                .map(|(_, window)| window.id())
        })
    }

    /// Every window under `node` in a floating group, or `None` when no
    /// group holds `node`.
    pub fn node_window_ids(&self, node: NodeId) -> Option<Vec<W::Id>> {
        let entry = self
            .tree_entries
            .iter()
            .find(|entry| entry.tree.contains(node))?;
        Some(
            entry
                .tree
                .windows()
                .filter(|(leaf, _)| entry.tree.contains_node(node, *leaf))
                .map(|(_, window)| window.id().clone())
                .collect(),
        )
    }

    pub fn focus_parent(&mut self) -> bool {
        // The group root's parent is the workspace, not the tree's internal
        // root node, which is not a sway container (`focus_parent`,
        // sway/commands/focus.c:339-351 via node_get_parent).
        self.active_tree_entry_mut().is_some_and(|entry| {
            entry.tree.focus() != Some(entry.root) && entry.tree.focus_parent()
        })
    }

    pub fn focus_child(&mut self) -> bool {
        self.active_tree_entry_mut()
            .is_some_and(|entry| entry.tree.focus_child())
    }

    pub fn tree_window_ids(&self, root: NodeId) -> Option<Vec<W::Id>> {
        self.tree(root).map(|tree| {
            tree.windows()
                .map(|(_, window)| window.id().clone())
                .collect()
        })
    }

    /// Whether `window`'s floating root, the window itself or the group it is
    /// in, is sticky (`container_is_sticky_or_child`,
    /// sway/tree/container.c:1648-1654).
    pub fn window_root_is_sticky(&self, window: &W::Id) -> bool {
        if let Some(entry) = self.tree_entry_with_window(window) {
            return entry.sticky;
        }
        self.entries
            .iter()
            .any(|entry| entry.tile.window().id() == window && entry.tile.is_sticky)
    }

    pub fn tree_is_sticky(&self, root: NodeId) -> bool {
        self.tree_entries
            .iter()
            .find(|entry| entry.root == root)
            .is_some_and(|entry| entry.sticky)
    }

    pub fn window_is_sticky(&self, window: &W::Id) -> bool {
        let Some((idx, node)) = self.tree_entry_for_window(window) else {
            return false;
        };
        let entry = &self.tree_entries[idx];
        if node == entry.root {
            entry.sticky
        } else {
            entry
                .tree
                .tiles()
                .find(|tile| tile.window().id() == window)
                .is_some_and(|tile| tile.is_sticky)
        }
    }

    pub fn set_window_sticky(&mut self, window: &W::Id, sticky: bool) -> bool {
        let Some((idx, node)) = self.tree_entry_for_window(window) else {
            return false;
        };
        let entry = &mut self.tree_entries[idx];
        if node == entry.root {
            entry.sticky = sticky;
            return true;
        }
        let Some(tile) = entry
            .tree
            .tiles_mut()
            .find(|tile| tile.window().id() == window)
        else {
            return false;
        };
        tile.is_sticky = sticky;
        true
    }

    pub fn swap_nodes(&mut self, first: NodeId, second: NodeId) -> Result<(), &'static str> {
        let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.tree.contains(first) && entry.tree.contains(second))
        else {
            return Err("node not found");
        };
        entry.tree.swap_nodes(first, second)
    }

    pub fn set_tree_sticky(&mut self, root: NodeId, sticky: bool) -> bool {
        let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.root == root)
        else {
            return false;
        };
        entry.sticky = sticky;
        entry.tree.set_split_sticky(root, sticky);
        true
    }

    pub fn tree(&self, root: NodeId) -> Option<&TilingTree<W>> {
        self.tree_entries
            .iter()
            .find(|entry| entry.root == root)
            .map(|entry| &entry.tree)
    }

    pub fn tree_mut(&mut self, root: NodeId) -> Option<&mut TilingTree<W>> {
        self.tree_entries
            .iter_mut()
            .find(|entry| entry.root == root)
            .map(|entry| &mut entry.tree)
    }

    pub fn take_sticky_trees(&mut self) -> Vec<RemovedFloatingTree<W>> {
        let roots = self
            .tree_entries
            .iter()
            .filter(|entry| entry.sticky)
            .map(|entry| entry.root)
            .collect::<Vec<_>>();
        roots
            .into_iter()
            .filter_map(|root| self.remove_tree_for_transfer(root))
            .collect()
    }

    /// Grows or shrinks a floating group root by `amount` px along `edge`; see
    /// [`adjust_floating_box`]. Returns false when nothing changes ("Cannot resize any
    /// further").
    pub fn adjust_tree_size(
        &mut self,
        root: NodeId,
        edge: Option<ResizeEdge>,
        horizontal: bool,
        amount: i32,
        automatic_maximum: Size<f64, Logical>,
    ) -> bool {
        let Some(idx) = self
            .tree_entries
            .iter()
            .position(|entry| entry.root == root)
        else {
            return false;
        };
        let constraints = floating_constraints(
            self.options.layout.floating_minimum_size,
            self.options.layout.floating_maximum_size,
            automatic_maximum,
        );
        let entry = &mut self.tree_entries[idx];
        // A fullscreen root's pending box is the output box, or the output layout box for
        // global fullscreen (sway/tree/arrange.c:310-316, 349-355), so the clamp measures
        // that. Its floating geometry is sway's saved_* box, which the resize leaves alone
        // and the unfullscreen restores (sway/tree/container.c:1194-1197).
        match entry.tree.fullscreen_mode(root) {
            Some(super::tiling_tree::FullscreenMode::Workspace) => {
                let current = entry
                    .tree
                    .fullscreen_pending_box()
                    .unwrap_or_else(|| Rectangle::from_size(self.view_size));
                let Some(rect) =
                    adjust_floating_box(current, edge, horizontal, amount, constraints)
                else {
                    return false;
                };
                // The pending box moves and the container is arranged in it, so GET_TREE
                // reports its children there (sway/commands/resize.c:219-229).
                entry.tree.set_fullscreen_pending_box(rect);
                true
            }
            Some(super::tiling_tree::FullscreenMode::Global) => adjust_floating_box(
                Rectangle::from_size(automatic_maximum),
                edge,
                horizontal,
                amount,
                constraints,
            )
            .is_some(),
            None => {
                let Some(rect) =
                    adjust_floating_box(entry.rect, edge, horizontal, amount, constraints)
                else {
                    return false;
                };
                self.move_tree(root, rect)
            }
        }
    }

    /// Sets a floating group root's outer size, keeping its centre, as sway's
    /// resize_set_floating does (sway/commands/resize.c:341-401). `None`
    /// leaves that dimension unchanged.
    pub fn set_tree_size(
        &mut self,
        root: NodeId,
        width: Option<f64>,
        height: Option<f64>,
        automatic_maximum: Size<f64, Logical>,
    ) -> bool {
        let Some(mut rect) = self.tree_rect(root) else {
            return false;
        };
        let (min, max) = floating_constraints(
            self.options.layout.floating_minimum_size,
            self.options.layout.floating_maximum_size,
            automatic_maximum,
        );
        if let Some(width) = width {
            let width = width.min(max.w).max(min.w);
            rect.loc.x -= ((width - rect.size.w) / 2.).trunc();
            rect.size.w = width;
        }
        if let Some(height) = height {
            let height = height.min(max.h).max(min.h);
            rect.loc.y -= ((height - rect.size.h) / 2.).trunc();
            rect.size.h = height;
        }
        self.move_tree(root, rect)
    }

    pub fn move_tree(&mut self, root: NodeId, rect: Rectangle<f64, Logical>) -> bool {
        let Some(entry) = self
            .tree_entries
            .iter_mut()
            .find(|entry| entry.root == root)
        else {
            return false;
        };
        entry.rect = rect;
        entry.pos = Data::logical_to_size_frac_in_working_area(self.working_area, rect.loc);
        // A resize arranges the container (sway/sway/commands/resize.c:229).
        entry.ipc_anchor = None;
        entry.tree.update_config(
            self.view_size,
            rect,
            false,
            self.scale,
            self.options.clone(),
        );
        true
    }
}

mod commands;
mod interaction;
mod rendering;

/// One slot in the floating render order, front to back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FloatingStackElement {
    /// Index into `closing_windows`.
    Closing(usize),
    /// Index into `entries`.
    Live(usize),
}

/// Merges closing snapshots into the live stack. A snapshot recorded at index `i` renders just
/// above the live entry now at `i`, which was below it when it closed.
fn floating_stack_order(live_count: usize, closing_indices: &[usize]) -> Vec<FloatingStackElement> {
    let mut closing: Vec<_> = closing_indices.iter().copied().enumerate().collect();
    closing.sort_by_key(|(_, index)| *index);
    let mut closing = closing.into_iter().peekable();
    let mut order = Vec::with_capacity(live_count + closing_indices.len());
    for live in 0..live_count {
        while let Some((closing_idx, _)) = closing.next_if(|(_, index)| *index <= live) {
            order.push(FloatingStackElement::Closing(closing_idx));
        }
        order.push(FloatingStackElement::Live(live));
    }
    order.extend(closing.map(|(closing_idx, _)| FloatingStackElement::Closing(closing_idx)));
    order
}

fn compute_toplevel_bounds(
    border_config: swayward_config::Border,
    working_area_size: Size<f64, Logical>,
) -> Size<i32, Logical> {
    let mut border = 0.;
    if !border_config.off {
        border = border_config.width * 2.;
    }

    Size::from((
        f64::max(working_area_size.w - border, 1.),
        f64::max(working_area_size.h - border, 1.),
    ))
    .to_i32_floor()
}

fn resolve_preset_size(preset: PresetSize, view_size: f64) -> ResolvedSize {
    match preset {
        PresetSize::Proportion(proportion) => ResolvedSize::Tile(view_size * proportion),
        PresetSize::Fixed(width) => ResolvedSize::Window(f64::from(width)),
    }
}

#[cfg(test)]
mod stack_order_tests {
    use super::floating_stack_order;
    use super::FloatingStackElement::*;

    #[test]
    fn closing_floating_window_keeps_its_stack_position() {
        // A window closed from the middle of three stays between its neighbours.
        assert_eq!(
            floating_stack_order(2, &[1]),
            vec![Live(0), Closing(0), Live(1)]
        );
        // Closed from the front, it stays in front; from the back, it stays behind.
        assert_eq!(floating_stack_order(1, &[0]), vec![Closing(0), Live(0)]);
        assert_eq!(floating_stack_order(1, &[1]), vec![Live(0), Closing(0)]);
        assert_eq!(
            floating_stack_order(1, &[1, 0]),
            vec![Closing(1), Live(0), Closing(0)]
        );
    }
}

#[cfg(test)]
mod data_tests {
    use smithay::utils::{Point, Rectangle, Size};

    use super::Data;

    #[test]
    fn reapplying_a_logical_position_is_exact() {
        // verify_invariants re-applies the cached position and compares exactly, so a
        // ulp of drift through the working-area fraction failed proptest seeds at random.
        let mut drifted = Vec::new();
        for area_x in [0., 7., 13.5, 100.] {
            for area_w in [1., 3., 1277., 1920.] {
                let working_area =
                    Rectangle::new(Point::from((area_x, 5.)), Size::from((area_w, 700.)));
                for i in -100..100 {
                    let pos = Point::from((f64::from(i) * 0.1, f64::from(i) * 0.3));
                    let mut data = Data {
                        pos: Point::default(),
                        logical_pos: Point::default(),
                        size: Size::from((10., 10.)),
                        view_size: Size::from((1920., 1080.)),
                        working_area,
                    };
                    data.set_logical_pos(pos);
                    let mut again = data;
                    again.update_config(data.view_size, working_area, data.logical_pos);
                    if again != data || data.logical_pos != pos {
                        drifted.push((working_area, pos));
                    }
                }
            }
        }
        assert!(
            drifted.is_empty(),
            "{} drifted: {:?}",
            drifted.len(),
            &drifted[..drifted.len().min(3)]
        );
    }
}
