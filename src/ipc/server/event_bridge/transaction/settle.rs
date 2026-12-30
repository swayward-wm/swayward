//! The settle pass: each event as sway's mutation site would have emitted
//! it, against the tree the command settled on.

use swayward_ipc::{Node, NodeLayout, NodeProperties};

use super::*;

/// What the pass knows about the operation as a whole.
pub(super) struct Settle<'a> {
    /// The tree the command settled on, described only when a workspace
    /// focus change is there to read it.
    pub(super) settled: Option<&'a TreeIndex<'a>>,
    /// The sticky roots that changed workspace during the operation.
    pub(super) sticky_moves: &'a [StickyMove],
    /// Whether the operation moved a workspace between outputs.
    pub(super) has_workspace_move: bool,
    /// Whether the operation's own mutation sites already reported its
    /// workspace moves, so the diff's must not be emitted again.
    pub(super) suppress_workspace_moves: bool,
}

impl Settle<'_> {
    pub(super) fn run(&self, events: Vec<Event>) -> Vec<Event> {
        let mut moved_workspaces = HashSet::new();
        let mut focus_events = 0;
        let mut output = Vec::new();
        for mut event in events {
            match &mut event {
                Event::WorkspaceMoved { current } => {
                    if self.suppress_workspace_moves || !moved_workspaces.insert(current.id) {
                        continue;
                    }
                    let focus = moved_focus(current);
                    output.push(event);
                    output.extend(focus);
                    continue;
                }
                Event::WorkspaceInitialized { current } => init(current),
                Event::WorkspaceFocusChanged { old, current } => {
                    let moves = self
                        .sticky_moves
                        .iter()
                        .filter(|moved| moved.focus_event == Some(focus_events))
                        .filter(|moved| moved.to == current.id)
                        .collect::<Vec<_>>();
                    focus_events += 1;
                    if let Some(old) = old {
                        self.leaving(old, &moves);
                    }
                    self.entering(current, &moves);
                }
                Event::WorkspaceEmptied { current } => self.emptied(current),
                Event::SwayWindowChanged { change, container }
                    if change == "move"
                        && (self.suppress_workspace_moves || sticky::is_sticky(container)) =>
                {
                    continue;
                }
                _ => {}
            }
            output.push(event);
        }
        output
    }

    /// The workspace focus left: the settled tree describes it, minus the
    /// focus, and with the sticky roots that followed the focus away.
    fn leaving(&self, old: &mut Node, moves: &[&StickyMove]) {
        if let Some(settled) = self
            .settled
            .and_then(|settled| settled.workspace_by_tree_id(old.id))
        {
            *old = settled.clone();
            old.focused = false;
        } else {
            clear_workspace_focus(old, true);
        }
        // Focus can also arrive from another output, whose floaters stay put.
        let left = moves
            .iter()
            .copied()
            .filter(|moved| moved.from == old.id)
            .collect::<Vec<_>>();
        sticky::restore(old, &left);
    }

    /// The workspace focus arrived at. A sticky root reaches it only once the
    /// move that carries it has run, which is after this event.
    fn entering(&self, current: &mut Node, moves: &[&StickyMove]) {
        if let Some(settled) = self
            .settled
            .and_then(|settled| settled.workspace_by_tree_id(current.id))
        {
            *current = settled.clone();
            current.focused = true;
        }
        sticky::remove(current, moves);
    }

    /// An emptied workspace holds nothing, bar a sticky root that outlives
    /// its last container.
    fn emptied(&self, current: &mut Node) {
        current.nodes.clear();
        current.floating_nodes.clear();
        current.focus.clear();
        let sticky_root = self
            .sticky_moves
            .iter()
            .rfind(|moved| moved.from == current.id)
            .map(|moved| &moved.root);
        match sticky_root {
            None => {
                if self.has_workspace_move && !self.suppress_workspace_moves {
                    current.layout = NodeLayout::SplitH;
                    current.orientation = "horizontal".into();
                }
                if let NodeProperties::Workspace(properties) = &mut current.properties {
                    properties.representation = None;
                }
            }
            Some(root) => {
                if let NodeProperties::Workspace(properties) = &mut current.properties {
                    properties.representation = Some(if root.nodes.is_empty() {
                        "V[]".into()
                    } else {
                        "H[]".into()
                    });
                }
            }
        }
        current.focused = false;
    }
}

/// A moved workspace arrives unfocused, and sway refocuses the view it
/// carried right after the move.
fn moved_focus(current: &mut Node) -> Option<Event> {
    let focused = find_focused_node(current).cloned();
    clear_workspace_focus(current, false);
    focused.map(|container| Event::SwayWindowChanged {
        change: "focus".into(),
        container: container_value(&container),
    })
}

/// Sway emits init when it creates the empty workspace, before the command
/// moves a container into it.
fn init(current: &mut Node) {
    current.nodes.clear();
    current.floating_nodes.clear();
    current.focus.clear();
    current.focused = false;
    if let NodeProperties::Workspace(properties) = &mut current.properties {
        properties.representation = None;
    }
}
