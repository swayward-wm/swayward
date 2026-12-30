//! Criteria matching, marks, and the target helpers both dispatch tables
//! share.

use std::collections::hash_map::Entry;
use std::time::Duration;

use swayward_ipc::command::FocusedNode;
use swayward_ipc::{criteria, CommandOutcome};

use super::{execute_for_window, failure, CommandTarget};
use crate::swayward::State;
use crate::window::mapped::ShortcutsInhibitPolicy;

pub(super) fn tiling_target(
    state: &State,
    target: CommandTarget,
    floating_error: &str,
) -> Result<
    (
        crate::layout::workspace::WorkspaceId,
        crate::layout::tiling_tree::NodeId,
    ),
    CommandOutcome,
> {
    match target {
        CommandTarget::Container(workspace, node) => Ok((workspace, node)),
        CommandTarget::Window(window) => {
            let window =
                super::mapped_window(state, window).ok_or_else(|| failure("No matching node."))?;
            state
                .swayward
                .layout
                .tiling_target_for_window(&window)
                .ok_or_else(|| failure(floating_error))
        }
    }
}

pub(super) fn focused_target(state: &State) -> Option<CommandTarget> {
    let workspace = state.swayward.layout.active_workspace()?;
    if let Some(node) = workspace
        .focused_container_node()
        .filter(|node| workspace.is_tiling_split(*node))
    {
        return Some(CommandTarget::Container(workspace.id(), node));
    }
    focused_id(state).map(CommandTarget::Window)
}

/// What sway's `handler_context.container` would hold for a command without
/// criteria: nothing when the workspace itself is focused, a split, or a view
/// (`sway/sway/commands.c:181-200`).
pub(super) fn focused_node(state: &State) -> FocusedNode {
    if state
        .swayward
        .layout
        .active_workspace()
        .is_some_and(|workspace| workspace.is_workspace_focused())
    {
        return FocusedNode::Nothing;
    }
    match focused_target(state) {
        None => FocusedNode::Nothing,
        Some(CommandTarget::Container(..)) => FocusedNode::Container,
        Some(CommandTarget::Window(_)) => FocusedNode::View,
    }
}

pub(super) fn mark_target(
    state: &mut State,
    target: CommandTarget,
    mark: &str,
    add: bool,
    toggle: bool,
) {
    let had_mark = match target {
        CommandTarget::Window(window) => state
            .swayward
            .marks_by_window
            .get(&window)
            .is_some_and(|marks| marks.iter().any(|existing| existing == mark)),
        CommandTarget::Container(_, node) => state
            .swayward
            .marks_by_container
            .get(&node)
            .is_some_and(|marks| marks.iter().any(|existing| existing == mark)),
    };
    if !add {
        let node_id = match target {
            CommandTarget::Window(window) => crate::ipc::tree::window_id(window),
            CommandTarget::Container(_, node) => crate::ipc::tree::container_id(node),
        };
        let container = state.ipc_container_snapshot(node_id);
        unmark_target(state, target, None);
        if let Some(mut container) = container {
            container["marks"] = serde_json::json!([]);
            state.ipc_send_window_change("mark", container);
        }
    }
    // container_find_and_unmark emits `mark` on the container that loses the mark
    // (sway/tree/container.c:1582-1600). A window's change reaches clients through the event
    // diff, but a split container's would otherwise go unreported.
    let losing_container = state
        .swayward
        .marks_by_container
        .iter()
        .find_map(|(node, marks)| {
            marks
                .iter()
                .any(|existing| existing == mark)
                .then_some(*node)
        });
    unmark_globally(state, Some(mark));
    if let Some(node) = losing_container {
        state.ipc_emit_window_change("mark", crate::ipc::tree::container_id(node), |_| {});
    }
    if !toggle || !had_mark {
        match target {
            CommandTarget::Window(window) => state.swayward.set_mark(window, mark, true, false),
            CommandTarget::Container(_, node) => state
                .swayward
                .marks_by_container
                .entry(node)
                .or_default()
                .push(mark.to_owned()),
        }
    }
    if let CommandTarget::Container(_, node) = target {
        state.ipc_emit_window_change("mark", crate::ipc::tree::container_id(node), |_| {});
    }
    refresh_titlebar_marks(state);
    if let CommandTarget::Window(window) = target {
        // Sway rechecks only command criteria for the marked view here;
        // `view_execute_criteria` skips rules that this view already ran.
        run_for_window(state, window);
    }
}

pub(super) fn unmark_globally(state: &mut State, mark: Option<&str>) {
    state.swayward.unmark(None, mark);
    if let Some(mark) = mark {
        state.swayward.marks_by_container.retain(|_, marks| {
            marks.retain(|existing| existing != mark);
            !marks.is_empty()
        });
    } else {
        state.swayward.marks_by_container.clear();
    }
}

fn refresh_titlebar_marks(state: &mut State) {
    let swayward = &mut state.swayward;
    let marks = &swayward.marks_by_window;
    swayward.layout.with_windows_mut(|mapped, _| {
        let window_marks = marks.get(&mapped.id());
        mapped.set_titlebar_marks(window_marks.map_or(&[], Vec::as_slice));
    });
}

pub(super) fn unmark_target(state: &mut State, target: CommandTarget, mark: Option<&str>) {
    match target {
        CommandTarget::Window(window) => state.swayward.unmark(Some(window), mark),
        CommandTarget::Container(_, node) => {
            if let Some(mark) = mark {
                if let Entry::Occupied(mut entry) = state.swayward.marks_by_container.entry(node) {
                    entry.get_mut().retain(|existing| existing != mark);
                    if entry.get().is_empty() {
                        entry.remove();
                    }
                }
            } else {
                state.swayward.marks_by_container.remove(&node);
            }
        }
    }
    refresh_titlebar_marks(state);
}

pub(super) fn set_inhibit_idle(
    state: &mut State,
    target: CommandTarget,
    mode: swayward_ipc::command::InhibitIdleMode,
) -> Result<(), CommandOutcome> {
    let CommandTarget::Window(target) = target else {
        return Err(swayward_ipc::command::parse_error(
            "Only views can have idle inhibitors",
        ));
    };
    let mut found = false;
    state.swayward.layout.with_windows_mut(|window, _| {
        if window.id() == target {
            window.set_inhibit_idle_mode(mode);
            found = true;
        }
    });
    if !found {
        return Err(failure("No matching node."));
    }
    state.swayward.refresh_idle_inhibit();
    Ok(())
}

/// Sway stores the override on the view (`sway/sway/commands/allow_tearing.c:12-22`).
/// It only changes presentation when the output allows tearing too
/// (`sway/sway/desktop/output.c:253-268`), and swayward's outputs never do.
pub(super) fn set_allow_tearing(
    state: &mut State,
    target: CommandTarget,
    allow: bool,
) -> Result<(), CommandOutcome> {
    let CommandTarget::Window(target) = target else {
        return Err(swayward_ipc::command::parse_error(
            "Tearing can only be allowed on views",
        ));
    };
    with_target_window(state, target, |window| window.set_tearing_override(allow))
}

/// Sway stores the budget on the view (`sway/sway/commands/max_render_time.c:23-31`).
/// It only delays frame callbacks when the output has a budget too
/// (`sway/sway/desktop/output.c:177-188`), and swayward's outputs never do.
pub(super) fn set_max_render_time(
    state: &mut State,
    target: CommandTarget,
    msec: i32,
) -> Result<(), CommandOutcome> {
    let CommandTarget::Window(target) = target else {
        return Err(swayward_ipc::command::parse_error(
            "Only views can have a max_render_time",
        ));
    };
    with_target_window(state, target, |window| window.set_max_render_time(msec))
}

fn with_target_window(
    state: &mut State,
    target: crate::window::mapped::MappedId,
    mut apply: impl FnMut(&mut crate::window::Mapped),
) -> Result<(), CommandOutcome> {
    let mut found = false;
    state.swayward.layout.with_windows_mut(|window, _| {
        if window.id() == target {
            apply(window);
            found = true;
        }
    });
    found
        .then_some(())
        .ok_or_else(|| failure("No matching node."))
}

pub(super) fn set_shortcuts_inhibitor(
    state: &mut State,
    target: CommandTarget,
    enable: bool,
) -> Result<(), CommandOutcome> {
    let CommandTarget::Window(target) = target else {
        return Err(swayward_ipc::command::parse_error(
            "Only views can have shortcuts inhibitors",
        ));
    };
    let mut surface = None;
    state.swayward.layout.with_windows_mut(|window, _| {
        if window.id() == target {
            window.set_shortcuts_inhibit_policy(if enable {
                ShortcutsInhibitPolicy::Enable
            } else {
                ShortcutsInhibitPolicy::Disable
            });
            surface = Some(window.toplevel().wl_surface().clone());
        }
    });
    let surface = surface.ok_or_else(|| failure("No matching node."))?;
    if !enable {
        if let Some(inhibitor) = state
            .swayward
            .keyboard_shortcuts_inhibiting_surfaces
            .get(&surface)
        {
            inhibitor.inactivate();
        }
    }
    Ok(())
}

fn focused_id(state: &State) -> Option<crate::window::mapped::MappedId> {
    state.swayward.layout.focus().map(|mapped| mapped.id())
}

/// Sway's `seat_get_focused_container`: nothing when the workspace itself
/// holds focus.
pub(super) fn focused_con_id(state: &State) -> Option<u64> {
    if matches!(focused_node(state), FocusedNode::Nothing) {
        return None;
    }
    match focused_target(state)? {
        CommandTarget::Container(_, node) => Some(crate::ipc::tree::container_id(node) as u64),
        CommandTarget::Window(window) => Some(crate::ipc::tree::window_id(window) as u64),
    }
}

/// The criteria-visible state of one window, copied out so matching does not
/// hold a layout borrow.
struct WindowSnapshot {
    id: crate::window::mapped::MappedId,
    title: Option<String>,
    app_id: Option<String>,
    workspace: Option<String>,
    floating: bool,
    urgent_since: Option<Duration>,
    pid: Option<i32>,
    security: Option<crate::swayward::SecurityContextMetadata>,
    tag: Option<std::sync::Arc<str>>,
}

impl WindowSnapshot {
    fn new(mapped: &crate::window::Mapped, workspace: Option<String>, floating: bool) -> Self {
        let (title, app_id) = crate::utils::with_toplevel_role(mapped.toplevel(), |role| {
            (role.title.clone(), role.app_id.clone())
        });
        Self {
            id: mapped.id(),
            title,
            app_id,
            workspace,
            floating,
            urgent_since: mapped.urgent_since(),
            pid: mapped.credentials().map(|c| c.pid),
            security: mapped.security_context().cloned(),
            tag: mapped.tag(),
        }
    }

    fn info<'a>(&'a self, state: &'a State) -> criteria::WindowInfo<'a> {
        let security = self.security.as_ref();
        criteria::WindowInfo {
            title: self.title.as_deref(),
            shell: Some("xdg_shell"),
            app_id: self.app_id.as_deref(),
            marks: state
                .swayward
                .marks_by_window
                .get(&self.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            con_id: crate::ipc::tree::window_id(self.id) as u64,
            floating: self.floating,
            urgent_since: self.urgent_since,
            workspace: self.workspace.as_deref(),
            pid: self.pid.and_then(|pid| u32::try_from(pid).ok()),
            sandbox_engine: security.and_then(|context| context.sandbox_engine.as_deref()),
            sandbox_app_id: security.and_then(|context| context.app_id.as_deref()),
            sandbox_instance_id: security.and_then(|context| context.instance_id.as_deref()),
            tag: self.tag.as_deref(),
        }
    }
}

/// One criteria candidate, in the order sway's walk visits it.
enum Candidate {
    Window(WindowSnapshot),
    /// A container node, with the target a match on it selects.
    Container(CommandTarget, crate::layout::tiling_tree::NodeId),
}

/// A criteria match, in sway's walk order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Match {
    pub target: CommandTarget,
    /// The container node a container criteria matched, or `None` for a
    /// view. A hidden scratchpad group's splits have no workspace, so their
    /// `target` names the group through one of its windows and cannot tell
    /// which container matched.
    pub node: Option<crate::layout::tiling_tree::NodeId>,
}

impl Match {
    /// Resolve a retained split after earlier handlers moved it. Resolve the
    /// saved identity, not the criteria: a command may have changed the mark.
    pub fn resolve(mut self, state: &State, remap_start: usize) -> Option<Self> {
        let Some(mut node) = self.node else {
            return Some(self);
        };
        if let Some(remaps) = &state.swayward.command_node_remaps {
            for batch in remaps.iter().skip(remap_start) {
                if let Some(&(_, new)) = batch.iter().find(|&&(old, _)| old == node) {
                    node = new;
                }
            }
        }
        let layout = &state.swayward.layout;
        self.node = Some(node);
        self.target = if let Some(workspace) = layout.workspace_containing_node(node) {
            CommandTarget::Container(workspace, node)
        } else {
            let (_, representative) = layout.scratchpad_tree_nodes().find(|(id, _)| *id == node)?;
            let mapped = layout
                .windows()
                .find(|(_, mapped)| &mapped.window == representative)?
                .1;
            CommandTarget::Window(mapped.id())
        };
        Some(self)
    }

    /// What the criteria matched, by stable id, for a handler that resolves
    /// the live container when it runs, as sway's handlers read the matched
    /// container pointer (sway/commands.c:240-262). A comma list keeps its
    /// matches, so an earlier command may have hidden, shown or moved it.
    pub fn subject(&self) -> super::window::Subject {
        match self.node {
            Some(node) => super::window::Subject::Container(node),
            None => self.target.into(),
        }
    }
}

/// Every window and container a criteria command can match, in sway's
/// `root_for_each_container` order: per output and workspace, the tiling
/// tree and then the floating containers, each depth first with parents
/// before children, then the hidden scratchpad
/// (`sway/sway/tree/root.c:246-261`, `sway/sway/tree/workspace.c:836-850`).
fn collect_candidates(state: &State) -> Vec<Candidate> {
    use std::collections::{HashMap, HashSet};

    use crate::layout::floating_tree::StackSlot;
    use crate::layout::tiling_tree::{IpcNode, IpcNodeKind};

    let layout = &state.swayward.layout;
    let workspace_names = layout
        .workspaces()
        .map(|(_, _, ws)| (ws.id(), ws.sway_name()))
        .collect::<HashMap<_, _>>();
    let mut order = Vec::new();
    let mut snapshots = HashMap::new();
    layout.with_windows(|mapped, _, workspace_id, _| {
        let workspace = workspace_id
            .and_then(|id| workspace_names.get(&id).cloned())
            .flatten();
        order.push(mapped.id());
        snapshots.insert(
            mapped.id(),
            WindowSnapshot::new(mapped, workspace, mapped.is_floating()),
        );
    });
    let mapped_by_window = layout
        .windows()
        .map(|(_, mapped)| (&mapped.window, mapped))
        .collect::<HashMap<_, _>>();

    let mut candidates = Vec::new();
    for (_, _, workspace) in layout.workspaces() {
        let push_tree = |tree: IpcNode<_>,
                         floating: bool,
                         candidates: &mut Vec<Candidate>,
                         snapshots: &mut HashMap<_, WindowSnapshot>| {
            let nodes = tree.nodes();
            let root = nodes.first().map(|(node, _)| *node);
            for (node, kind) in nodes {
                if !matches!(kind, IpcNodeKind::Leaf) {
                    let target = CommandTarget::Container(workspace.id(), node);
                    candidates.push(Candidate::Container(target, node));
                    continue;
                }
                let Some(mapped) = tree
                    .window_for_node(node)
                    .and_then(|window| mapped_by_window.get(window))
                else {
                    warn!("criteria: leaf {node:?} has no mapped window");
                    continue;
                };
                // Only a parentless floater is floating to criteria: a view
                // inside a floating split has a parent, so it is tiling
                // (`sway/sway/criteria.c:422-432`,
                // `sway/sway/tree/container.c:1041-1050`).
                let floating = floating && root == Some(node);
                // Floating-group leaves are not in `with_windows`.
                let mut snapshot = snapshots.remove(&mapped.id()).unwrap_or_else(|| {
                    WindowSnapshot::new(mapped, workspace.sway_name(), floating)
                });
                snapshot.floating = floating;
                candidates.push(Candidate::Window(snapshot));
            }
        };
        push_tree(
            workspace.ipc_tiling_tree(),
            false,
            &mut candidates,
            &mut snapshots,
        );
        // `workspace_for_each_container` walks `workspace->floating` in the
        // one order GET_TREE serialises it in, so both read the same
        // stacking (`crate::ipc::tree::stacked_roots`).
        let mut groups = workspace
            .ipc_floating_trees()
            .map(|(root, tree, _)| (root, tree))
            .collect::<Vec<_>>();
        for slot in crate::ipc::tree::stacked_roots(workspace) {
            match slot {
                StackSlot::Window(window) => {
                    // A fullscreen floater stays parentless on the floating
                    // list, so it is still floating to criteria.
                    let Some(mapped) = mapped_by_window.get(&window) else {
                        continue;
                    };
                    if let Some(mut snapshot) = snapshots.remove(&mapped.id()) {
                        snapshot.floating = true;
                        candidates.push(Candidate::Window(snapshot));
                    }
                }
                StackSlot::Tree(root) => {
                    let Some(index) = groups.iter().position(|(id, _)| *id == root) else {
                        continue;
                    };
                    let (_, tree) = groups.remove(index);
                    push_tree(tree, true, &mut candidates, &mut snapshots);
                }
            }
        }
    }
    // A hidden scratchpad group has no workspace, so a match on one of its
    // splits targets the group through one of its windows; the scratchpad
    // commands act on the whole group from any of them. Its views are views
    // like any other, matched by view criteria and acted on directly
    // (`sway/sway/tree/root.c:250-257`). They have a parent, so they are
    // tiling (`sway/sway/tree/container.c:1041-1050`).
    for (node, window) in layout.scratchpad_tree_nodes() {
        let Some(mapped) = mapped_by_window.get(window) else {
            continue;
        };
        let leaf = layout
            .scratchpad_trees()
            .find_map(|(tree, _)| tree.window_for_node(node).cloned())
            .and_then(|leaf| mapped_by_window.get(&leaf).copied());
        match leaf {
            Some(leaf) => {
                let snapshot = snapshots
                    .remove(&leaf.id())
                    .unwrap_or_else(|| WindowSnapshot::new(leaf, None, false));
                candidates.push(Candidate::Window(snapshot));
            }
            None => candidates.push(Candidate::Container(
                CommandTarget::Window(mapped.id()),
                node,
            )),
        }
    }
    // Hidden scratchpad windows, then anything the walk did not reach (a
    // window under an interactive move), in `with_windows` order.
    let hidden = layout
        .scratchpad_windows()
        .map(|mapped| mapped.id())
        .collect::<HashSet<_>>();
    let (hidden, rest): (Vec<_>, Vec<_>) = order.into_iter().partition(|id| hidden.contains(id));
    // A scratchpad container counts as floating whatever it was before it
    // was hidden, so `[tiling]` never matches it and `[floating]` does. The
    // children of a hidden group have a parent and are tiling
    // (`sway/sway/tree/container.c:1041-1050`).
    let hidden_tiles = layout
        .scratchpad_tiles()
        .map(|(mapped, _)| mapped.id())
        .collect::<HashSet<_>>();
    for id in hidden {
        if let Some(mut snapshot) = snapshots.remove(&id) {
            snapshot.floating = hidden_tiles.contains(&id);
            candidates.push(Candidate::Window(snapshot));
        }
    }
    for id in rest {
        if let Some(snapshot) = snapshots.remove(&id) {
            candidates.push(Candidate::Window(snapshot));
        }
    }
    candidates
}

/// One walk of every criteria candidate, reusable across the criteria of a
/// command list or a `for_window` run.
pub(super) struct Candidates(Vec<Candidate>);

impl Candidates {
    pub fn collect(state: &State) -> Self {
        Self(collect_candidates(state))
    }

    /// The candidates `criteria` selects, in walk order, each target once.
    ///
    /// Sway applies a criteria command to its matches in this order
    /// (`sway/sway/criteria.c:500-512`), so a command whose effect depends
    /// on order, such as `mark` moving a mark between targets, ends as sway
    /// does.
    pub fn matching(&self, state: &State, criteria: &criteria::Criteria) -> Vec<Match> {
        let candidates = &self.0;
        let windows = || {
            candidates.iter().filter_map(|candidate| match candidate {
                Candidate::Window(snapshot) => Some(snapshot),
                Candidate::Container(..) => None,
            })
        };
        // `__focused__` compares against the focused view, so with a split or
        // the workspace focused it matches nothing (`criteria_matches_view`,
        // sway/sway/criteria.c:193-197, 453-465).
        let focused_id = focused_id(state).filter(|_| focused_node(state) == FocusedNode::View);
        // `con_id=__focused__` resolves against the seat's focused container,
        // which may be a split with no view in it, so it is not the focused
        // view's id (`sway/sway/criteria.c:682-690`).
        let focus = criteria::Focus {
            view: windows()
                .find(|snapshot| Some(snapshot.id) == focused_id)
                .map(|snapshot| snapshot.info(state))
                .unwrap_or_default(),
            con_id: focused_con_id(state),
        };
        if let Some(order) = criteria.urgent() {
            // Sway stable-sorts the urgent views by urgency time and takes the
            // oldest or the latest (`sway/sway/criteria.c:434-447`).
            let mut urgent = windows()
                .filter(|snapshot| criteria.matches(&snapshot.info(state), &focus))
                .collect::<Vec<_>>();
            urgent.sort_by_key(|snapshot| snapshot.urgent_since);
            if matches!(order, criteria::Urgent::Latest) {
                urgent.reverse();
            }
            return urgent
                .first()
                .map(|snapshot| Match {
                    target: CommandTarget::Window(snapshot.id),
                    node: None,
                })
                .into_iter()
                .collect();
        }
        let mut seen = std::collections::HashSet::new();
        let mut targets: Vec<Match> = Vec::new();
        for candidate in candidates {
            let found = match candidate {
                Candidate::Window(snapshot) => criteria
                    .matches(&snapshot.info(state), &focus)
                    .then_some(Match {
                        target: CommandTarget::Window(snapshot.id),
                        node: None,
                    }),
                Candidate::Container(target, node) => {
                    let marks = state
                        .swayward
                        .marks_by_container
                        .get(node)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    criteria
                        .matches_container(
                            crate::ipc::tree::container_id(*node) as u64,
                            marks,
                            &focus,
                        )
                        .then_some(Match {
                            target: *target,
                            node: Some(*node),
                        })
                }
            };
            if let Some(found) = found.filter(|found| seen.insert(found.target)) {
                targets.push(found);
            }
        }
        targets
    }
}

/// One criteria block's matches, for a caller with no walk to reuse.
pub(super) fn matching_targets(state: &State, criteria: &criteria::Criteria) -> Vec<Match> {
    Candidates::collect(state).matching(state, criteria)
}

/// Execute newly matching runtime `for_window` criteria once for this window.
///
/// Sway collects the matching criteria once (`criteria_for_view`), then walks
/// that list checking `view_has_executed_criteria` immediately before it
/// records and runs each one (`view_execute_criteria`,
/// sway/sway/tree/view.c:800-817). A rule whose command re-enters this walk,
/// as `mark` does when it rechecks the marked view
/// (sway/sway/tree/container.c:1582-1600), may therefore run a rule the
/// outer walk has not reached yet; the record it leaves stops the outer walk
/// from running it a second time.
pub fn run_for_window(state: &mut State, id: crate::window::mapped::MappedId) {
    if state.swayward.for_window.is_empty() {
        return;
    }
    let candidates = Candidates::collect(state);
    let target = CommandTarget::Window(id);
    let rules = state
        .swayward
        .for_window
        .iter()
        .filter(|(criteria, _)| {
            candidates
                .matching(state, criteria)
                .iter()
                .any(|found| found.target == target)
        })
        .map(|(criteria, command)| (criteria.raw().to_owned(), command.clone()))
        .collect::<Vec<_>>();
    for (raw, command) in rules {
        if !state
            .swayward
            .executed_for_window
            .insert((id, raw, command.clone()))
        {
            continue;
        }
        execute_for_window(state, &command, id);
    }
}

pub(super) fn mark_focused(
    state: &mut State,
    add: bool,
    toggle: bool,
    identifier: &str,
) -> super::HandlerResult {
    if state
        .swayward
        .layout
        .active_workspace()
        .is_some_and(|workspace| workspace.is_workspace_focused())
    {
        return Err(swayward_ipc::command::parse_error(
            "Only containers can have marks",
        ));
    }
    let Some(target) = focused_target(state) else {
        return Err(swayward_ipc::command::parse_error(
            "Only containers can have marks",
        ));
    };
    mark_target(state, target, identifier, add, toggle);
    Ok(None)
}

pub(super) fn unmark_focused(state: &mut State, identifier: Option<&str>) -> super::HandlerResult {
    unmark_globally(state, identifier);
    Ok(None)
}
