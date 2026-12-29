//! Sway workspace identity: name, number and persistence.

use super::*;

/// A sway workspace's identity: the name clients address it by, its number, or both.
///
/// Sway keeps both on the workspace (`ws->name` and `ws->num`,
/// sway/sway/tree/workspace.c:235-258): `workspace 3` yields a number with no name,
/// `workspace web` a name with no number, and `workspace 3:web` both. Carrying the pair as
/// one value keeps the two halves from being swapped or applied separately on the way to
/// [`Workspace::set_sway_identity`], which is the only place a workspace becomes
/// addressable.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SwayIdentity {
    pub name: Option<String>,
    pub number: Option<i32>,
}

impl SwayIdentity {
    pub fn new(name: Option<String>, number: Option<i32>) -> Self {
        Self { name, number }
    }

    /// An identity that only numbers the workspace, as `workspace 3` does.
    pub fn numbered(number: i32) -> Self {
        Self {
            name: None,
            number: Some(number),
        }
    }
}

impl<W: LayoutElement> Workspace<W> {
    pub fn sway_name(&self) -> Option<String> {
        self.name
            .clone()
            .or_else(|| self.number.map(|number| number.to_string()))
    }

    /// The name a client sees for this workspace.
    ///
    /// `index` is only a fallback for the initial workspace before startup has assigned its
    /// sway identity; it resolves through [`Workspace::sway_display_number`], so the name and
    /// the number a client sees never disagree.
    pub fn sway_display_name(&self, index: usize) -> String {
        self.sway_name()
            .unwrap_or_else(|| self.sway_display_number(index).to_string())
    }

    /// The number a client sees for this workspace.
    ///
    /// `index` is only a fallback for the initial workspace before startup has
    /// assigned its sway identity.
    pub fn sway_display_number(&self, index: usize) -> i32 {
        self.number.unwrap_or_else(|| {
            self.name.as_ref().map_or_else(
                || i32::try_from(index + 1).unwrap_or(-1),
                |name| crate::layout::sway_workspace_num(name),
            )
        })
    }

    pub fn number(&self) -> Option<i32> {
        self.number
    }

    pub fn set_sway_identity(&mut self, identity: SwayIdentity) {
        self.name = identity.name;
        self.number = identity.number;
    }

    pub fn set_persistent_name(&mut self, name: String) {
        self.name = Some(name);
        self.number = None;
        self.persistent = true;
    }

    /// Whether this workspace outlives its last window.
    ///
    /// Only a configuration declaration earns that. A runtime
    /// `rename workspace` moves the name, not the declaration, so a workspace
    /// renamed away from its configured name becomes disposable again.
    pub fn set_persistent(&mut self, persistent: bool) {
        self.persistent = persistent;
    }

    /// Whether a client can address this workspace.
    ///
    /// A sway workspace is identified by a name, a number, or both. niri had
    /// only `name`, so the inherited checks asked about that one field; adding
    /// `number` left them answering a question nobody was asking. Every caller
    /// that means "is this workspace visible to clients" must use this.
    pub fn has_sway_identity(&self) -> bool {
        self.name.is_some() || self.number.is_some()
    }

    /// Whether the configuration declares this workspace, so it outlives its
    /// last window. Implies [`Workspace::has_sway_identity`], because a
    /// persistent workspace is always created with a name.
    pub fn is_persistent(&self) -> bool {
        self.persistent
    }

    /// Whether this workspace outlives focus leaving it.
    ///
    /// Deliberately *not* [`Workspace::has_sway_identity`]. A workspace that
    /// merely holds a number is addressable but disposable: measured on sway
    /// 1.11, focusing an empty workspace 7 and switching away leaves
    /// `get_workspaces` reporting no 7 at all, while an empty workspace that
    /// still holds focus is reported. Sway's `workspace_consider_destroy`
    /// (`sway/tree/workspace.c:314-331`) keeps only windows, the active
    /// workspace, or a seat's focus-inactive node — not config names. The
    /// `persistent` bit is niri's declared-workspace lifecycle, not sway
    /// `workspace <name> output <output>` assignments.
    pub fn must_be_kept(&self) -> bool {
        self.has_windows() || self.persistent
    }
}
