use super::values::*;
use crate::criteria::Criteria;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum Toggle {
    Enable,
    Disable,
    Toggle,
}

impl Toggle {
    /// Sway's `parse_boolean(value, current)` once the word has been read:
    /// `toggle` flips `current`, everything else is the literal value
    /// (`sway/common/util.c`).
    pub fn resolve(self, current: bool) -> bool {
        match self {
            Self::Enable => true,
            Self::Disable => false,
            Self::Toggle => !current,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InhibitIdleMode {
    Focus,
    Fullscreen,
    Open,
    None,
    Visible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    SplitH,
    SplitV,
    Tabbed,
    Stacked,
    ToggleSplit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutToggle {
    Default,
    Split,
    All,
    Cycle(Vec<LayoutToggleEntry>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutToggleEntry {
    Split,
    Layout(Layout),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeAxis {
    Width,
    Height,
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeUnit {
    Default,
    Pixels,
    PercentagePoints,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResizeAmount {
    pub amount: i32,
    pub unit: ResizeUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovePosition {
    Coordinates {
        x: ResizeAmount,
        y: ResizeAmount,
        absolute: bool,
    },
    Center {
        absolute: bool,
    },
    Pointer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputTarget {
    Name(String),
    Direction(Direction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XkbLayoutTarget {
    Next,
    Prev,
    Index(u32),
}

/// A session-wide layout setting changed at runtime.
///
/// Each variant names a sway directive that swayward also accepts in KDL, and
/// carries the parsed value rather than its text: the parser is the single
/// validator, so the executor stores the value without re-reading it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutOption {
    FocusWrapping(FocusWrappingArg),
    /// Deprecated in sway, which keeps it as a boolean alias selecting
    /// between `force` and `yes`
    /// (`sway/sway/commands/force_focus_wrapping.c`).
    ForceFocusWrapping(Toggle),
    HideEdgeBorders(HideEdgeBorders),
    SmartBorders(SmartBorders),
    /// `hide_edge_borders smart|smart_no_gaps`: sway sets the smart-border
    /// mode and resets the edge mode to none in one command
    /// (`sway/sway/commands/hide_edge_borders.c:34-39`).
    HideEdgeBordersSmart(SmartBorders),
    SmartGaps(SmartGapsArg),
    ShowMarks(Toggle),
    TitleAlignment(TitleAlignment),
    TilingDrag(Toggle),
    TilingDragThreshold(u32),
    ForceDisplayUrgencyHint(u32),
    FocusOnWindowActivation(FocusOnWindowActivation),
    /// `focus_follows_mouse no|yes|always`.
    ///
    /// Sway stores three distinct states and `always` is not `yes`: it
    /// re-focuses the hovered window even when the hovered window did not
    /// change (`sway/sway/input/seatop_default.c:590-598`).
    FocusFollowsMouse(FocusFollowsMouse),
    WorkspaceAutoBackAndForth(Toggle),
    FloatingMinimumSize(i32, i32),
    FloatingMaximumSize(i32, i32),
    TitlebarFont {
        font: String,
        pango_markup: bool,
    },
    TitlebarPadding {
        horizontal: i32,
        vertical: i32,
    },
    TitlebarBorderThickness(u16),
    /// `mouse_warping output|container|none`.
    ///
    /// Sway keeps the three modes apart: `output` warps only when the focused
    /// target sits on an output that does not contain the pointer, while
    /// `container` warps on every qualifying focus change
    /// (`sway/sway/input/seat.c:1526-1547`).
    MouseWarping(MouseWarping),
    PopupDuringFullscreen(PopupDuringFullscreen),
    /// `floating_modifier <mod> [inverse|normal]`.
    ///
    /// The modifier and the inverse bit are independent pieces of state in
    /// sway, and `none` is a value rather than a key name
    /// (`sway/sway/commands/floating_modifier.c:11-32`).
    FloatingModifier {
        /// `None` is sway's `none`, which disables the drag.
        modifier: Option<Modifier>,
        inverse: bool,
    },
    /// `default_border` / `default_floating_border`, and the deprecated
    /// `new_window` / `new_float` spellings sway still accepts.
    DefaultBorder {
        floating: bool,
        border: Border<DefaultBorderStyle>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientColorClass {
    Focused,
    FocusedInactive,
    FocusedTabTitle,
    Unfocused,
    Urgent,
}

impl ClientColorClass {
    /// Every class, in declaration order, so a holder can keep one array
    /// indexed by [`Self::index`] instead of five named fields.
    pub const ALL: [Self; 5] = [
        Self::Focused,
        Self::FocusedInactive,
        Self::FocusedTabTitle,
        Self::Unfocused,
        Self::Urgent,
    ];

    /// This class's position in [`Self::ALL`].
    pub fn index(self) -> usize {
        match self {
            Self::Focused => 0,
            Self::FocusedInactive => 1,
            Self::FocusedTabTitle => 2,
            Self::Unfocused => 3,
            Self::Urgent => 4,
        }
    }

    /// The `client.*` command that sets this class
    /// (`sway/sway/commands.c:43-54`).
    pub fn command_name(self) -> &'static str {
        match self {
            Self::Focused => "client.focused",
            Self::FocusedInactive => "client.focused_inactive",
            Self::FocusedTabTitle => "client.focused_tab_title",
            Self::Unfocused => "client.unfocused",
            Self::Urgent => "client.urgent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientColors {
    pub border: [u8; 4],
    pub background: [u8; 4],
    pub text: [u8; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwapTarget {
    Id(String),
    ConId(String),
    Mark(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssignmentTarget {
    Workspace(String),
    WorkspaceNumber(String),
    Output(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceTarget {
    Name(String),
    Number(String),
    Next,
    Prev,
    NextOnOutput,
    PrevOnOutput,
    BackAndForth,
    Current,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    FocusDirection(Direction),
    FocusOutput(String),
    Focus,
    FocusWorkspace,
    FocusParent,
    FocusChild,
    FocusNext,
    FocusPrev,
    FocusNextSibling,
    FocusPrevSibling,
    FocusFloating,
    FocusTiling,
    FocusModeToggle,
    MoveDirection {
        direction: Direction,
        pixels: Option<i32>,
    },
    MovePosition(MovePosition),
    MoveToWorkspace {
        target: WorkspaceTarget,
        auto_back_and_forth: bool,
    },
    MoveToOutput(OutputTarget),
    MoveToMark(String),
    MoveWorkspaceToOutput(OutputTarget),
    MoveScratchpad,
    ScratchpadShow,
    Layout(Layout),
    LayoutDefault,
    LayoutToggle(LayoutToggle),
    Split(Option<Layout>),
    Fullscreen {
        mode: Toggle,
        global: bool,
    },
    Floating(Toggle),
    Urgent(String),
    Border(Border),
    TitleFormat(String),
    Sticky(String),
    ShortcutsInhibitor(bool),
    InhibitIdle(InhibitIdleMode),
    /// Sway's per-view tearing override (`sway/sway/commands/allow_tearing.c`).
    AllowTearing(bool),
    /// Per-view render budget in milliseconds, 0 for `off`
    /// (`sway/sway/commands/max_render_time.c`).
    MaxRenderTime(i32),
    Opacity(f32),
    OpacityRelative(f32),
    /// A sway directive that sets a layout option for the whole session.
    ///
    /// These come from sway's shared `handlers` table, which serves both the
    /// config file and IPC (`sway/sway/commands.c:43-100,160-173`). The
    /// config-only `config_handlers` are excluded at run time
    /// (commands.c:102-110,156-163) and are not represented here. swayward
    /// keeps the setting in KDL and applies the same value, then re-runs the
    /// normal config apply path.
    SetLayoutOption(LayoutOption),
    SetClientColors {
        class: ClientColorClass,
        colors: ClientColors,
    },
    Swap(SwapTarget),
    Workspace {
        target: WorkspaceTarget,
        auto_back_and_forth: bool,
    },
    AssignWorkspace {
        target: WorkspaceTarget,
        /// Sway accepts a LIST and uses the first output that resolves
        /// (`sway/sway/commands/workspace.c:153-155`;
        /// `sway/sway/tree/workspace.c:244-250`). Never empty.
        outputs: Vec<String>,
    },
    RenameWorkspace {
        old: Option<WorkspaceTarget>,
        new_name: String,
    },
    Kill,
    Resize {
        grow: bool,
        axis: ResizeAxis,
        first: ResizeAmount,
        second: Option<ResizeAmount>,
    },
    ResizeSet {
        width: Option<ResizeAmount>,
        height: Option<ResizeAmount>,
    },
    Reload,
    Exit,
    CreateOutput,
    InputSwitchLayout {
        identifier: String,
        target: XkbLayoutTarget,
    },
    Output {
        target: String,
        actions: Vec<crate::OutputAction>,
    },
    Gaps {
        inner: bool,
        sides: Sides,
        all: bool,
        operation: GapOperation,
        amount: i32,
    },
    /// `gaps <kind> <px>`: sway's two-argument form, which sets the DEFAULT for
    /// workspaces created later and leaves existing ones alone
    /// (`sway/sway/commands/gaps.c:48-91`). Distinct state from [`Command::Gaps`],
    /// which mutates live workspaces.
    GapsDefaults {
        inner: bool,
        sides: Sides,
        amount: i32,
    },
    /// `workspace <name> gaps <kind> <px>`: a per-workspace-name default, applied
    /// when a workspace of that name is created
    /// (`sway/sway/commands/workspace.c:57-117`; `sway/sway/tree/workspace.c:224-242`).
    WorkspaceGaps {
        name: String,
        inner: bool,
        sides: Sides,
        amount: i32,
    },
    /// `set $name value`: define or replace a runtime variable
    /// (`sway/sway/commands/set.c:26-57`).
    Set {
        name: String,
        value: String,
    },
    Bind {
        key: String,
        command: Option<String>,
        keycode: bool,
        release: bool,
        locked: bool,
        inhibited: bool,
        no_repeat: bool,
        input_device: String,
    },
    SwitchBind {
        switch: String,
        command: Option<String>,
        locked: bool,
    },
    Mode {
        name: String,
        pango_markup: bool,
        subcommand: Option<Box<Command>>,
    },
    Nop,
    Exec {
        command: String,
        no_startup_id: bool,
    },
    Mark {
        add: bool,
        toggle: bool,
        identifier: String,
    },
    Unmark(Option<String>),
    ForWindow {
        criteria: Criteria,
        command: String,
    },
    Assign {
        criteria: Criteria,
        target: AssignmentTarget,
    },
    NoFocus {
        criteria: Criteria,
    },
}

/// Outer gap sides selected by a Sway gaps command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sides(u8);

impl Sides {
    pub const NONE: Self = Self(0);
    pub const LEFT: Self = Self(1);
    pub const RIGHT: Self = Self(1 << 1);
    pub const TOP: Self = Self(1 << 2);
    pub const BOTTOM: Self = Self(1 << 3);
    pub const HORIZONTAL: Self = Self(Self::LEFT.0 | Self::RIGHT.0);
    pub const VERTICAL: Self = Self(Self::TOP.0 | Self::BOTTOM.0);
    pub const ALL: Self = Self(Self::HORIZONTAL.0 | Self::VERTICAL.0);

    pub const fn left(self) -> bool {
        self.0 & Self::LEFT.0 != 0
    }

    pub const fn right(self) -> bool {
        self.0 & Self::RIGHT.0 != 0
    }

    pub const fn top(self) -> bool {
        self.0 & Self::TOP.0 != 0
    }

    pub const fn bottom(self) -> bool {
        self.0 & Self::BOTTOM.0 != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapOperation {
    Set,
    Plus,
    Minus,
    Toggle,
}

/// What sway's `handler_context.container` holds for a command without
/// criteria: nothing (a workspace or nothing is focused), a split container,
/// or a container with a view (`sway/sway/commands.c:181-200`). Ordered, so a
/// handler that needs a container accepts a view too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FocusedNode {
    Nothing,
    Container,
    View,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedCommand {
    pub command: Command,
    /// The `[criteria]` this command is scoped with, parsed once here so the
    /// patterns are compiled once rather than at every dispatch.
    pub criteria: Option<Criteria>,
    pub criteria_start: bool,
}
