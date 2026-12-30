use std::cmp::max;
use std::rc::Rc;
use std::time::Duration;

use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::desktop::{layer_map_for_output, Window};
use smithay::output::Output;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle, Serial, Size, Transform};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::SurfaceCachedState;
use swayward_config::{CornerRadius, OutputName, PresetSize, Workspace as WorkspaceConfig};
use swayward_ipc::command::{GapOperation, Sides};
use swayward_ipc::{ColumnDisplay, PositionChange, SizeChange, WindowLayout};

use self::layer_focus::{FocusState, LayerFocus};
use super::floating_tree::{
    apply_position_change, FloatingLayout, FloatingLayoutRenderElement, RemovedFloatingTree,
    StackSlot,
};
use super::shadow::Shadow;
use super::tile::{Tile, TileRenderSnapshot};
use super::tiling_tree::{
    DetachedSubtree, Direction, InsertTarget, NodeId, TilingTree, TilingTreeRenderElement,
};
use super::{
    ActivateWindow, HitType, InsertPosition, InteractiveResizeData, LayoutElement, NodeRemap,
    Options, RemovedTile, SizeFrac,
};
use crate::animation::Clock;
use crate::layout::RenderLayer;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::shadow::ShadowRenderElement;
use crate::render_helpers::solid_color::{SolidColorBuffer, SolidColorRenderElement};
use crate::render_helpers::xray::{Xray, XrayPos};
use crate::render_helpers::RenderCtx;
use crate::swayward_render_elements;
use crate::utils::id::IdCounter;
use crate::utils::transaction::{Transaction, TransactionBlocker};
use crate::utils::{
    ensure_min_max_size, ensure_min_max_size_maybe_zero, get_monotonic_time, output_size,
    send_scale_transform, ResizeEdge,
};
use crate::window::ResolvedWindowRules;

#[derive(Debug)]
pub struct Workspace<W: LayoutElement> {
    /// The nested tiling layout.
    tiling: TilingTree<W>,

    /// The floating layout.
    floating: FloatingLayout<W>,

    layer_focus: FocusState,

    /// Sway's workspace output priority list (`ws->output_priority`): output names or
    /// `make model serial` identifiers, highest priority first. Evacuation and output
    /// re-enable place the workspace on the first entry naming an enabled output
    /// (sway/sway/tree/workspace.c:770-819, sway/sway/tree/output.c:31-89, :206-249).
    pub(super) output_priority: Vec<String>,

    /// Current output of this workspace.
    output: Option<Output>,

    /// Latest known output scale for this workspace.
    ///
    /// This should be set from the current workspace output, or, if all outputs have been
    /// disconnected, preserved until a new output is connected.
    scale: smithay::output::Scale,

    /// Latest known output transform for this workspace.
    ///
    /// This should be set from the current workspace output, or, if all outputs have been
    /// disconnected, preserved until a new output is connected.
    transform: Transform,

    /// Latest known view size for this workspace.
    ///
    /// This should be computed from the current workspace output size, or, if all outputs have
    /// been disconnected, preserved until a new output is connected.
    view_size: Size<f64, Logical>,

    /// Latest known working area for this workspace.
    ///
    /// Not rounded to physical pixels.
    ///
    /// This is similar to view size, but takes into account things like layer shell exclusive
    /// zones.
    working_area: Rectangle<f64, Logical>,

    /// This workspace's shadow in the overview.
    shadow: Shadow,

    /// This workspace's background.
    background_buffer: SolidColorBuffer,

    /// Clock for driving animations.
    pub(super) clock: Clock,

    /// Configurable properties of the layout as received from the parent monitor.
    pub(super) base_options: Rc<Options>,

    /// Configurable properties of the layout with logical sizes adjusted for the current `scale`.
    pub(super) options: Rc<Options>,

    /// Optional name of this workspace.
    pub(super) name: Option<String>,

    /// Stable sway workspace number. Named workspaces have no number.
    pub(super) number: Option<i32>,

    /// Whether this workspace came from persistent configuration.
    persistent: bool,

    /// Layout config overrides for this workspace.
    layout_config: Option<swayward_config::LayoutPart>,

    /// Gap defaults copied when this workspace was created or changed at runtime.
    gaps: f64,
    outer_gaps: swayward_config::OuterGaps,

    /// Unique ID of this workspace.
    id: WorkspaceId,

    /// This workspace's place in sway's one seat focus stack; see [`Self::focus_seq`].
    focus_seq: i64,

    /// When [`Self::focus_seq`] was last raised; see [`Self::focus_timestamp`].
    focus_timestamp: Option<Duration>,
}

static WORKSPACE_ID_COUNTER: IdCounter = IdCounter::new();
static WORKSPACE_FOCUS_COUNTER: IdCounter = IdCounter::new();

/// Sway appends a new node to the tail of the seat focus stack (`seat_node_from_node`,
/// sway/sway/input/seat.c:327-352): below every workspace already there, focused or not.
fn creation_focus_seq() -> i64 {
    -(WORKSPACE_FOCUS_COUNTER.next() as i64)
}

/// Ord follows the monotonic allocation counter, so comparing two ids compares
/// creation order. The workspace sort relies on that to break ties the way
/// sway's stable sort does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspaceId(u64);

impl WorkspaceId {
    fn next() -> WorkspaceId {
        WorkspaceId(WORKSPACE_ID_COUNTER.next())
    }

    pub fn get(self) -> u64 {
        self.0
    }

    pub fn specific(id: u64) -> Self {
        Self(id)
    }
}

swayward_render_elements! {
    WorkspaceRenderElement<R> => {
        Scrolling = TilingTreeRenderElement<R>,
        Floating = FloatingLayoutRenderElement<R>,
    }
}

#[derive(Debug)]
pub(super) struct InteractiveResize<W: LayoutElement> {
    pub window: W::Id,
    pub original_window_size: Size<f64, Logical>,
    pub data: InteractiveResizeData,
}

/// Resolved width or height in logical pixels.
#[derive(Debug, Clone, Copy)]
pub enum ResolvedSize {
    /// Size of the tile including borders.
    Tile(f64),
    /// Size of the window excluding borders.
    Window(f64),
}

/// Where to put a newly added window.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAddWindowTarget<'a, W: LayoutElement> {
    /// No particular preference.
    #[default]
    Auto,
    /// As a new column at this index.
    NewColumnAt(usize),
    /// Next to this existing window.
    NextTo(&'a W::Id),
    /// Moved here from another workspace.
    Move,
}

pub struct AddTileOptions {
    pub activate: ActivateWindow,
    pub is_floating: bool,
}

/// Sway's output identifier, `make model serial` with `Unknown` for a missing
/// field (output_get_identifier, sway/sway/config/output.c:31-38).
pub(super) fn sway_output_identifier(output: &Output) -> String {
    output
        .user_data()
        .get::<OutputName>()
        .unwrap()
        .format_make_model_serial()
}

/// Sway's output_match_name_or_id (sway/sway/desktop/output.c:43-53).
pub(super) fn sway_output_matches(output: &Output, name_or_id: &str) -> bool {
    name_or_id == "*"
        || sway_output_identifier(output).eq_ignore_ascii_case(name_or_id)
        || output
            .user_data()
            .get::<OutputName>()
            .unwrap()
            .connector
            .eq_ignore_ascii_case(name_or_id)
}

/// The configured outputs a new workspace prefers, before the output it is
/// created on (workspace_create, sway/sway/tree/workspace.c:245-256).
fn configured_output_priority(config: Option<&WorkspaceConfig>) -> Vec<String> {
    config
        .map(|c| {
            c.sway_output_assignment
                .clone()
                .unwrap_or_else(|| c.open_on_output.clone())
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name != "*")
        .collect()
}

impl<W: LayoutElement> Workspace<W> {
    pub fn new(output: Output, clock: Clock, options: Rc<Options>) -> Self {
        Self::new_with_config(output, None, clock, options)
    }

    pub fn new_with_config(
        output: Output,
        mut config: Option<WorkspaceConfig>,
        clock: Clock,
        base_options: Rc<Options>,
    ) -> Self {
        let mut output_priority = configured_output_priority(config.as_ref());
        output_priority::add(&mut output_priority, &output);

        let layout_config = config.as_mut().and_then(|c| c.layout.take().map(|x| x.0));

        let scale = output.current_scale();
        let options = Options::clone(&base_options).with_merged_layout(layout_config.as_ref());
        let gaps = options.layout.gaps;
        let outer_gaps = options.layout.outer_gaps;
        let options = Rc::new(options.adjusted_for_scale(scale.fractional_scale()));

        let view_size = output_size(&output);
        let output_area = compute_working_area(&output);
        let working_area =
            apply_outer_gaps(output_area, options.layout.outer_gaps, options.layout.gaps);

        let tiling = TilingTree::new(
            view_size,
            working_area,
            gaps_to_edge(output_area, working_area),
            scale.fractional_scale(),
            clock.clone(),
            options.clone(),
        );

        let floating = FloatingLayout::new(
            view_size,
            working_area,
            output_area,
            Some(output.current_location().to_f64()),
            scale.fractional_scale(),
            clock.clone(),
            options.clone(),
        );

        let shadow_config =
            compute_workspace_shadow_config(options.overview.workspace_shadow, view_size);

        Self {
            tiling,
            floating,
            layer_focus: FocusState::default(),
            output_priority,
            scale,
            transform: output.current_transform(),
            view_size,
            working_area,
            shadow: Shadow::new(shadow_config),
            background_buffer: SolidColorBuffer::new(view_size, options.layout.background_color),
            output: Some(output),
            clock,
            base_options,
            options,
            persistent: config.is_some(),
            name: config.map(|c| c.name.0),
            number: None,
            layout_config,
            gaps,
            outer_gaps,
            id: WorkspaceId::next(),
            focus_seq: creation_focus_seq(),
            focus_timestamp: None,
        }
    }

    pub fn new_with_config_no_outputs(
        mut config: Option<WorkspaceConfig>,
        clock: Clock,
        base_options: Rc<Options>,
    ) -> Self {
        let output_priority = configured_output_priority(config.as_ref());

        let layout_config = config.as_mut().and_then(|c| c.layout.take().map(|x| x.0));

        let scale = smithay::output::Scale::Integer(1);
        let options = Options::clone(&base_options).with_merged_layout(layout_config.as_ref());
        let gaps = options.layout.gaps;
        let outer_gaps = options.layout.outer_gaps;
        let options = Rc::new(options.adjusted_for_scale(scale.fractional_scale()));

        let view_size = Size::from((1280., 720.));
        let output_area = Rectangle::from_size(view_size);
        let working_area =
            apply_outer_gaps(output_area, options.layout.outer_gaps, options.layout.gaps);

        let tiling = TilingTree::new(
            view_size,
            working_area,
            gaps_to_edge(output_area, working_area),
            scale.fractional_scale(),
            clock.clone(),
            options.clone(),
        );

        let floating = FloatingLayout::new(
            view_size,
            working_area,
            output_area,
            None,
            scale.fractional_scale(),
            clock.clone(),
            options.clone(),
        );

        let shadow_config =
            compute_workspace_shadow_config(options.overview.workspace_shadow, view_size);

        Self {
            tiling,
            floating,
            layer_focus: FocusState::default(),
            output: None,
            scale,
            transform: Transform::Normal,
            output_priority,
            view_size,
            working_area,
            shadow: Shadow::new(shadow_config),
            background_buffer: SolidColorBuffer::new(view_size, options.layout.background_color),
            clock,
            base_options,
            options,
            persistent: config.is_some(),
            name: config.map(|c| c.name.0),
            number: None,
            layout_config,
            gaps,
            outer_gaps,
            id: WorkspaceId::next(),
            focus_seq: creation_focus_seq(),
            focus_timestamp: None,
        }
    }

    pub fn new_no_outputs(clock: Clock, options: Rc<Options>) -> Self {
        Self::new_with_config_no_outputs(None, clock, options)
    }

    pub fn id(&self) -> WorkspaceId {
        self.id
    }

    /// Rank in sway's seat focus stack, which is one list for every output: higher is
    /// more recently focused (sway/sway/input/seat.c:1116-1128).
    pub fn focus_seq(&self) -> i64 {
        self.focus_seq
    }

    /// Moves this workspace to the head of the seat focus stack, as `seat_set_raw_focus`
    /// does (sway/sway/input/seat.c:1116-1128).
    pub fn mark_focused(&mut self) {
        self.focus_seq = WORKSPACE_FOCUS_COUNTER.next() as i64;
        self.focus_timestamp = Some(get_monotonic_time());
    }

    /// When this workspace was last raised in the seat focus stack, on the clock of the
    /// windows' focus timestamps, so the two can be ranked together.
    pub fn focus_timestamp(&self) -> Option<Duration> {
        self.focus_timestamp
    }

    /// The workspace's place in the seat focus stack, for [`Self::restore_focus_rank`].
    pub(super) fn focus_rank(&self) -> (i64, Option<Duration>) {
        (self.focus_seq, self.focus_timestamp)
    }

    /// Restores a rank saved from [`Self::focus_rank`].
    pub(super) fn restore_focus_rank(&mut self, (seq, timestamp): (i64, Option<Duration>)) {
        self.focus_seq = seq;
        self.focus_timestamp = timestamp;
    }

    pub fn name(&self) -> Option<&String> {
        self.name.as_ref()
    }

    pub fn unname(&mut self) {
        self.name = None;
        self.number = None;
        self.persistent = false;
    }

    pub fn scale(&self) -> smithay::output::Scale {
        self.scale
    }

    pub fn advance_animations(&mut self) {
        self.tiling.advance_animations();
        self.floating.advance_animations();
    }

    pub fn are_animations_ongoing(&self) -> bool {
        self.tiling.are_animations_ongoing() || self.floating.are_animations_ongoing()
    }

    pub fn are_transitions_ongoing(&self) -> bool {
        self.tiling.are_transitions_ongoing() || self.floating.are_transitions_ongoing()
    }

    pub fn update_render_elements(&mut self, is_active: bool, layer: RenderLayer) {
        self.tiling
            .update_render_elements(is_active && !self.floating_is_active(), layer);

        let view_rect = Rectangle::from_size(self.view_size);
        // Focus on the workspace itself focuses its floating windows too.
        let workspace_focused = self.is_workspace_focused();
        self.floating.update_render_elements(
            is_active && (self.floating_is_active() || workspace_focused),
            view_rect,
            layer,
            workspace_focused,
        );

        if layer.is_normal() {
            self.shadow.update_render_elements(
                self.view_size,
                true,
                CornerRadius::default(),
                self.scale.fractional_scale(),
                1.,
            );
        }
    }

    pub fn update_config(&mut self, base_options: Rc<Options>) {
        let scale = self.scale.fractional_scale();
        let mut options =
            Options::clone(&base_options).with_merged_layout(self.layout_config.as_ref());
        options.layout.gaps = self.gaps;
        options.layout.outer_gaps = self.outer_gaps;
        let options = Rc::new(options.adjusted_for_scale(scale));
        let output_area = self
            .output
            .as_ref()
            .map(compute_working_area)
            .unwrap_or_else(|| Rectangle::from_size(self.view_size));
        self.working_area = self.gapped_working_area(&options, output_area);

        self.tiling.update_config(
            self.view_size,
            self.working_area,
            gaps_to_edge(output_area, self.working_area),
            self.scale.fractional_scale(),
            options.clone(),
        );

        self.floating.update_config(
            self.view_size,
            self.working_area,
            output_area,
            self.output.as_ref().map(|o| o.current_location().to_f64()),
            self.scale.fractional_scale(),
            options.clone(),
        );

        let shadow_config =
            compute_workspace_shadow_config(options.overview.workspace_shadow, self.view_size);
        self.shadow.update_config(shadow_config);

        self.background_buffer
            .set_color(options.layout.background_color);

        self.base_options = base_options;
        self.options = options;
    }

    /// Adopt a per-name layout configuration as this workspace's own gaps.
    ///
    /// [`Self::update_config`] pins `self.gaps` over the merged options, so that
    /// a later change to the global defaults cannot disturb a live workspace.
    /// That pin is set from the base options at construction, so merging a
    /// layout part afterwards is not enough: the pinned values have to be
    /// re-derived from the merge. Sway does the same thing at creation time by
    /// seeding `ws->gaps_*` from the config and then overwriting from the
    /// workspace config (`sway/sway/tree/workspace.c:224-243`).
    ///
    /// Only for a freshly created workspace. Use [`Self::update_layout_config`]
    /// to re-apply configuration to an existing one.
    pub fn adopt_configured_layout(&mut self, layout_config: Option<swayward_config::LayoutPart>) {
        self.layout_config = layout_config;
        let merged =
            Options::clone(&self.base_options).with_merged_layout(self.layout_config.as_ref());
        self.gaps = merged.layout.gaps;
        self.outer_gaps = merged.layout.outer_gaps;
        self.update_config(self.base_options.clone());
    }

    pub fn update_layout_config(&mut self, layout_config: Option<swayward_config::LayoutPart>) {
        if self.layout_config == layout_config {
            return;
        }

        self.layout_config = layout_config;
        self.update_config(self.base_options.clone());
    }

    pub fn update_gaps(&mut self, inner: bool, sides: Sides, operation: GapOperation, amount: i32) {
        let mut layout = self.layout_config.clone().unwrap_or_default();
        let apply = |value: f64| match operation {
            GapOperation::Set => f64::from(amount),
            GapOperation::Plus => value + f64::from(amount),
            GapOperation::Minus => value - f64::from(amount),
            GapOperation::Toggle => {
                if value == 0. {
                    f64::from(amount)
                } else {
                    0.
                }
            }
        };
        if inner {
            self.gaps = apply(self.gaps).max(0.);
            layout.gaps = Some(swayward_config::FloatOrInt(self.gaps));
        } else {
            let outer = &mut self.outer_gaps;
            for (selected, value) in [
                (sides.left(), &mut outer.left),
                (sides.right(), &mut outer.right),
                (sides.top(), &mut outer.top),
                (sides.bottom(), &mut outer.bottom),
            ] {
                if selected {
                    *value = apply(*value);
                }
            }
            layout.outer_gaps = Some(swayward_config::OuterGapsPart {
                left: Some(swayward_config::FloatOrInt(outer.left)),
                right: Some(swayward_config::FloatOrInt(outer.right)),
                top: Some(swayward_config::FloatOrInt(outer.top)),
                bottom: Some(swayward_config::FloatOrInt(outer.bottom)),
            });
        }
        self.update_layout_config(Some(layout));
    }

    pub fn update_shaders(&mut self) {
        self.tiling.update_shaders();
        self.floating.update_shaders();
        self.shadow.update_shaders();
    }

    pub fn windows(&self) -> impl Iterator<Item = &W> + '_ {
        self.tiles().map(Tile::window)
    }

    pub(super) fn reset_empty_tiling_layout(&mut self) {
        assert!(!self.has_windows());
        self.tiling.reset_empty_layout();
    }

    pub fn windows_mut(&mut self) -> impl Iterator<Item = &mut W> + '_ {
        self.tiles_mut().map(Tile::window_mut)
    }

    pub fn tiles(&self) -> impl Iterator<Item = &Tile<W>> + '_ {
        let scrolling = self.tiling.tiles();
        let floating = self.floating.tiles();
        scrolling.chain(floating)
    }

    pub fn tiles_mut(&mut self) -> impl Iterator<Item = &mut Tile<W>> + '_ {
        let scrolling = self.tiling.tiles_mut();
        let floating = self.floating.tiles_mut();
        scrolling.chain(floating)
    }

    pub fn is_floating(&self, id: &W::Id) -> bool {
        self.floating.window_is_floating_root(id)
    }

    pub fn current_output(&self) -> Option<&Output> {
        self.output.as_ref()
    }

    /// Whether a command aimed at `window`, or at the active window when it is `None`,
    /// lands on the floating layer rather than the tiling tree.
    pub(super) fn targets_floating(&self, window: Option<&W::Id>) -> bool {
        window.map_or(self.floating_is_active(), |id| self.floating.has_window(id))
    }

    /// Runs `floating` or `tiling` on whichever layer is active.
    fn with_active_tree<T>(
        &mut self,
        floating: impl FnOnce(&mut FloatingLayout<W>) -> T,
        tiling: impl FnOnce(&mut TilingTree<W>) -> T,
    ) -> T {
        if self.floating_is_active() {
            floating(&mut self.floating)
        } else {
            tiling(&mut self.tiling)
        }
    }

    /// [`Self::with_active_tree`] for a command naming `window`; see
    /// [`Self::targets_floating`].
    fn with_window_tree<T>(
        &mut self,
        window: Option<&W::Id>,
        floating: impl FnOnce(&mut FloatingLayout<W>) -> T,
        tiling: impl FnOnce(&mut TilingTree<W>) -> T,
    ) -> T {
        if self.targets_floating(window) {
            floating(&mut self.floating)
        } else {
            tiling(&mut self.tiling)
        }
    }

    pub fn active_window(&self) -> Option<&W> {
        if self.floating_is_active() {
            self.floating.active_window()
        } else {
            // With the workspace itself focused sway's seat focuses no view, so a view that
            // never had focus does not receive keyboard focus (sway/tree/view.c:944-957).
            self.tiling
                .active_window()
                .filter(|window| !self.is_workspace_focused() || window.focus_timestamp().is_some())
        }
    }

    pub fn active_window_mut(&mut self) -> Option<&mut W> {
        if self.floating_is_active() {
            self.floating.active_window_mut()
        } else {
            self.tiling.active_window_mut()
        }
    }

    pub fn is_active_pending_fullscreen(&self) -> bool {
        self.tiling.is_active_pending_fullscreen()
    }

    pub fn set_output(&mut self, output: Option<Output>) {
        if self.output == output {
            return;
        }

        if let Some(output) = self.output.take() {
            for win in self.windows() {
                win.output_leave(&output);
            }
        }

        self.output = output;

        if self.output.is_some() {
            self.update_output_size();

            for win in self.windows() {
                self.enter_output_for_window(win);
            }
        }
    }

    fn enter_output_for_window(&self, window: &W) {
        if let Some(output) = &self.output {
            window.set_preferred_scale_transform(self.scale, self.transform);
            window.output_enter(output);
        }
    }

    /// Sends `wl_surface.enter` for every window of `subtree`, if this workspace has an
    /// output. A detached subtree carries no output of its own, so arrival and departure
    /// are announced by whichever workspace it crosses.
    pub(super) fn subtree_output_enter(&self, subtree: &DetachedSubtree<W>) {
        if let Some(output) = &self.output {
            subtree.for_each_window(|window| window.output_enter(output));
        }
    }

    /// The counterpart of [`Self::subtree_output_enter`].
    pub(super) fn subtree_output_leave(&self, subtree: &DetachedSubtree<W>) {
        if let Some(output) = &self.output {
            subtree.for_each_window(|window| window.output_leave(output));
        }
    }

    /// [`Self::subtree_output_leave`] for a lone window.
    pub(super) fn window_output_leave(&self, window: &W) {
        if let Some(output) = &self.output {
            window.output_leave(output);
        }
    }

    pub fn update_output_size(&mut self) {
        let output = self.output.as_ref().unwrap();
        let scale = output.current_scale();
        let transform = output.current_transform();
        let view_size = output_size(output);
        let output_area = compute_working_area(output);
        // Sway re-runs `workspace_add_gaps` on the arrange an output change
        // triggers (sway/sway/config/output.c:1090-1093, tree/arrange.c:306),
        // so smart gaps are re-evaluated here as well.
        let working_area = self.gapped_working_area(&self.options, output_area);
        self.set_view_size(
            scale,
            transform,
            view_size,
            working_area,
            output_area,
            gaps_to_edge(output_area, working_area),
        );
    }

    fn set_view_size(
        &mut self,
        scale: smithay::output::Scale,
        transform: Transform,
        size: Size<f64, Logical>,
        working_area: Rectangle<f64, Logical>,
        output_area: Rectangle<f64, Logical>,
        gaps_to_edge: bool,
    ) {
        let scale_transform_changed = self.transform != transform
            || self.scale.integer_scale() != scale.integer_scale()
            || self.scale.fractional_scale() != scale.fractional_scale();
        if !scale_transform_changed && self.view_size == size && self.working_area == working_area {
            return;
        }

        let fractional_scale_changed = self.scale.fractional_scale() != scale.fractional_scale();

        self.scale = scale;
        self.transform = transform;
        self.view_size = size;
        self.working_area = working_area;

        if fractional_scale_changed {
            // Options need to be recomputed for the new scale.
            self.update_config(self.base_options.clone());
        } else {
            // Pass our existing options as is.
            self.tiling.update_config(
                size,
                working_area,
                gaps_to_edge,
                scale.fractional_scale(),
                self.options.clone(),
            );
            self.floating.update_config(
                size,
                working_area,
                output_area,
                self.output.as_ref().map(|o| o.current_location().to_f64()),
                scale.fractional_scale(),
                self.options.clone(),
            );

            let shadow_config =
                compute_workspace_shadow_config(self.options.overview.workspace_shadow, size);
            self.shadow.update_config(shadow_config);
        }

        self.background_buffer.resize(size);

        if scale_transform_changed {
            for window in self.windows() {
                window.set_preferred_scale_transform(self.scale, self.transform);
            }
        }
    }

    pub fn view_size(&self) -> Size<f64, Logical> {
        self.view_size
    }

    pub fn make_tile(&self, window: W) -> Tile<W> {
        Tile::new(
            window,
            self.view_size,
            self.scale.fractional_scale(),
            self.clock.clone(),
            self.options.clone(),
        )
    }

    pub fn add_tile(
        &mut self,
        tile: Tile<W>,
        target: WorkspaceAddWindowTarget<W>,
        options: AddTileOptions,
    ) {
        let id = tile.window().id().clone();
        self.add_tile_inner(tile, target, options);
        self.arrange_after_map(&id);
    }

    fn add_tile_inner(
        &mut self,
        mut tile: Tile<W>,
        target: WorkspaceAddWindowTarget<W>,
        options: AddTileOptions,
    ) {
        let AddTileOptions {
            activate,
            is_floating,
        } = options;
        self.enter_output_for_window(tile.window());
        tile.restore_to_floating = is_floating;
        // A slot in another workspace's floating stack means nothing here.
        tile.layers.floating_stamp = None;

        match target {
            WorkspaceAddWindowTarget::Auto | WorkspaceAddWindowTarget::Move => {
                let insert = if matches!(target, WorkspaceAddWindowTarget::Move) {
                    InsertTarget::MoveDestination
                } else {
                    InsertTarget::Focused
                };
                // Don't steal focus from an active fullscreen window, unless
                // it is a global one sway no longer tracks after a `layout`
                // wrap (`should_focus`, sway/tree/view.c:707-710).
                let activate = activate.map_smart(|| {
                    !self.is_active_pending_fullscreen() || self.tiling.global_fullscreen_orphaned()
                });
                // A fullscreen floating container is the workspace's fullscreen too, so a
                // tiled view mapped under it is not focused (`should_focus`,
                // sway/tree/view.c:707-710).
                let floating_fullscreen = self.floating.fullscreen_mode();

                // If the tile is pending maximized or fullscreen, open it in the tiling layout,
                // where it can enter those states.
                if is_floating && tile.window().pending_sizing_mode().is_normal() {
                    self.floating.add_tile(tile, activate);
                    // A floating view has no parent, so `view_map` arranges
                    // the workspace (sway/tree/view.c:931-940).
                    self.tiling.arrange_workspace();

                    if activate || self.tiling.is_empty() {
                        self.layer_focus.select_floating();
                    }
                } else {
                    // A new view whose focus-inactive container is inside a
                    // floating group joins that group beside it; only a
                    // focused floating root sends it to the tiling layer
                    // (`view_map`, sway/tree/view.c:849-901). The placement ignores
                    // `should_focus`, so an unfocused (`no_focus`) view joins it too.
                    if matches!(insert, InsertTarget::Focused)
                        && self.floating_is_active()
                        && tile.window().pending_sizing_mode().is_normal()
                        && self.floating.maps_into_focused_group()
                    {
                        self.floating.add_tile_to_focused_group(tile, activate);
                        return;
                    }
                    let activate = activate && floating_fullscreen.is_none();
                    // Only workspace fullscreen sets `workspace->fullscreen`, which limits the
                    // map's `arrange_workspace` to the fullscreen container
                    // (sway/tree/arrange.c:310-316).
                    if floating_fullscreen
                        == Some(crate::layout::tiling_tree::FullscreenMode::Workspace)
                    {
                        self.tiling.enter_floating_fullscreen();
                    }
                    // A fullscreen floating view stays floating in sway.
                    let has_had_tile = self.tiling.has_had_tile();
                    let keeps_workspace_focus = !activate && self.is_workspace_focused();
                    let id = tile.window().id().clone();
                    // From a focused floating view the new view is tiled beside the
                    // most recent view under the focus-inactive tiling container
                    // (sway/tree/view.c:851-866).
                    let insert = match insert {
                        InsertTarget::Focused if self.floating_is_active() => self
                            .tiling
                            .focus_inactive_view_under_focused_split()
                            .map_or(insert, InsertTarget::Node),
                        _ => insert,
                    };
                    self.tiling.add_tile_with_activation(tile, insert, activate);
                    // An unfocused view leaves a focused workspace focused, even as its first
                    // tiled view (sway/tree/view.c:944-957).
                    if keeps_workspace_focus {
                        self.tiling.focus_root_keeping_history();
                    }
                    if is_floating {
                        self.tiling.restore_has_had_tile(has_had_tile);
                        self.keep_floating_csd(&id);
                    }

                    if activate {
                        self.layer_focus.select_tiling();
                    }
                }
            }
            WorkspaceAddWindowTarget::NewColumnAt(col_idx) => {
                let activate = activate.map_smart(|| false);
                let target = self
                    .tiling
                    .iter_depth_first()
                    .filter_map(|(id, node)| {
                        matches!(node, crate::layout::tiling_tree::TreeNode::Leaf { .. })
                            .then_some(id)
                    })
                    .nth(col_idx)
                    .map(InsertTarget::Node)
                    .unwrap_or(InsertTarget::Focused);
                self.tiling.add_tile_with_activation(tile, target, activate);

                if activate {
                    self.layer_focus.select_tiling();
                }
            }
            WorkspaceAddWindowTarget::NextTo(next_to) => {
                // With the workspace itself focused no window is active, so a window placed
                // next to another does not take focus from it.
                let activate = activate.map_smart(|| {
                    self.active_window()
                        .is_some_and(|window| window.id() == next_to)
                });

                let floating_has_window = self.floating.has_window(next_to);

                if is_floating && tile.window().pending_sizing_mode().is_normal() {
                    // Sway centres a dialog on the workspace like any other
                    // floating view, not over its parent
                    // (`container_floating_resize_and_center`,
                    // sway/tree/container.c:848-893).
                    self.floating.add_tile(tile, activate);

                    if activate || self.tiling.is_empty() {
                        self.layer_focus.select_floating();
                    }
                } else if floating_has_window {
                    self.tiling
                        .add_tile_with_activation(tile, InsertTarget::Focused, activate);

                    if activate {
                        self.layer_focus.select_tiling();
                    }
                } else {
                    self.tiling.add_tile_right_of(next_to, tile, activate);

                    if activate {
                        self.layer_focus.select_tiling();
                    }
                }
            }
        }
    }

    fn update_focus_floating_tiling_after_removing(&mut self, removed_from_floating: bool) {
        let floating = self
            .floating
            .tiles()
            .filter_map(|tile| {
                tile.window()
                    .focus_timestamp()
                    .map(|stamp| (stamp, tile.window().id().clone()))
            })
            .max_by_key(|(stamp, _)| *stamp);
        if let Some((_, id)) = &floating {
            self.floating.activate_window_without_raising(id);
        }
        let tiling = self.tiling.active_window().and_then(|window| {
            window
                .focus_timestamp()
                .map(|stamp| (stamp, window.id().clone()))
        });
        match (floating, tiling) {
            // The last tiled window may have left behind floaters that were never focused.
            (None, _) if self.tiling.is_empty() && !self.floating.is_empty() => {
                self.layer_focus.select_floating();
            }
            (None, _) => self.layer_focus.select_tiling(),
            (Some(_), None) => self.layer_focus.select_floating(),
            (Some((floating, _)), Some((tiling, _))) => match floating.cmp(&tiling) {
                std::cmp::Ordering::Greater => self.layer_focus.select_floating(),
                _ if removed_from_floating => self.layer_focus.select_tiling(),
                std::cmp::Ordering::Less => self.layer_focus.select_tiling_with_floaters_raised(),
                std::cmp::Ordering::Equal => self.layer_focus.select_floating(),
            },
        }
    }

    pub fn remove_tile(&mut self, id: &W::Id, transaction: Transaction) -> RemovedTile<W> {
        self.remove_tile_inner(id, transaction, None)
    }

    /// Removes a window that moves to another workspace or the scratchpad, applying sway's
    /// transfer focus rule rather than the close rule.
    pub fn remove_tile_for_transfer(
        &mut self,
        id: &W::Id,
        transaction: Transaction,
    ) -> RemovedTile<W> {
        self.remove_tile_inner(id, transaction, Some(false))
    }

    /// Removes a window that moves to the scratchpad; see
    /// [`TilingTree::remove_tile_for_scratchpad`].
    pub fn remove_tile_for_scratchpad(
        &mut self,
        id: &W::Id,
        transaction: Transaction,
    ) -> RemovedTile<W> {
        self.remove_tile_inner(id, transaction, Some(true))
    }

    /// `transfer` is `None` for a close, else whether the window moves to the scratchpad.
    fn remove_tile_inner(
        &mut self,
        id: &W::Id,
        transaction: Transaction,
        transfer: Option<bool>,
    ) -> RemovedTile<W> {
        let mut from_floating = false;
        let floating_root = self.floating.window_is_floating_root(id);
        // Closing a view while the workspace itself holds the seat focus only refreshes
        // focus_inactive and puts the old focus back on top (`handle_seat_node_destroy`,
        // sway/input/seat.c:316-323), so the workspace stays focused.
        let workspace_was_focused = transfer.is_none() && self.is_workspace_focused();
        let removed_focus = self.floating_is_active()
            && self
                .floating
                .active_window()
                .is_some_and(|window| window.id() == id);
        let keeps_workspace_focus = transfer.is_none()
            && self
                .tiling
                .node_for_window(id)
                .is_some_and(|node| self.tiling.close_keeps_workspace_focus(node));
        // A focused tiled view moved away hands focus to the focus-inactive
        // node under its old parent when that parent survives, which is never
        // a floating view (`seat_get_focus_inactive(old_parent)`,
        // sway/tree/root.c:128-140, sway/commands/move.c:598-608).
        // Only sending a view with a parent to the scratchpad leaves the workspace unarranged
        // (sway/tree/root.c:128-137).
        let had_parent = transfer == Some(true)
            && !self.floating.has_window(id)
            && self
                .tiling
                .parent_of_window(id)
                .is_some_and(|parent| !self.tiling.is_root(parent));
        let keeps_tiling_focus = transfer.is_some()
            && !self.floating_is_active()
            && self
                .tiling
                .active_window()
                .is_some_and(|window| window.id() == id)
            && self.tiling.non_root_parent_for_window(id).is_some();
        // A focused tiled view's close refocuses inside its parents before any floater
        // (sway/input/seat.c:273-286).
        let refocuses_tiled = transfer.is_none()
            && !self.floating_is_active()
            && !self.floating.has_window(id)
            && self
                .tiling
                .active_tile()
                .is_some_and(|tile| tile.window().id() == id)
            && self.tiling.close_refocuses_within_parent(id);
        let removed = if self.floating.has_window(id) {
            from_floating = true;
            self.floating.remove_tile(id, transaction)
        } else {
            let tile = match transfer {
                Some(true) => self.tiling.remove_tile_for_scratchpad(id, transaction),
                Some(false) => self.tiling.remove_tile_for_transfer(id, transaction),
                None => self.tiling.remove_tile(id, transaction),
            }
            .unwrap();
            let is_floating = tile.restore_to_floating;
            RemovedTile {
                tile,
                is_floating,
                floating_working_area: None,
            }
        };

        if let Some(output) = &self.output {
            removed.tile.window().output_leave(output);
        }

        // Detaching a floater refreshes the workspace representation (`container_detach`,
        // sway/tree/container.c:1461-1466), so a workspace that only ever held carried or
        // floating views reports its empty layout from then on.
        if floating_root || !from_floating && removed.is_floating {
            self.tiling.restore_has_had_tile(true);
        }
        self.arrange_after_removal(had_parent);
        self.update_focus_floating_tiling_after_removing(from_floating);
        if keeps_tiling_focus && !self.tiling.is_empty() {
            self.layer_focus.select_tiling();
        }
        if refocuses_tiled && self.floating_is_active() {
            self.layer_focus.select_tiling_with_floaters_raised();
        }
        // The seat refuses a floating view the closing global fullscreen container still
        // obstructs, as it does a tiled one (sway/input/seat.c:1148-1151).
        if keeps_workspace_focus && self.floating_is_active() {
            self.layer_focus.select_tiling_with_floaters_raised();
        }
        if workspace_was_focused && !self.is_workspace_focused() {
            if self.tiling.is_empty() {
                if !self.floating.is_empty() {
                    self.layer_focus.select_tiling_with_floaters_raised();
                }
            } else {
                self.layer_focus.select_tiling();
                self.tiling.focus_root_keeping_history();
            }
        }
        // Removing the focused floating window hands focus to the workspace's
        // focus-inactive node (seat_get_focus_inactive(ws), as in
        // root_scratchpad_hide, sway/tree/root.c:211-229), which is a view
        // whenever the workspace has one. A `focus parent` up to the workspace
        // before the floating window was focused must not leave the tiling
        // focus on the root.
        if removed_focus && !self.floating_is_active() && !keeps_workspace_focus {
            if transfer.is_none() {
                // Closing it focuses the workspace's most recent view, never a
                // container (`handle_seat_node_destroy`, sway/input/seat.c:273-286).
                self.tiling.focus_recent_view();
            } else if self.tiling.root_is_focused() {
                self.tiling.focus_child();
                while self.tiling.focus_child() {}
            }
        }

        removed
    }

    pub fn resolve_default_width(
        &self,
        default_width: Option<Option<PresetSize>>,
        is_floating: bool,
    ) -> Option<PresetSize> {
        match default_width {
            Some(Some(width)) => Some(width),
            Some(None) => None,
            None if is_floating => None,
            None => self.options.layout.default_column_width,
        }
    }

    pub fn resolve_default_height(
        &self,
        default_height: Option<Option<PresetSize>>,
        is_floating: bool,
    ) -> Option<PresetSize> {
        match default_height {
            Some(Some(height)) => Some(height),
            Some(None) => None,
            None if is_floating => None,
            // We don't have a global default at the moment.
            None => None,
        }
    }

    pub fn new_window_size(
        &self,
        width: Option<PresetSize>,
        height: Option<PresetSize>,
        is_floating: bool,
        rules: &ResolvedWindowRules,
        (min_size, max_size): (Size<i32, Logical>, Size<i32, Logical>),
    ) -> Size<i32, Logical> {
        let mut size = if is_floating {
            self.floating.new_window_size(width, height, rules)
        } else {
            self.tiling.new_window_size(height, rules)
        };

        // If the window has a fixed size, or we're picking some fixed size, apply min and max
        // size. This is to ensure that a fixed-size window rule works on open, while still
        // allowing the window freedom to pick its default size otherwise.
        let (min_size, max_size) = rules.apply_min_max_size(min_size, max_size);
        size.w = ensure_min_max_size_maybe_zero(size.w, min_size.w, max_size.w);
        // For scrolling (where height is > 0) only ensure fixed height, since at runtime scrolling
        // will only honor fixed height currently.
        if min_size.h == max_size.h {
            size.h = ensure_min_max_size(size.h, min_size.h, max_size.h);
        } else if size.h > 0 {
            // Also always honor min height, scrolling always does.
            size.h = max(size.h, min_size.h);
        }

        size
    }

    pub fn configure_new_window(
        &self,
        window: &Window,
        width: Option<PresetSize>,
        height: Option<PresetSize>,
        is_floating: bool,
        rules: &ResolvedWindowRules,
    ) {
        window.with_surfaces(|surface, data| {
            send_scale_transform(surface, data, self.scale, self.transform);
        });

        let toplevel = window.toplevel().expect("no x11 support");
        let (min_size, max_size) = with_states(toplevel.wl_surface(), |state| {
            let mut guard = state.cached_state.get::<SurfaceCachedState>();
            let current = guard.current();
            (current.min_size, current.max_size)
        });
        toplevel.with_pending_state(|state| {
            if state.states.contains(xdg_toplevel::State::Fullscreen) {
                let size = self.view_size.to_i32_round();
                let size = rules.apply_max_size(size);
                let size = rules.apply_min_size(size);
                state.size = Some(size);
            } else if state.states.contains(xdg_toplevel::State::Maximized) {
                let size = self.working_area.size.to_i32_round();
                let size = rules.apply_max_size(size);
                let size = rules.apply_min_size(size);
                state.size = Some(size);
            } else {
                let size =
                    self.new_window_size(width, height, is_floating, rules, (min_size, max_size));
                state.size = Some(size);
            }

            if is_floating {
                state.bounds = Some(self.floating.new_window_toplevel_bounds(rules));
            } else {
                state.bounds = Some(self.tiling.new_window_toplevel_bounds(rules));
            }
        });
    }

    /// Moves focus one step in `direction` on whichever layer is active.
    fn focus_direction(&mut self, direction: Direction) -> bool {
        self.with_active_tree(
            |floating| match direction {
                Direction::Left => floating.focus_left(),
                Direction::Right => floating.focus_right(),
                Direction::Up => floating.focus_up(),
                Direction::Down => floating.focus_down(),
            },
            |tiling| tiling.focus_direction(direction),
        )
    }

    pub fn focus_left(&mut self) -> bool {
        self.focus_direction(Direction::Left)
    }

    pub fn focus_right(&mut self) -> bool {
        self.focus_direction(Direction::Right)
    }

    pub fn focus_down(&mut self) -> bool {
        self.focus_direction(Direction::Down)
    }

    pub fn focus_up(&mut self) -> bool {
        self.focus_direction(Direction::Up)
    }

    /// The niri binds that step in `direction` and fall back to `fallback` within a column.
    /// The floating layer has no column, so it takes the plain directional step.
    fn focus_direction_or(
        &mut self,
        direction: Direction,
        fallback: impl FnOnce(&mut TilingTree<W>),
    ) {
        if self.floating_is_active() {
            self.focus_direction(direction);
        } else {
            fallback(&mut self.tiling);
        }
    }

    pub fn focus_down_or_left(&mut self) {
        self.focus_direction_or(Direction::Down, TilingTree::focus_down_or_left);
    }

    pub fn focus_down_or_right(&mut self) {
        self.focus_direction_or(Direction::Down, TilingTree::focus_down_or_right);
    }

    pub fn focus_up_or_left(&mut self) {
        self.focus_direction_or(Direction::Up, TilingTree::focus_up_or_left);
    }

    pub fn focus_up_or_right(&mut self) {
        self.focus_direction_or(Direction::Up, TilingTree::focus_up_or_right);
    }

    pub fn focus_window_top(&mut self) {
        self.with_active_tree(FloatingLayout::focus_topmost, TilingTree::focus_top);
    }

    pub fn focus_window_bottom(&mut self) {
        self.with_active_tree(FloatingLayout::focus_bottommost, TilingTree::focus_bottom);
    }

    pub fn focus_window_down_or_top(&mut self) {
        if !self.focus_down() {
            self.focus_window_top();
        }
    }

    pub fn focus_window_up_or_bottom(&mut self) {
        if !self.focus_up() {
            self.focus_window_bottom();
        }
    }

    /// Moves the focused container one step in `direction` on whichever layer is active.
    /// A floater that is a child of a floating group moves within it; a standalone one
    /// slides across the workspace, which always succeeds.
    fn move_direction(&mut self, direction: Direction) -> bool {
        self.with_active_tree(
            |floating| {
                if floating.move_focused_tree_child(direction).is_none() {
                    match direction {
                        Direction::Left => floating.move_left(),
                        Direction::Right => floating.move_right(),
                        Direction::Up => floating.move_up(),
                        Direction::Down => floating.move_down(),
                    }
                }
                true
            },
            |tiling| {
                tiling
                    .focus()
                    .is_some_and(|id| tiling.move_direction(id, direction))
            },
        )
    }

    pub fn move_left(&mut self) -> bool {
        self.move_direction(Direction::Left)
    }

    pub fn move_right(&mut self) -> bool {
        self.move_direction(Direction::Right)
    }

    pub fn move_down(&mut self) -> bool {
        self.move_direction(Direction::Down)
    }

    pub fn move_up(&mut self) -> bool {
        self.move_direction(Direction::Up)
    }

    pub fn center_window(&mut self, id: Option<&W::Id>) {
        if self.targets_floating(id) {
            self.floating.center_window(id);
        }
    }

    pub fn toggle_width(&mut self, forwards: bool) {
        self.with_active_tree(
            |floating| floating.toggle_window_width(None, forwards),
            |tiling| tiling.toggle_window_width(None, forwards),
        );
    }

    pub fn toggle_full_width(&mut self) {
        if self.floating_is_active() {
            // Leave this unimplemented for now. For good UX, this probably needs moving the tile
            // to be against the left edge of the working area while it is full-width.
            return;
        }
        self.tiling.toggle_full_width();
    }

    pub fn set_window_width(
        &mut self,
        window: Option<&W::Id>,
        change: SizeChange,
        automatic_maximum: Size<i32, Logical>,
    ) -> bool {
        self.with_window_tree(
            window,
            |floating| floating.set_window_width(window, change, true, automatic_maximum),
            |tiling| tiling.set_window_width(window, change),
        )
    }

    pub fn set_window_height(
        &mut self,
        window: Option<&W::Id>,
        change: SizeChange,
        automatic_maximum: Size<i32, Logical>,
    ) -> bool {
        self.with_window_tree(
            window,
            |floating| floating.set_window_height(window, change, true, automatic_maximum),
            |tiling| tiling.set_window_height(window, change),
        )
    }

    pub fn reset_window_height(&mut self, window: Option<&W::Id>) {
        if self.targets_floating(window) {
            return;
        }
        self.tiling.reset_window_height(window);
    }

    pub fn toggle_window_width(&mut self, window: Option<&W::Id>, forwards: bool) {
        self.with_window_tree(
            window,
            |floating| floating.toggle_window_width(window, forwards),
            |tiling| tiling.toggle_window_width(window, forwards),
        );
    }

    pub fn toggle_window_height(&mut self, window: Option<&W::Id>, forwards: bool) {
        self.with_window_tree(
            window,
            |floating| floating.toggle_window_height(window, forwards),
            |tiling| tiling.toggle_window_height(window, forwards),
        );
    }

    pub fn set_fullscreen(&mut self, window: &W::Id, is_fullscreen: bool) {
        self.set_fullscreen_mode(
            window,
            is_fullscreen.then_some(crate::layout::tiling_tree::FullscreenMode::Workspace),
        );
    }

    /// `set_fullscreen` with sway's mode: `fullscreen global` on a floating
    /// view sets `FULLSCREEN_GLOBAL` (sway/commands/fullscreen.c:47-52).
    pub fn set_fullscreen_mode(
        &mut self,
        window: &W::Id,
        mode: Option<crate::layout::tiling_tree::FullscreenMode>,
    ) {
        let is_fullscreen = mode.is_some();
        let mut restore_to_floating = false;
        if self.floating.tree_root_for_window(window).is_some() {
            self.floating.set_window_fullscreen(window, mode);
            return;
        }
        if self.floating.has_window(window) {
            if is_fullscreen {
                restore_to_floating = true;
                let has_had_tile = self.tiling.has_had_tile();
                self.toggle_window_floating(Some(window));
                self.tiling.restore_has_had_tile(has_had_tile);
            } else {
                // Floating windows are never fullscreen, so this is an unfullscreen request for an
                // already unfullscreen window.
                return;
            }
        } else if !is_fullscreen {
            // The window is tiled and we're requesting an unfullscreen. If it is
            // indeed fullscreen (i.e. this isn't a duplicate unfullscreen request), then we may
            // need to unfullscreen into floating.
            // When going from fullscreen to maximized, don't consider restore_to_floating yet.
            if self.tiling.is_pending_fullscreen(window)
                && !self.tiling.is_pending_maximized(window)
            {
                let tile = self
                    .tiling
                    .tiles()
                    .find(|tile| tile.window().id() == window)
                    .unwrap();
                if tile.restore_to_floating {
                    // Unfullscreen and float in one call so it has a chance to notice and request a
                    // (0, 0) size, rather than the scrolling column size.
                    self.toggle_window_floating(Some(window));
                    return;
                }
            }
        }

        // The window need not be in the tiling layout here. Moving a
        // fullscreen window between workspaces can run this after the window
        // has already left, and toggle_window_floating above is not guaranteed
        // to have placed it in tiling either. Unwrapping crashed the
        // compositor; there is simply nothing to fullscreen.
        let Some(tile) = self
            .tiling
            .tiles()
            .find(|tile| tile.window().id() == window)
        else {
            return;
        };
        let was_normal = tile.window().pending_sizing_mode().is_normal();

        if let Some(id) = self.tiling.node_for_window(window) {
            self.tiling.set_node_fullscreen(id, mode);
            if restore_to_floating {
                // Sway keeps a fullscreen floating view in the floating list
                // and arranges only it (sway/tree/container.c:1186-1218,
                // sway/tree/arrange.c:310-316), so it takes no share of the
                // tiled split.
                self.tiling.mark_fullscreen_arrived_and_relayout();
            }
        }

        // When going from normal to fullscreen, remember if we should unfullscreen to floating.
        // A tile that arrived from another workspace already carries that answer
        // (`restore_to_floating` from `add_tile`); only a window leaving the
        // floating layer here sets it, and only a tiled one clears it.
        let Some(tile) = self
            .tiling
            .tiles_mut()
            .find(|tile| tile.window().id() == window)
        else {
            return;
        };
        if was_normal && !tile.window().pending_sizing_mode().is_normal() {
            tile.restore_to_floating |= restore_to_floating;
            if restore_to_floating {
                // Sway fullscreens the view in the floating list and arranges
                // only it, so its tiled siblings keep their boxes
                // (`container_fullscreen_workspace`, sway/tree/container.c;
                // `arrange_workspace`, sway/tree/arrange.c:310-316).
                self.tiling.mark_fullscreen_arrived();
            }
        }
        if restore_to_floating {
            self.keep_floating_csd(window);
        }
    }

    /// A fullscreen floating view stays in `ws->floating` in sway, so a CSD
    /// view keeps its stored `csd` border while swayward parks it in the
    /// tiling tree (container_set_floating, sway/tree/container.c:955-965).
    fn keep_floating_csd(&mut self, window: &W::Id) {
        if let Some(tile) = self
            .tiling
            .tiles_mut()
            .find(|tile| tile.window().id() == window)
        {
            tile.set_sway_csd_floating(true);
        }
    }

    pub fn toggle_fullscreen(&mut self, window: &W::Id) {
        let tile = self
            .tiles()
            .find(|tile| tile.window().id() == window)
            .unwrap();
        let current = tile.window().pending_sizing_mode().is_fullscreen();
        self.set_fullscreen(window, !current);
    }

    pub fn set_maximized(&mut self, window: &W::Id, maximize: bool) {
        let mut restore_to_floating = false;
        if self.floating.has_window(window) {
            if maximize {
                restore_to_floating = true;
                self.toggle_window_floating(Some(window));
            } else {
                // Floating windows are never maximized, so this is an unmaximize request for an
                // already unmaximized window.
                return;
            }
        } else if !maximize {
            // The window is tiled and we're requesting to unmaximize. If it is
            // indeed maximized (i.e. this isn't a duplicate unmaximize request), then we may
            // need to unmaximize into floating.
            let tile = self
                .tiling
                .tiles()
                .find(|tile| tile.window().id() == window)
                .unwrap();
            // The tile cannot unmaximize into fullscreen (pending_sizing_mode() will be fullscreen
            // in that case and not maximized), so this check works.
            if tile.window().pending_sizing_mode().is_maximized() && tile.restore_to_floating {
                // Unmaximize and float in one call so it has a chance to notice and request a
                // (0, 0) size, rather than the scrolling column size.
                self.toggle_window_floating(Some(window));
                return;
            }
        }

        let tile = self
            .tiling
            .tiles()
            .find(|tile| tile.window().id() == window)
            .unwrap();
        let was_normal = tile.window().pending_sizing_mode().is_normal();

        self.tiling.set_maximized(window, maximize);

        // When going from normal to maximized, remember if we should unmaximize to floating.
        let tile = self
            .tiling
            .tiles_mut()
            .find(|tile| tile.window().id() == window)
            .unwrap();
        if was_normal && !tile.window().pending_sizing_mode().is_normal() {
            tile.restore_to_floating = restore_to_floating;
        }
    }

    pub fn toggle_maximized(&mut self, window: &W::Id) {
        // Pending maximize is compositor-side state and remains meaningful while fullscreen.
        let current = self.tiling.is_pending_maximized(window);

        self.set_maximized(window, !current);
    }

    pub fn toggle_window_floating(&mut self, id: Option<&W::Id>) {
        let active_id = self.active_window().map(|win| win.id().clone());
        // With the workspace itself focused no view is the seat focus, so the change keeps
        // the workspace focused (`set_focus = focus == container`,
        // sway/tree/container.c:946-949).
        let workspace_focused = self.is_workspace_focused();
        // A named view is the seat focus only when focus sits on the view itself: with a split
        // focused, `active_window` is that split's focus-inactive view, which sway does not
        // treat as `focus == container` (sway/tree/container.c:946-949).
        let focus_is_view = self.floating_is_active() || self.tiling.active_tile().is_some();
        let target_is_active = !workspace_focused
            && id.is_none_or(|id| focus_is_view && Some(id) == active_id.as_ref());
        let Some(id) = id.cloned().or(active_id) else {
            return;
        };

        if let Some(root) = self.floating.tree_root_for_window(&id) {
            self.set_container_floating(root, false);
            return;
        }

        let render_pos = self
            .tiles_with_render_positions()
            .find_map(|(tile, pos, _)| (*tile.window().id() == id).then_some(pos))
            .unwrap_or_default();

        if self.floating.has_window(&id) {
            self.tile_floating_window(&id, target_is_active);
        } else {
            self.float_tiled_window(&id, target_is_active, workspace_focused, render_pos);
        }

        if let Some((tile, new_render_pos)) = self
            .tiles_with_render_positions_mut(false)
            .find(|(tile, _)| *tile.window().id() == id)
        {
            tile.animate_move_from(render_pos - new_render_pos);
        }
    }

    /// Returns floating view `id` to the tiling tree, into the parent it remembers when
    /// that container is still there (`container_set_floating`,
    /// sway/tree/container.c:976-1011).
    fn tile_floating_window(&mut self, id: &W::Id, target_is_active: bool) {
        let mut removed = self.floating.remove_tile(id, Transaction::new());
        // The view is tiled now: a later move must not re-float it from the
        // flag its floating map left behind (`container_move_to_workspace`
        // tests `container_is_floating`, sway/commands/move.c:204-232).
        removed.tile.restore_to_floating = false;
        let rank = removed.tile.layers.tiling_focus_rank;
        let parent = removed.tile.layers.tiling_parent;
        if let Some(parent) = parent.filter(|parent| self.tiling.contains(*parent)) {
            self.tiling
                .add_tile_to_existing_parent(removed.tile, parent, target_is_active);
        } else {
            self.tiling.add_tile_with_activation(
                removed.tile,
                InsertTarget::Focused,
                target_is_active,
            );
        }
        if let Some(rank) = rank {
            self.tiling.restore_focus_rank(id, rank);
        }
        if target_is_active || self.floating.is_empty() {
            self.layer_focus.select_tiling();
        }
    }

    /// Floats tiled view `id`, remembering the tiling slot it leaves so a later unfloat can
    /// put it back. `render_pos` is where the tile was before the move.
    fn float_tiled_window(
        &mut self,
        id: &W::Id,
        target_is_active: bool,
        workspace_focused: bool,
        render_pos: Point<f64, Logical>,
    ) {
        let rank = self.tiling.focus_rank_for_window(id);
        let parent = self.tiling.non_root_parent_for_window(id);
        // A fullscreen floating view only passes through the tiling tree; sway keeps it in
        // `ws->floating`, so leaving fullscreen moves no focus
        // (`container_fullscreen_disable`, sway/tree/container.c:1246-1272).
        let was_floating = self.tiling.is_pending_fullscreen(id)
            && self
                .tiling
                .tiles()
                .any(|tile| tile.window().id() == id && tile.restore_to_floating);
        // A view a `for_window` rule floats while it maps was never the seat focus:
        // sway runs criteria before it focuses the view (sway/tree/view.c:943-956),
        // so `set_focus` is false and the old parent keeps its place.
        let never_focused = self
            .tiling
            .tiles()
            .any(|tile| tile.window().id() == id && tile.window().focus_timestamp().is_none());
        // Only a move that is really the seat's focused view leaving the tiling tree
        // disturbs the tree's focus order.
        let moves_focus = target_is_active && !was_floating && !never_focused;
        if moves_focus {
            self.tiling.remember_entries_of_departing(id);
        }
        let mut tile = if parent.is_some() {
            self.tiling.remove_tile_without_transaction(id).unwrap()
        } else if moves_focus && self.tiling.float_leaves_workspace_level(id) {
            self.tiling.remove_tile_keeping_focus_order(id).unwrap()
        } else if moves_focus {
            self.tiling.remove_tile_reaping_singletons(id).unwrap()
        } else {
            self.tiling.remove_tile(id, Transaction::new()).unwrap()
        };
        // Floating the focused view raises its old parent to the tiling layer's
        // focus-inactive node (`container_set_floating`, sway/tree/container.c:969-973).
        if let Some(parent) = parent.filter(|parent| moves_focus && self.tiling.contains(*parent)) {
            let stamp = tile.window().focus_timestamp();
            self.tiling.set_focus_raised_by_departed(parent, stamp);
        }
        tile.layers.tiling_focus_rank = rank;
        tile.layers.tiling_parent = parent;
        tile.stop_move_animations();

        self.adopt_natural_floating_size(&mut tile);
        self.adopt_default_floating_pos(&mut tile, render_pos);

        self.floating.add_tile(tile, target_is_active);
        if target_is_active {
            self.layer_focus.select_floating();
        } else if workspace_focused && self.tiling.is_empty() {
            self.layer_focus.select_tiling_with_floaters_raised();
        }
    }

    /// Gives a tile with no remembered floating size the one sway floats it at.
    ///
    /// Sway floats the natural size clamped by `floating_minimum_size` and
    /// `floating_maximum_size` alone (`floating_natural_resize`,
    /// sway/tree/container.c:833-847), and keeps that content box until a commit changes
    /// the client's geometry (`handle_commit`, sway/desktop/xdg_shell.c:313-335). A client
    /// still at its map geometry commits nothing new, so a 1x1 view floats as 75x50.
    fn adopt_natural_floating_size(&self, tile: &mut Tile<W>) {
        let natural_size = tile.window().natural_size();
        if tile.layers.floating_window_size.is_some()
            || !tile.window().pending_sizing_mode().is_normal()
            || natural_size.w <= 0
            || natural_size.h <= 0
        {
            return;
        }
        let (minimum, maximum) = crate::layout::floating_tree::floating_constraints(
            self.options.layout.floating_minimum_size,
            self.options.layout.floating_maximum_size,
            self.view_size,
        );
        let content = Size::<f64, Logical>::from((
            f64::from(natural_size.w).min(maximum.w).max(minimum.w),
            f64::from(natural_size.h).min(maximum.h).max(minimum.h),
        ));
        if content != natural_size.to_f64() && tile.window().size() == natural_size {
            tile.layers.floating_window_size = Some(content.to_i32_round());
            tile.set_floating_content(content);
        } else if natural_size.w > 1 && natural_size.h > 1 {
            tile.layers.floating_window_size = Some(natural_size);
        }
    }

    /// Comes up with a default floating position close to the tile's old one, for a tile
    /// that remembers neither a position nor a size. A view floated at its natural size is
    /// centered by the floating layout, as sway does
    /// (`container_floating_resize_and_center`, sway/tree/container.c:850-894).
    fn adopt_default_floating_pos(&self, tile: &mut Tile<W>, render_pos: Point<f64, Logical>) {
        if self.floating.stored_or_default_tile_pos(tile).is_some()
            || tile.layers.floating_window_size.is_some()
        {
            return;
        }
        let offset = Point::from((50., 50.));
        let pos = if self.tiling.is_empty() {
            let size = tile.tile_size().to_point();
            (self.view_size.to_point() - size).downscale(2.)
        } else {
            self.floating
                .clamp_within_working_area(render_pos + offset, tile.tile_size())
        };
        tile.layers.floating_pos = Some(self.floating.logical_to_size_frac(pos));
    }

    pub fn set_window_floating(&mut self, id: Option<&W::Id>, floating: bool) {
        if self.targets_floating(id) == floating {
            return;
        }

        self.toggle_window_floating(id);
    }

    pub fn focus_floating(&mut self) {
        let recent = self
            .floating
            .tiles()
            .filter_map(|tile| {
                tile.window()
                    .focus_timestamp()
                    .map(|stamp| (stamp, tile.window().id().clone()))
            })
            .max_by_key(|(stamp, _)| *stamp)
            .map(|(_, id)| id);
        if let Some(recent) = recent {
            self.floating.activate_window_without_raising(&recent);
            self.layer_focus.select_floating();
        }
    }

    pub fn focus_tiling(&mut self) {
        let recent = self
            .tiling
            .tiles()
            .filter_map(|tile| {
                tile.window()
                    .focus_timestamp()
                    .map(|stamp| (stamp, tile.window().id().clone()))
            })
            .max_by_key(|(stamp, _)| *stamp)
            .map(|(_, id)| id);
        if let Some(recent) = recent {
            self.tiling.activate_window(&recent);
            self.layer_focus.select_tiling();
        }
    }

    pub fn switch_focus_floating_tiling(&mut self) {
        if self.floating.is_empty() {
            // If floating is empty, keep focus on tiling.
            return;
        } else if self.tiling.is_empty() {
            // If floating isn't empty but tiling is, keep focus on floating.
            return;
        }

        if self.floating_is_active() {
            self.layer_focus.select_tiling();
        } else {
            self.layer_focus.select_floating();
        }
    }

    pub fn move_floating_window(
        &mut self,
        id: Option<&W::Id>,
        x: PositionChange,
        y: PositionChange,
        animate: bool,
    ) {
        if self.targets_floating(id) {
            self.floating.move_window(id, x, y, animate);
        } else {
            // If the target tile isn't floating, set its stored floating position.
            let tile = if let Some(id) = id {
                self.tiling
                    .tiles_mut()
                    .find(|tile| tile.window().id() == id)
                    .unwrap()
            } else if let Some(tile) = self.tiling.active_tile_mut() {
                tile
            } else {
                return;
            };

            let pos = self.floating.stored_or_default_tile_pos(tile);

            // If there's no stored floating position, we can only set both components at once, not
            // adjust.
            let pos = pos.or_else(|| {
                (matches!(
                    x,
                    PositionChange::SetFixed(_) | PositionChange::SetProportion(_)
                ) && matches!(
                    y,
                    PositionChange::SetFixed(_) | PositionChange::SetProportion(_)
                ))
                .then_some(Point::default())
            });

            let Some(mut pos) = pos else {
                return;
            };

            let working_area = self.floating.working_area();
            let available_width = working_area.size.w;
            let available_height = working_area.size.h;
            let working_area_loc = working_area.loc;

            pos.x = apply_position_change(pos.x, x, available_width, working_area_loc.x);
            pos.y = apply_position_change(pos.y, y, available_height, working_area_loc.y);

            let pos = self.floating.logical_to_size_frac(pos);
            tile.layers.floating_pos = Some(pos);
        }
    }

    pub fn has_windows(&self) -> bool {
        self.windows().next().is_some()
    }

    pub fn has_window(&self, window: &W::Id) -> bool {
        self.tiling.has_window(window) || self.floating.has_window(window)
    }

    pub fn find_wl_surface(&self, wl_surface: &WlSurface) -> Option<&W> {
        self.windows().find(|win| win.is_wl_surface(wl_surface))
    }

    pub fn find_wl_surface_mut(&mut self, wl_surface: &WlSurface) -> Option<&mut W> {
        self.windows_mut().find(|win| win.is_wl_surface(wl_surface))
    }

    pub fn tiles_with_render_positions(
        &self,
    ) -> impl Iterator<Item = (&Tile<W>, Point<f64, Logical>, bool)> {
        // A hit on a floater need not compute any tiled geometry.
        let tiling = std::iter::once(&self.tiling).flat_map(|t| t.tiles_with_render_positions());

        let floating = self.floating.tiles_with_render_positions();
        let visible = self.is_floating_visible();
        let floating = floating.map(move |(tile, pos)| (tile, pos, visible));

        floating.chain(tiling)
    }

    pub fn tiles_with_render_positions_mut(
        &mut self,
        round: bool,
    ) -> impl Iterator<Item = (&mut Tile<W>, Point<f64, Logical>)> {
        let scrolling = self.tiling.tiles_with_render_positions_mut(round);
        let floating = self.floating.tiles_with_render_positions_mut(round);
        floating.chain(scrolling)
    }

    pub fn tiles_with_ipc_layouts(&self) -> impl Iterator<Item = (&Tile<W>, WindowLayout)> {
        let scrolling = self.tiling.tiles_with_ipc_layouts();
        let floating = self.floating.tiles_with_ipc_layouts();
        floating.chain(scrolling)
    }

    pub fn active_window_visual_rectangle(&self) -> Option<Rectangle<f64, Logical>> {
        if self.floating_is_active() {
            self.floating.active_window_visual_rectangle()
        } else {
            self.tiling.active_window_visual_rectangle()
        }
    }

    pub fn popup_target_rect(&self, window: &W::Id) -> Option<Rectangle<f64, Logical>> {
        if self.floating.has_window(window) {
            self.floating.popup_target_rect(window)
        } else {
            self.tiling.popup_target_rect(window)
        }
    }
}

mod fullscreen;
mod identity;
mod ipc;
mod layer_focus;
mod output_priority;
mod rendering;
mod scratchpad;
mod sticky;
mod tree_commands;

pub use identity::SwayIdentity;
pub use sticky::{StickyCarry, StickyRemap};

impl<W: LayoutElement> Workspace<W> {
    pub fn store_unmap_snapshot_if_empty(
        &mut self,
        renderer: &mut GlesRenderer,
        xray: Option<&mut Xray>,
        xray_has_blocked_out_layers: bool,
        xray_pos: XrayPos,
        window: &W::Id,
    ) {
        let view_size = self.view_size();
        for (tile, tile_pos) in self.tiles_with_render_positions_mut(false) {
            if tile.window().id() == window {
                let view_pos = Point::from((-tile_pos.x, -tile_pos.y));
                let view_rect = Rectangle::new(view_pos, view_size);
                tile.update_render_elements(false, view_rect);
                let xray_pos = xray_pos.offset(tile_pos);
                tile.store_unmap_snapshot_if_empty(
                    renderer,
                    xray,
                    xray_has_blocked_out_layers,
                    xray_pos,
                );
                return;
            }
        }
    }

    pub fn clear_unmap_snapshot(&mut self, window: &W::Id) {
        for tile in self.tiles_mut() {
            if tile.window().id() == window {
                let _ = tile.take_unmap_snapshot();
                return;
            }
        }
    }

    pub fn start_close_animation_for_window(
        &mut self,
        renderer: &mut GlesRenderer,
        window: &W::Id,
        blocker: TransactionBlocker,
    ) {
        if self.floating.has_window(window) {
            self.floating
                .start_close_animation_for_window(renderer, window, blocker);
        } else {
            self.tiling
                .start_close_animation_for_window(renderer, window, blocker);
        }
    }

    pub fn start_close_animation_for_tile(
        &mut self,
        renderer: &mut GlesRenderer,
        snapshot: TileRenderSnapshot,
        tile_size: Size<f64, Logical>,
        tile_pos: Point<f64, Logical>,
        blocker: TransactionBlocker,
    ) {
        self.floating
            .start_close_animation_for_tile(renderer, snapshot, tile_size, tile_pos, blocker);
    }

    pub fn start_open_animation(&mut self, id: &W::Id) -> bool {
        self.tiling.start_open_animation(id) || self.floating.start_open_animation(id)
    }

    pub fn window_under(&self, pos: Point<f64, Logical>) -> Option<(&W, HitType)> {
        // This logic is consistent with tiles_with_render_positions().
        if self.is_floating_visible() {
            if let Some(rv) = self.floating.window_under(pos) {
                return Some(rv);
            }
        }

        self.tiling.window_under(pos)
    }

    /// The floating-group view under `pos`, with its tile, the tile's position and the
    /// group root.
    fn floating_group_tile_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(&Tile<W>, Point<f64, Logical>, NodeId)> {
        let (window, _) = self.window_under(pos)?;
        let root = self.floating.tree_root_for_window(window.id())?;
        let (tile, tile_pos, _) = self
            .floating
            .tree(root)?
            .tiles_with_render_positions()
            .find(|(tile, _, visible)| *visible && tile.window().id() == window.id())?;
        Some((tile, tile_pos, root))
    }

    pub fn resize_edges_under(&self, pos: Point<f64, Logical>) -> Option<ResizeEdge> {
        // A modifier resize on a view in a floating group picks the quadrant of the
        // toplevel floating ancestor (sway/input/seatop_default.c:476-487).
        if let Some((_, _, root)) = self.floating_group_tile_under(pos) {
            let rect = self.floating.tree_rect(root)?;
            let mut edges = if pos.x > rect.loc.x + rect.size.w / 2. {
                ResizeEdge::RIGHT
            } else {
                ResizeEdge::LEFT
            };
            edges |= if pos.y > rect.loc.y + rect.size.h / 2. {
                ResizeEdge::BOTTOM
            } else {
                ResizeEdge::TOP
            };
            return Some(edges);
        }
        self.tiles_with_render_positions()
            .find_map(|(tile, tile_pos, visible)| {
                // This logic should be consistent with window_under() in when it returns Some vs.
                // None.
                if !visible {
                    return None;
                }

                let pos_within_tile = pos - tile_pos;

                if tile.hit(pos_within_tile).is_some() {
                    let size = tile.tile_size().to_f64();

                    // Sway's modifier resize picks the corner of the quadrant
                    // under the pointer, split at the strict half
                    // (`sway/sway/input/seatop_default.c:413-417,477-481`).
                    let mut edges = if pos_within_tile.x > size.w / 2. {
                        ResizeEdge::RIGHT
                    } else {
                        ResizeEdge::LEFT
                    };
                    edges |= if pos_within_tile.y > size.h / 2. {
                        ResizeEdge::BOTTOM
                    } else {
                        ResizeEdge::TOP
                    };
                    return Some(edges);
                }

                None
            })
    }

    /// The topmost window under `pos` and the border edges a plain left drag
    /// resizes there, following sway's `find_resize_edge`
    /// (`sway/sway/input/seatop_default.c:111-118`): floating windows resize
    /// from any border edge, tiled windows only from an edge shared with a
    /// sibling.
    pub fn border_resize_edges_under(&self, pos: Point<f64, Logical>) -> Option<(&W, ResizeEdge)> {
        // A view in a floating group is not floating itself (`container_is_floating`,
        // sway/tree/container.c:1041-1050), so only an edge it shares with a sibling inside
        // the group resizes. The group's outer edges are external: a container without a
        // view has no border to grab (sway/tree/container.c:47,88-94), so they resize nothing.
        if let Some((tile, tile_pos, root)) = self.floating_group_tile_under(pos) {
            let pos_within_tile = pos - tile_pos;
            if !matches!(tile.hit(pos_within_tile)?, HitType::Activate { .. }) {
                return None;
            }
            let edges = tile.border_edges_at(pos_within_tile);
            let window = tile.window();
            let tree = self.floating.tree(root)?;
            let resizable = if self.floating.window_is_tree_root(window.id()) {
                !edges.is_empty()
            } else {
                tree.is_internal_edge(window.id(), edges)
            };
            return resizable.then_some((window, edges));
        }
        let (tile, pos_within_tile, hit) =
            self.tiles_with_render_positions()
                .find_map(|(tile, tile_pos, visible)| {
                    // Consistent with window_under(): the first visible hit wins.
                    if !visible {
                        return None;
                    }
                    let pos_within_tile = pos - tile_pos;
                    let hit = tile.hit(pos_within_tile)?;
                    Some((tile, pos_within_tile, hit))
                })?;
        // The client surface keeps its own clicks.
        if !matches!(hit, HitType::Activate { .. }) {
            return None;
        }
        let edges = tile.border_edges_at(pos_within_tile);
        if edges.is_empty() {
            return None;
        }
        let window = tile.window();
        if !self.floating.has_window(window.id())
            && !self.tiling.is_internal_edge(window.id(), edges)
        {
            return None;
        }
        Some((window, edges))
    }

    /// The tiled window and edge a plain left press in the gap at `pos`
    /// resizes, for `input { gap-resize }`. Sway has no such handle: its gaps
    /// belong to the workspace. The rules are its border drag's
    /// (`sway/sway/input/seatop_default.c:111-118`): only an edge shared
    /// with a sibling counts, so outer gaps never resize.
    pub fn gap_resize_edges_under(&self, pos: Point<f64, Logical>) -> Option<(&W, ResizeEdge)> {
        let gap = self.options.layout.gaps;
        if gap <= 0. || self.window_under(pos).is_some() {
            return None;
        }
        self.tiling
            .tiles_with_render_positions()
            .filter(|(tile, _, visible)| *visible && tile.sizing_mode().is_normal())
            .find_map(|(tile, tile_pos, _)| {
                let size = tile.tile_size();
                let grown = Rectangle::new(
                    tile_pos - Point::from((gap, gap)),
                    size + Size::from((gap * 2., gap * 2.)),
                );
                if !grown.contains(pos) {
                    return None;
                }
                let local = pos - tile_pos;
                // One edge per press, and only the edge the point lies
                // beyond: a gap corner between four windows resizes nothing.
                let edges = [
                    (local.x < 0., ResizeEdge::LEFT),
                    (local.x >= size.w, ResizeEdge::RIGHT),
                    (local.y < 0., ResizeEdge::TOP),
                    (local.y >= size.h, ResizeEdge::BOTTOM),
                ];
                let mut beyond = edges.iter().filter(|(hit, _)| *hit).map(|(_, edge)| *edge);
                let edge = beyond.next()?;
                if beyond.next().is_some() {
                    return None;
                }
                let window = tile.window();
                self.tiling
                    .is_internal_edge(window.id(), edge)
                    .then_some((window, edge))
            })
    }

    pub fn update_window(&mut self, window: &W::Id, serial: Option<Serial>) {
        if !self.floating.update_window(window, serial) {
            self.tiling.update_window(window, serial);
        }
    }

    /// Sway's `workspace_add_gaps` (sway/sway/tree/workspace.c:1007-1031):
    /// `smart_gaps on` with one visible container drops every gap, and
    /// `inverse_outer` with several drops only the outer part; the inner gap
    /// is otherwise always added to each edge.
    fn gapped_working_area(
        &self,
        options: &Options,
        output_area: Rectangle<f64, Logical>,
    ) -> Rectangle<f64, Logical> {
        let layout = &options.layout;
        let single = || self.tiling.visible_window_count() == 1;
        match layout.smart_gaps {
            swayward_config::SmartGaps::On if single() => output_area,
            swayward_config::SmartGaps::InverseOuter if !single() => {
                apply_outer_gaps(output_area, Default::default(), layout.gaps)
            }
            _ => apply_outer_gaps(output_area, layout.outer_gaps, layout.gaps),
        }
    }

    pub fn refresh(&mut self, is_active: bool, is_focused: bool) {
        // Sway re-runs `workspace_add_gaps` on every arrange, so a view leaving
        // or entering the tiling layer re-evaluates smart gaps.
        if self.options.layout.smart_gaps != swayward_config::SmartGaps::Off {
            let output_area = self
                .output
                .as_ref()
                .map(compute_working_area)
                .unwrap_or_else(|| Rectangle::from_size(self.view_size));
            if self.gapped_working_area(&self.options, output_area) != self.working_area {
                self.update_config(self.base_options.clone());
            }
        }
        self.sync_floating_arrange();
        // A floating split took the fullscreen mode from a view parked in the tiling tree
        // (`split_fullscreen_floating`); once it ends, sway arranges the whole workspace.
        if self.floating.fullscreen_window().is_none() {
            self.tiling.forget_floating_fullscreen();
        }
        // A group that gave the workspace fullscreen to a tiled container is arranged again
        // once that fullscreen ends.
        if self.fullscreen_window().is_none() {
            self.floating.forget_yielded_fullscreen();
        }
        self.tiling
            .refresh(is_active && !self.floating_is_active(), is_focused);
        self.floating
            .refresh(is_active && self.floating_is_active(), is_focused);
        if let Some(output) = &self.output {
            let origin = output.current_location().to_f64();
            let frozen = self.fullscreen_window().is_some();
            self.floating.refresh_ipc_anchors(origin, frozen);
        }
    }

    pub fn is_urgent(&self) -> bool {
        self.windows().any(|win| win.is_urgent())
    }

    pub fn activate_window(&mut self, window: &W::Id) -> bool {
        if self.floating.activate_window(window) {
            self.layer_focus.select_floating();
            true
        } else if self.tiling.activate_window(window) {
            self.layer_focus.select_tiling();
            true
        } else {
            false
        }
    }

    pub fn activate_window_without_raising(&mut self, window: &W::Id) -> bool {
        if self.floating.activate_window_without_raising(window) {
            self.layer_focus.select_floating();
            true
        } else if self.tiling.activate_window(window) {
            self.layer_focus.select_tiling_without_lowering_floaters();
            true
        } else {
            false
        }
    }

    pub(super) fn scrolling_insert_position(&self, pos: Point<f64, Logical>) -> InsertPosition {
        match self.tiling.tiled_drop_target(pos) {
            Some((target, edge)) if edge.is_empty() => InsertPosition::SwapWith(target),
            Some((target, edge)) => InsertPosition::InsertAt(target, edge),
            None => InsertPosition::NewColumn(self.tiling.windows().count()),
        }
    }

    pub(super) fn insert_hint_area(
        &self,
        position: InsertPosition,
    ) -> Option<Rectangle<f64, Logical>> {
        match position {
            InsertPosition::NewColumn(index) => {
                let positions = self
                    .tiling
                    .tiles_with_render_positions()
                    .collect::<Vec<_>>();
                let x = positions
                    .get(index)
                    .map(|(_, pos, _)| pos.x)
                    .or_else(|| {
                        positions
                            .last()
                            .map(|(tile, pos, _)| pos.x + tile.tile_size().w)
                    })
                    .unwrap_or(self.working_area.loc.x);
                Some(Rectangle::new(
                    Point::from((x - self.options.layout.gaps / 2., self.working_area.loc.y)),
                    Size::from((self.options.layout.gaps.max(2.), self.working_area.size.h)),
                ))
            }
            InsertPosition::InsertAt(target, edge) => {
                let mut rect = self.tiling.node_geometry(target)?;
                let thickness = rect.size.w.min(rect.size.h) * 0.3;
                if edge == ResizeEdge::LEFT {
                    rect.size.w = thickness;
                } else if edge == ResizeEdge::RIGHT {
                    rect.loc.x += rect.size.w - thickness;
                    rect.size.w = thickness;
                } else if edge == ResizeEdge::TOP {
                    rect.size.h = thickness;
                } else {
                    rect.loc.y += rect.size.h - thickness;
                    rect.size.h = thickness;
                }
                Some(rect)
            }
            InsertPosition::SwapWith(target) => self.tiling.node_geometry(target),
            InsertPosition::Floating => None,
        }
    }

    /// The tiling tree has no view offset to scroll, so these keep niri's gesture plumbing
    /// compiling while never starting or reporting a gesture.
    pub fn view_offset_gesture_begin(&mut self, _is_touchpad: bool) {}

    pub fn view_offset_gesture_update(
        &mut self,
        _delta_x: f64,
        _timestamp: Duration,
        _is_touchpad: bool,
    ) -> Option<bool> {
        None
    }

    pub fn view_offset_gesture_end(&mut self, _is_touchpad: Option<bool>) -> bool {
        false
    }

    /// The tiling tree has no view to scroll while dragging near an output edge, so the
    /// per-workspace part of niri's DnD edge scroll is a no-op; the monitor-level workspace
    /// scroll in Monitor::dnd_scroll_gesture_* is real.
    pub fn dnd_scroll_gesture_begin(&mut self) {}

    pub fn dnd_scroll_gesture_scroll(&mut self, _pos: Point<f64, Logical>, _speed: f64) -> bool {
        false
    }

    pub fn dnd_scroll_gesture_end(&mut self) {}

    pub fn interactive_resize_begin(&mut self, window: W::Id, edges: ResizeEdge) -> bool {
        if self.floating.has_window(&window) {
            self.floating.interactive_resize_begin(window, edges)
        } else {
            self.tiling.interactive_resize_begin(window, edges)
        }
    }

    pub fn interactive_resize_update(
        &mut self,
        window: &W::Id,
        delta: Point<f64, Logical>,
    ) -> bool {
        if self.floating.has_window(window) {
            self.floating.interactive_resize_update(window, delta)
        } else {
            self.tiling.interactive_resize_update(window, delta)
        }
    }

    pub fn interactive_resize_end(&mut self, window: Option<&W::Id>) {
        if let Some(window) = window {
            if self.floating.has_window(window) {
                self.floating.interactive_resize_end(Some(window));
            } else {
                self.tiling.interactive_resize_end(Some(window));
            }
        } else {
            self.floating.interactive_resize_end(None);
            self.tiling.interactive_resize_end(None);
        }
    }

    pub fn floating_is_active(&self) -> bool {
        self.layer_focus.is_floating()
    }

    pub fn is_workspace_focused(&self) -> bool {
        self.layer_focus.layer(&self.tiling) == LayerFocus::Workspace
    }

    pub fn floating_logical_to_size_frac(
        &self,
        logical_pos: Point<f64, Logical>,
    ) -> Point<f64, SizeFrac> {
        self.floating.logical_to_size_frac(logical_pos)
    }

    pub fn adjust_floating_tree_size(
        &mut self,
        root: NodeId,
        edge: Option<ResizeEdge>,
        horizontal: bool,
        amount: i32,
        automatic_maximum: Size<f64, Logical>,
    ) -> bool {
        self.floating
            .adjust_tree_size(root, edge, horizontal, amount, automatic_maximum)
    }

    /// See [`FloatingLayout::tree_root_resize_begin`].
    pub fn floating_tree_resize_begin(
        &mut self,
        window: W::Id,
        edges: ResizeEdge,
        automatic_maximum: Size<f64, Logical>,
    ) -> bool {
        self.floating
            .tree_root_resize_begin(window, edges, automatic_maximum)
    }

    /// The tiling tree of the floating group rooted at `root`, for commands
    /// that address a split nested inside the group.
    pub fn floating_tree_mut(&mut self, root: NodeId) -> Option<&mut TilingTree<W>> {
        self.floating.tree_mut(root)
    }

    pub fn set_floating_tree_size(
        &mut self,
        root: NodeId,
        width: Option<f64>,
        height: Option<f64>,
        automatic_maximum: Size<f64, Logical>,
    ) -> bool {
        self.floating
            .set_tree_size(root, width, height, automatic_maximum)
    }

    pub fn working_area(&self) -> Rectangle<f64, Logical> {
        self.working_area
    }

    pub fn layout_config(&self) -> Option<&swayward_config::LayoutPart> {
        self.layout_config.as_ref()
    }

    pub fn tiling(&self) -> &TilingTree<W> {
        &self.tiling
    }

    /// Direct access to the tiling tree.
    ///
    /// Call tree operations through this rather than adding a `Workspace`
    /// forwarder. Keep a `Workspace` wrapper only when it also maintains
    /// workspace state: layer focus, output enter/leave for moved
    /// windows, or option refreshes such as smart gaps.
    pub fn tiling_mut(&mut self) -> &mut TilingTree<W> {
        &mut self.tiling
    }

    pub fn floating(&self) -> &FloatingLayout<W> {
        &self.floating
    }

    #[cfg(test)]
    pub fn floating_mut(&mut self) -> &mut FloatingLayout<W> {
        &mut self.floating
    }

    #[cfg(test)]
    pub fn verify_invariants(&self, move_win_id: Option<&W::Id>) {
        use approx::assert_abs_diff_eq;

        let scale = self.scale.fractional_scale();
        assert!(scale > 0.);
        assert!(scale.is_finite());

        let mut options =
            Options::clone(&self.base_options).with_merged_layout(self.layout_config.as_ref());
        options.layout.gaps = self.gaps;
        options.layout.outer_gaps = self.outer_gaps;
        let options = options.adjusted_for_scale(scale);
        assert_eq!(
            &*self.options, &options,
            "options must be base options adjusted for scale"
        );

        assert!(self.view_size.w > 0.);
        assert!(self.view_size.h > 0.);

        assert_eq!(self.background_buffer.size(), self.view_size);
        assert_eq!(
            self.background_buffer.color().components(),
            options.layout.background_color.to_array_unpremul(),
        );

        assert_eq!(self.view_size, self.tiling.view_size());
        assert_eq!(self.working_area, self.tiling.parent_area());
        assert_eq!(&self.clock, self.tiling.clock());
        assert!(Rc::ptr_eq(&self.options, self.tiling.options()));
        self.tiling.check_invariants();

        assert_eq!(self.view_size, self.floating.view_size());
        assert_eq!(self.working_area, self.floating.working_area());
        assert_eq!(&self.clock, self.floating.clock());
        assert!(Rc::ptr_eq(&self.options, self.floating.options()));
        self.floating.verify_invariants();

        if self.floating.is_empty() {
            assert!(
                !self.floating_is_active(),
                "when floating is empty it must never be active"
            );
        }

        for (tile, tile_pos, visible) in self.tiles_with_render_positions() {
            if Some(tile.window().id()) != move_win_id {
                assert_eq!(tile.interactive_move_offset, Point::from((0., 0.)));
            }

            let rounded_pos = tile_pos.to_physical_precise_round(scale).to_logical(scale);

            // Tile positions must be rounded to physical pixels.
            assert_abs_diff_eq!(tile_pos.x, rounded_pos.x, epsilon = 1e-5);
            assert_abs_diff_eq!(tile_pos.y, rounded_pos.y, epsilon = 1e-5);

            if let Some(alpha) = &tile.alpha_animation {
                let anim = &alpha.anim;
                if visible {
                    assert_eq!(anim.to(), 1., "visible tiles can animate alpha only to 1");
                }

                assert!(
                    !alpha.hold_after_done,
                    "tiles in the layout cannot have held alpha animation"
                );
            }
        }
    }
}

pub(crate) fn compute_working_area(output: &Output) -> Rectangle<f64, Logical> {
    layer_map_for_output(output).non_exclusive_zone().to_f64()
}

/// Sway's `gaps_to_edge` (sway/sway/tree/view.c:344-347) reads the workspace's
/// `current_gaps`, which `workspace_add_gaps` has already reduced for smart gaps, so it
/// compares the gapped working area rather than the configured outer gaps.
fn gaps_to_edge(area: Rectangle<f64, Logical>, working_area: Rectangle<f64, Logical>) -> bool {
    working_area != area
}

pub(super) fn apply_outer_gaps(
    mut area: Rectangle<f64, Logical>,
    outer: swayward_config::OuterGaps,
    inner: f64,
) -> Rectangle<f64, Logical> {
    let mut left = (outer.left + inner).max(0.);
    let mut right = (outer.right + inner).max(0.);
    let mut top = (outer.top + inner).max(0.);
    let mut bottom = (outer.bottom + inner).max(0.);

    if area.size.w - left - right < 100. && left + right > 0. {
        let total = (area.size.w - 100.).max(0.);
        let left_fraction = left / (left + right);
        left = (left_fraction * total).trunc();
        right = total - left;
    }
    if area.size.h - top - bottom < 60. && top + bottom > 0. {
        let total = (area.size.h - 60.).max(0.);
        let top_fraction = top / (top + bottom);
        top = (top_fraction * total).trunc();
        bottom = total - top;
    }

    area.loc.x += left;
    area.loc.y += top;
    area.size.w -= left + right;
    area.size.h -= top + bottom;
    area
}

fn compute_workspace_shadow_config(
    config: swayward_config::WorkspaceShadow,
    view_size: Size<f64, Logical>,
) -> swayward_config::Shadow {
    // Gaps between workspaces are a multiple of the view height, so shadow settings should also be
    // normalized to the view height to prevent them from overlapping on lower resolutions.
    let norm = view_size.h / 1080.;

    let mut config = swayward_config::Shadow::from(config);
    config.softness *= norm;
    config.spread *= norm;
    config.offset.x.0 *= norm;
    config.offset.y.0 *= norm;

    config
}
