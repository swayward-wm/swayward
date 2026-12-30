// A live-session path must not panic (AGENTS.md). Outside tests, look nodes
// up with `get` and handle a miss, or state the invariant with `expect`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::indexing_slicing))]
mod arena;
mod configure;
mod depth;
mod focus;
mod fullscreen;
mod geometry;
mod introspection;
mod invariants;
mod movement;
mod mutation;
mod node;
mod normalize;
mod rendering;
mod resize;
mod split_children;
mod state;
mod transfer;
mod tree_layout;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[cfg(test)]
pub(crate) use depth::MAX_TREE_DEPTH;
pub(crate) use depth::TOO_DEEP;
use geometry::apply_struts;
use node::Node;
pub use node::{NodeId, SplitMeta, TreeNode};
pub(crate) use rendering::output_box_size;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Logical, Point, Rectangle, Scale, Serial, Size};
pub use split_children::SplitChildren;
use swayward_config::utils::MergeWith as _;
use swayward_config::PresetSize;
use swayward_ipc::command::{LayoutToggle, LayoutToggleEntry};
use swayward_ipc::{SizeChange, WindowLayout};

use super::closing_window::{ClosingWindow, ClosingWindowRenderElement};
use super::tab_indicator::{TabIndicator, TabIndicatorRenderElement, TabInfo};
use super::tile::{DecoratedCorners, Tile, TileRenderElement};
use super::titlebar::TitlebarState;
use super::{ConfigureIntent, HitType, InteractiveResizeData, LayoutElement, Options, RenderLayer};
use crate::animation::Clock;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::xray::XrayPos;
use crate::render_helpers::RenderCtx;
use crate::swayward_render_elements;
use crate::utils::id::IdCounter;
use crate::utils::transaction::{Transaction, TransactionBlocker};
use crate::utils::ResizeEdge;
use crate::window::ResolvedWindowRules;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    SplitH,
    SplitV,
    Tabbed,
    Stacked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertTarget {
    Focused,
    Node(NodeId),
    /// Where sway puts a container moved onto this workspace: inside the
    /// focused container, or beside it when it is a view
    /// (`container_move_to_container`, sway/commands/move.c:241-262).
    MoveDestination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcNodeKind {
    Split,
    Leaf,
}

#[derive(Debug)]
pub struct DetachedSubtree<W: LayoutElement> {
    node: DetachedNode<W>,
    focus_history: Vec<NodeId>,
    root_focused: bool,
    /// The workspace's children, wrapped in a container sway creates for the
    /// move (`workspace_wrap_children`, sway/commands/move.c:476-484). It was
    /// never focused, so it arrives at the tail of the focus stack.
    wrapped_workspace: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct DetachedSlot {
    parent: NodeId,
    index: usize,
    percent: f64,
    focus_rank: usize,
    focused: bool,
}

#[derive(Debug)]
struct DetachedSplit<W: LayoutElement> {
    old_id: NodeId,
    layout: Layout,
    children: SplitChildren<DetachedNode<W>>,
    meta: SplitMeta,
    pending_mode: Option<PendingMode>,
}

#[derive(Debug)]
enum DetachedNode<W: LayoutElement> {
    Split(DetachedSplit<W>),
    Leaf {
        old_id: NodeId,
        tile: Box<Tile<W>>,
        pending_mode: Option<PendingMode>,
        mapped_under_fullscreen: bool,
    },
}

impl<W: LayoutElement> DetachedNode<W> {
    fn old_id(&self) -> NodeId {
        match self {
            Self::Split(split) => split.old_id,
            Self::Leaf { old_id, .. } => *old_id,
        }
    }

    fn pending_mode(&self) -> Option<PendingMode> {
        match self {
            Self::Split(split) => split.pending_mode,
            Self::Leaf { pending_mode, .. } => *pending_mode,
        }
    }

    fn pending_mode_mut(&mut self) -> &mut Option<PendingMode> {
        match self {
            Self::Split(split) => &mut split.pending_mode,
            Self::Leaf { pending_mode, .. } => pending_mode,
        }
    }

    fn fullscreen(&self) -> Option<FullscreenMode> {
        self.pending_mode().and_then(|mode| mode.fullscreen)
    }

    fn has_fullscreen(&self) -> bool {
        self.fullscreen().is_some()
            || matches!(self, Self::Split(split) if split.children.iter().any(Self::has_fullscreen))
    }

    /// Calls `f` on this node and then on every descendant, depth first.
    fn walk_mut(&mut self, f: &mut impl FnMut(&mut Self)) {
        f(self);
        if let Self::Split(split) = self {
            for child in split.children.iter_mut() {
                child.walk_mut(f);
            }
        }
    }

    fn for_each_window(&self, f: &mut impl FnMut(&W)) {
        match self {
            Self::Split(split) => {
                for child in &split.children {
                    child.for_each_window(f);
                }
            }
            Self::Leaf { tile, .. } => f(tile.window()),
        }
    }
}

impl<I> IpcNode<I> {
    pub fn retain_leaves(&mut self, keep: &impl Fn(&I) -> bool) {
        if let Self::Split { children, .. } = self {
            children.retain_mut(|child| match child {
                Self::Leaf { window, .. } => keep(window),
                Self::Split { .. } => {
                    child.retain_leaves(keep);
                    !matches!(child, Self::Split { children, .. } if children.is_empty())
                }
            });
        }
    }
}

impl<W: LayoutElement> DetachedSubtree<W> {
    /// A lone view, as a floating view is when it swaps into a tiled slot.
    pub fn from_tile(tile: Tile<W>) -> Self {
        let old_id = NodeId(NODE_ID_COUNTER.next());
        Self {
            node: DetachedNode::Leaf {
                old_id,
                tile: Box::new(tile),
                pending_mode: None,
                mapped_under_fullscreen: false,
            },
            focus_history: vec![old_id],
            root_focused: false,
            wrapped_workspace: false,
        }
    }

    /// The view of a single-leaf subtree, or the subtree back for a container.
    pub fn into_tile(self) -> Result<Tile<W>, Box<Self>> {
        match self.node {
            DetachedNode::Leaf { tile, .. } => Ok(*tile),
            node => Err(Box::new(Self { node, ..self })),
        }
    }

    pub fn for_each_window(&self, mut f: impl FnMut(&W)) {
        self.node.for_each_window(&mut f);
    }

    pub fn has_fullscreen(&self) -> bool {
        self.node.has_fullscreen()
    }

    /// Whether the moved container itself, a split rather than a view, held the focus.
    pub fn is_focused_split(&self) -> bool {
        self.root_focused
            && !self.wrapped_workspace
            && !matches!(self.node, DetachedNode::Leaf { .. })
    }

    pub fn is_wrapped_workspace(&self) -> bool {
        self.wrapped_workspace
    }

    /// Trades whether two swapped views count as floating. A fullscreen
    /// floating view stays in the workspace's floating list in sway, so the
    /// view that takes its place there floats (`swap_places`,
    /// sway/tree/container.c:1747-1760), while swayward keeps it in the tiling
    /// tree marked `restore_to_floating`.
    pub fn trade_floating_flag(&mut self, other: &mut Self) {
        if let (DetachedNode::Leaf { tile: first, .. }, DetachedNode::Leaf { tile: second, .. }) =
            (&mut self.node, &mut other.node)
        {
            std::mem::swap(
                &mut first.restore_to_floating,
                &mut second.restore_to_floating,
            );
        }
    }

    /// Swaps which subtree root holds fullscreen, clearing fullscreen everywhere below the roots.
    pub fn swap_fullscreen_position(&mut self, other: &mut Self) {
        let first = self.node.fullscreen();
        let second = other.node.fullscreen();
        for node in [&mut self.node, &mut other.node] {
            node.walk_mut(&mut |node| {
                if let Some(mode) = node.pending_mode_mut() {
                    mode.fullscreen = None;
                }
            });
        }
        self.node
            .pending_mode_mut()
            .get_or_insert_default()
            .fullscreen = second;
        other
            .node
            .pending_mode_mut()
            .get_or_insert_default()
            .fullscreen = first;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum IpcNode<I> {
    Split {
        id: NodeId,
        layout: Layout,
        title: Option<String>,
        percent: Option<f64>,
        rect: Rectangle<f64, Logical>,
        focus: Vec<NodeId>,
        focused: bool,
        fullscreen_mode: i32,
        sticky: bool,
        children: Vec<IpcNode<I>>,
    },
    Leaf {
        id: NodeId,
        window: I,
        percent: Option<f64>,
        focused: bool,
        fullscreen_mode: i32,
        rect: Rectangle<f64, Logical>,
        deco_rect: Option<Rectangle<f64, Logical>>,
        border: (swayward_ipc::command::BorderStyle, u16),
        border_edges: ResizeEdge,
        sticky: bool,
        mapped_under_fullscreen: bool,
        /// Pre-move IPC box of a leaf moved into a fullscreen workspace.
        moved_under_fullscreen: Option<Rectangle<f64, Logical>>,
        /// The boxes GET_TREE reports for a leaf sway left unarranged under
        /// fullscreen, overriding the ones derived from `rect`.
        unarranged: Option<UnarrangedIpc>,
    },
}

/// [`TilingTree::hidden_under_fullscreen`]: the views mapped and moved under a fullscreen
/// container, and the boxes the other nodes keep.
pub(in crate::layout) struct HiddenUnderFullscreen {
    mapped: HashSet<NodeId>,
    moved: HashMap<NodeId, Rectangle<f64, Logical>>,
    boxes: HashMap<NodeId, Rectangle<f64, Logical>>,
}

/// The boxes of a leaf sway left unarranged beside a fullscreen container,
/// as `ipc_json_describe_node` reports them (sway/ipc-json.c:543-602, 816-825).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnarrangedIpc {
    pub rect: Rectangle<f64, Logical>,
    pub deco_rect: Rectangle<f64, Logical>,
    /// The content box, when sway configured one at the unarranged box.
    pub window_rect: Option<Rectangle<f64, Logical>>,
    /// The parent's pending box, when the percent derives from it
    /// (sway/ipc-json.c:744-755).
    pub percent_parent: Option<Rectangle<f64, Logical>>,
    /// `rect` derives from an empty box at the global origin (calloc's, or
    /// one arranged inside it), so it is not offset by the output position.
    pub absolute: bool,
}

impl<I> IpcNode<I> {
    pub fn window_for_node(&self, wanted: NodeId) -> Option<&I> {
        match self {
            IpcNode::Leaf { id, window, .. } => (*id == wanted).then_some(window),
            IpcNode::Split { children, .. } => children
                .iter()
                .find_map(|child| child.window_for_node(wanted)),
        }
    }

    pub fn any_window(&self, f: &impl Fn(&I) -> bool) -> bool {
        match self {
            IpcNode::Leaf { window, .. } => f(window),
            IpcNode::Split { children, .. } => children.iter().any(|child| child.any_window(f)),
        }
    }

    /// Visit nodes in preorder, with a window for each leaf and `None` for splits.
    pub fn nodes_with_windows(&self) -> impl Iterator<Item = (NodeId, Option<&I>)> {
        let mut stack = vec![std::slice::from_ref(self).iter()];
        std::iter::from_fn(move || {
            while let Some(siblings) = stack.last_mut() {
                match siblings.next() {
                    Some(Self::Split { id, children, .. }) => {
                        stack.push(children.iter());
                        return Some((*id, None));
                    }
                    Some(Self::Leaf { id, window, .. }) => return Some((*id, Some(window))),
                    None => {
                        stack.pop();
                    }
                }
            }
            None
        })
    }

    pub fn nodes(&self) -> Vec<(NodeId, IpcNodeKind)> {
        self.nodes_with_windows()
            .map(|(id, window)| {
                let kind = if window.is_some() {
                    IpcNodeKind::Leaf
                } else {
                    IpcNodeKind::Split
                };
                (id, kind)
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// The split layout whose children are ordered along this direction.
    pub(super) fn axis(self) -> Layout {
        match self {
            Direction::Left | Direction::Right => Layout::SplitH,
            Direction::Up | Direction::Down => Layout::SplitV,
        }
    }

    /// Whether this direction points toward lower child indices.
    pub(super) fn is_backwards(self) -> bool {
        matches!(self, Direction::Left | Direction::Up)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullscreenMode {
    Workspace = 1,
    Global = 2,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PendingMode {
    fullscreen: Option<FullscreenMode>,
    maximized: bool,
}

#[derive(Debug)]
struct InteractiveResize<I> {
    window: I,
    target: NodeId,
    /// One sibling boundary per resized axis, like sway's separate `h_con`
    /// and `v_con` (`sway/input/seatop_resize_tiling.c:12-27`).
    axes: Vec<ResizeAxis>,
    data: InteractiveResizeData,
}

/// How long a held resize waits for its clients, the same as a [`Transaction`] does.
const HELD_RESIZE_LIMIT: std::time::Duration = std::time::Duration::from_millis(300);

/// A resize whose new sizes the clients have not all committed yet.
///
/// The compositor knows the new origins at once, but the new sizes only arrive with each
/// client's commit. Drawing them as they come tears a shared border apart, so the old geometry
/// stays on screen until the transaction completes, as sway keeps drawing a container's
/// `current` state until its transaction applies (sway/desktop/transaction.c).
#[derive(Debug)]
struct HeldResize {
    /// The shares on screen, which the committed sizes match.
    shown: geometry::Shares,
    /// The shares the clients were asked for. A drag may have moved on since.
    requested: geometry::Shares,
    blocker: TransactionBlocker,
    /// Whether the configures are out. Until then a further resize amends this one.
    configured: bool,
    /// When `shown` fell behind. A client that never answers holds it for [`HELD_RESIZE_LIMIT`].
    since: std::time::Duration,
}

#[derive(Debug, Clone, Copy)]
struct ResizeAxis {
    horizontal: bool,
    first: NodeId,
    second: NodeId,
    /// Extent of `first` in px when the drag began.
    initial_extent: f64,
    sign: f64,
}

swayward_render_elements! {
    TilingTreeRenderElement<R> => {
        Tile = TileRenderElement<R>,
        ClosingWindow = ClosingWindowRenderElement,
        TabIndicator = TabIndicatorRenderElement,
        Titlebar = crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement,
        UncoveredTopBorder = crate::render_helpers::solid_color::SolidColorRenderElement,
    }
}

/// A group of decoration render elements collected by the tiling tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DecorationLayer {
    UncoveredTopBorders,
    Titlebars,
    Tiles,
}

static NODE_ID_COUNTER: IdCounter = IdCounter::new();

/// A position in creation order shared with container ids. Sway appends every new node to the
/// tail of the seat focus stack (`seat_node_from_node`, sway/input/seat.c:349), so a view that
/// was never focused and a wrapper the tree created without focusing it rank there by this.
pub(crate) fn next_seat_stack_seq() -> u64 {
    NODE_ID_COUNTER.next()
}

/// A collection keyed by node id that must forget a node when it leaves the arena.
trait SideTable {
    fn ids(&self) -> Box<dyn Iterator<Item = NodeId> + '_>;
    fn forget(&mut self, id: NodeId);
}

impl<V> SideTable for HashMap<NodeId, V> {
    fn ids(&self) -> Box<dyn Iterator<Item = NodeId> + '_> {
        Box::new(self.keys().copied())
    }
    fn forget(&mut self, id: NodeId) {
        self.remove(&id);
    }
}

impl SideTable for HashSet<NodeId> {
    fn ids(&self) -> Box<dyn Iterator<Item = NodeId> + '_> {
        Box::new(self.iter().copied())
    }
    fn forget(&mut self, id: NodeId) {
        self.remove(&id);
    }
}

impl SideTable for Vec<NodeId> {
    fn ids(&self) -> Box<dyn Iterator<Item = NodeId> + '_> {
        Box::new(self.iter().copied())
    }
    fn forget(&mut self, id: NodeId) {
        self.retain(|candidate| *candidate != id);
    }
}

/// Every NodeId-keyed side table of a TilingTree, named for invariant messages. remove_node
/// forgets a node in each, and check_side_state checks each for stale ids, so a table added
/// here gets both. Call as `side_tables!(tree, &)` or `side_tables!(tree, &mut)`.
macro_rules! side_tables {
    ($tree:expr, $($ref:tt)+) => {
        [
            ("focus_history", $($ref)+ $tree.focus_history as $($ref)+ dyn SideTable),
            ("ipc_stale_nodes", $($ref)+ $tree.ipc_stale_nodes),
            ("last_entered_by", $($ref)+ $tree.last_entered_by),
            ("entered_by_departed", $($ref)+ $tree.entered_by_departed),
            ("capped_entry_stamps", $($ref)+ $tree.capped_entry_stamps),
            ("pending_modes", $($ref)+ $tree.pending_modes),
            ("mapped_under_fullscreen", $($ref)+ $tree.mapped_under_fullscreen),
            ("moved_under_fullscreen", $($ref)+ $tree.moved_under_fullscreen),
            ("fullscreen_layout_wrappers", $($ref)+ $tree.fullscreen_layout_wrappers),
            ("pre_layout_ipc_rects", $($ref)+ $tree.pre_layout_ipc_rects),
            ("wrapper_arranged_boxes", $($ref)+ $tree.wrapper_arranged_boxes),
            ("unarranged_wrappers", $($ref)+ $tree.unarranged_wrappers),
            ("stale_fullscreen_rects", $($ref)+ $tree.stale_fullscreen_rects),
            ("unarranged_under_fullscreen", $($ref)+ $tree.unarranged_under_fullscreen),
            ("split_under_fullscreen", $($ref)+ $tree.split_under_fullscreen),
            ("tab_indicators", $($ref)+ $tree.tab_indicators),
            ("tab_active", $($ref)+ $tree.tab_active),
        ]
    };
}
use side_tables;

/// Every node with its split layout (`None` for a leaf), depth first.
pub(in crate::layout) type TreeShape = Vec<(NodeId, Option<Layout>)>;

#[derive(Debug)]
pub struct TilingTree<W: LayoutElement> {
    nodes: HashMap<NodeId, Node<W>>,
    root: NodeId,
    focus: Option<NodeId>,
    ipc_stale_nodes: HashSet<NodeId>,
    /// The leaf whose focus last raised each container in the focus stack.
    /// The IPC focus list ranks a container by when focus last entered it,
    /// which outlives that leaf moving away (`seat_set_raw_focus`,
    /// sway/input/seat.c).
    last_entered_by: HashMap<NodeId, NodeId>,
    /// The focus time of a view that raised each container as it left the tree: floating the
    /// focused view raises its old parent (`container_set_floating`,
    /// sway/tree/container.c:969-973), so the container ranks as recent as that view. A split
    /// that held the seat focus itself also ranks as recent as that focus.
    entered_by_departed: HashMap<NodeId, std::time::Duration>,
    /// The seat-stack time of each container a view swapped into without raising it: the
    /// arrival's older focus does not raise the container (`swap_places` leaves the stack
    /// alone, sway/tree/container.c:1718-1764), so it ranks where it was until focus next
    /// enters it. Each entry holds the capped time and the arrival's focus time.
    capped_entry_stamps: HashMap<NodeId, (std::time::Duration, std::time::Duration)>,
    has_had_tile: bool,
    empty_representation_layout: Option<Layout>,
    focus_history: Vec<NodeId>,
    pending_modes: HashMap<NodeId, PendingMode>,
    mapped_under_fullscreen: HashSet<NodeId>,
    /// Leaves moved into this tree while it was fullscreen. Like mapped ones
    /// they get no share of their parent's split, but they keep their border
    /// and titlebar (`container_move_to_workspace`, sway/commands/move.c:220-229).
    /// Also holds a container `split` created around a view mapped under
    /// fullscreen: it copies the view's empty box and is never arranged.
    moved_under_fullscreen: HashMap<NodeId, Rectangle<f64, Logical>>,
    /// The IPC focus list follows `focus_history` rather than window focus
    /// timestamps, because the seat stack was reordered without focusing a
    /// window (`workspace_focus_fullscreen`, sway/commands/move.c:96-110).
    ipc_focus_follows_history: bool,
    /// The fullscreen node reports its tiled slot over IPC. Sway's
    /// `arrange_container(parent)` gives it the slot's pending box until the
    /// next workspace arrange restores the output box.
    fullscreen_tile_slot: bool,
    /// A global fullscreen node a `layout` wrap or a `floating` change
    /// detached. Detaching clears
    /// `root->fullscreen_global` and reattaching does not restore it, while
    /// the node keeps `FULLSCREEN_GLOBAL` (sway/tree/workspace.c:898-910,
    /// sway/tree/container.c:1440-1446), so sway no longer hides or blocks
    /// anything for it. Only meaningful while it is still the fullscreen node.
    orphaned_global_fullscreen: Option<NodeId>,
    /// The fullscreen node arrived in this tree already fullscreen. Sway gives
    /// a moved container a zero width fraction and arranges only the
    /// fullscreen node (`container_move_to_workspace`,
    /// sway/commands/move.c:220-229; `arrange_workspace`,
    /// sway/tree/arrange.c:310-316), so its siblings keep their old shares
    /// until fullscreen ends.
    fullscreen_arrived: bool,
    /// The pending boxes of a pending fullscreen layout wrapper's subtree
    /// after a view mapped into it: `arrange_container(wrapper)`
    /// (sway/tree/view.c:931-940) laid the subtree out inside the wrapper's
    /// never-arranged empty box. Sway keeps them until the next arrange of
    /// the subtree, which under fullscreen never comes. Without fullscreen
    /// they are the subtree of an `unarranged_wrappers` entry the fullscreen
    /// view left for the scratchpad, kept until the next relayout.
    wrapper_arranged_boxes: HashMap<NodeId, Rectangle<f64, Logical>>,
    /// Workspace wrappers a failed move created (`workspace_wrap_children`
    /// before the destination lookup fails, sway/commands/move.c:430-436 and
    /// 516-531). Sway returns before any arrange, so the wrapper keeps
    /// calloc's empty box until the next relayout of this tree.
    unarranged_wrappers: HashSet<NodeId>,
    /// The workspace was arranged since then, or since a tiled slot was
    /// reported. `arrange_workspace` puts only the fullscreen container back
    /// at the output box (sway/tree/arrange.c:310-316).
    fullscreen_rearranged: bool,
    fullscreen_layout_wrappers: HashSet<NodeId>,
    pre_layout_ipc_rects: HashMap<NodeId, Rectangle<f64, Logical>>,
    /// Containers that held fullscreen before it moved to a descendant, with
    /// the output box they were last arranged at. Sway arranges only the new
    /// fullscreen node (sway/tree/arrange.c:310-316), so these keep that box,
    /// and the percent it implies, until fullscreen ends.
    stale_fullscreen_rects: HashMap<NodeId, Rectangle<f64, Logical>>,
    /// Boxes of the containers outside the fullscreen subtree when a view
    /// closed under fullscreen. Sway's `view_unmap` arranges the workspace,
    /// which arranges only the fullscreen container (sway/tree/view.c:1001-1006,
    /// sway/tree/arrange.c:310-316), so the others keep these boxes, and the
    /// percent they imply, until fullscreen ends or the tree gains a child.
    unarranged_under_fullscreen: HashMap<NodeId, Rectangle<f64, Logical>>,
    /// Containers `split` created while the workspace had a fullscreen
    /// container outside them. `container_split` gives the new container
    /// calloc's zero `child_total_width` and `child_total_height`, and the
    /// workspace arrange that follows lays out only the fullscreen container
    /// (sway/tree/container.c, sway/commands/split.c:24-29,
    /// sway/tree/arrange.c:310-316), so its parent never sets them.
    split_under_fullscreen: HashSet<NodeId>,
    /// The workspace's fullscreen container left this tree for a floating one (`split` on a
    /// fullscreen floating view). Sway arranges only that container
    /// (sway/tree/arrange.c:310-316), so `mapped_under_fullscreen`,
    /// `moved_under_fullscreen` and `unarranged_under_fullscreen` keep applying until it ends.
    fullscreen_in_floating: bool,
    /// A sticky fullscreen floater left for another workspace. Sway moves it with
    /// `container_detach` and `workspace_add_floating` only (sway/input/seat.c:1209-1221),
    /// so nothing arranges this workspace: `mapped_under_fullscreen`, `moved_under_fullscreen`
    /// and `unarranged_under_fullscreen` keep the boxes the tiled nodes had under it until the
    /// next arrange.
    unarranged_after_sticky_carry: bool,
    /// The fullscreen node's pending box after a px resize, output-local. Sway's
    /// `resize_adjust_floating` moves a fullscreen floater's pending box away from the
    /// output box and arranges it there (sway/commands/resize.c:219-229); the next arrange
    /// of the workspace or root puts it back (sway/tree/arrange.c:310-316, 349-355).
    fullscreen_pending_box: Option<Rectangle<f64, Logical>>,
    /// Bumped by every arrange of this tree's workspace (`note_workspace_arrange`). The
    /// workspace's floating layout compares it to drop its groups' pending boxes, which the
    /// same `arrange_workspace` resets (sway/tree/arrange.c:310-316).
    arrange_epoch: u64,
    interactive_resize: Option<InteractiveResize<W::Id>>,
    held_resize: Option<HeldResize>,
    tab_indicators: HashMap<NodeId, TabIndicator>,
    titlebars: super::titlebar::TitlebarRenderer,
    tab_active: HashMap<NodeId, NodeId>,
    /// Every view draws focused, as when the workspace holding a floating group is focused.
    all_focused: bool,
    closing_windows: Vec<ClosingWindow>,
    view_size: Size<f64, Logical>,
    parent_area: Rectangle<f64, Logical>,
    gaps_to_edge: bool,
    resident_root: bool,
    scale: f64,
    titlebar_height: f64,
    clock: Clock,
    options: Rc<Options>,
    gaps: f64,
    preserved_auto_layout: Option<Layout>,
    /// The workspace layout the representation still shows after `split` wrapped the root's
    /// children, with the tree shape at that moment. Sway's `workspace_split` changes the
    /// layout without `workspace_update_representation` (sway/tree/workspace.c:1058-1079), so
    /// the cached string keeps the old layout until the next mutation refreshes it.
    stale_root_representation: Option<(Layout, TreeShape)>,
}

#[cfg(test)]
mod tests;
