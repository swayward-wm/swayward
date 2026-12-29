//! Seat focus and floating visibility are separate from each tree's focus history.

use super::{LayoutElement, TilingTree};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum LayerFocus {
    #[default]
    Tiling,
    Floating,
    Workspace,
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct FocusState {
    /// Floating focus overrides the tiling tree. Otherwise the tree owns node focus (its
    /// root is the workspace); this records the target when the tree has no children.
    /// `Tiling` in that case leaves the workspace node unselected.
    fallback: LayerFocus,
    /// Keep floaters visible over tiled fullscreen, independently of seat focus.
    raised: bool,
}

impl FocusState {
    pub(super) fn layer<W: LayoutElement>(self, tiling: &TilingTree<W>) -> LayerFocus {
        if self.is_floating() {
            LayerFocus::Floating
        } else if tiling.root_is_focused()
            || self.fallback == LayerFocus::Workspace && tiling.is_empty()
        {
            LayerFocus::Workspace
        } else {
            LayerFocus::Tiling
        }
    }

    pub(super) fn is_floating(self) -> bool {
        self.fallback == LayerFocus::Floating
    }

    pub(super) fn floaters_are_raised(self) -> bool {
        self.raised
    }

    pub(super) fn select_floating(&mut self) {
        *self = Self {
            fallback: LayerFocus::Floating,
            raised: true,
        };
    }

    pub(super) fn select_tiling(&mut self) {
        *self = Self::default();
    }

    /// Select the tiling tree but keep floaters visible. With no tiling children, the
    /// seat lands on the workspace itself rather than on a floating view.
    pub(super) fn select_tiling_with_floaters_raised(&mut self) {
        *self = Self {
            fallback: LayerFocus::Workspace,
            raised: true,
        };
    }

    /// Focus-follows-mouse changes focus without lowering the previously visible floaters.
    pub(super) fn select_tiling_without_lowering_floaters(&mut self) {
        if self.is_floating() {
            self.select_tiling_with_floaters_raised();
        }
    }

    /// Restore a saved selection after restoring the trees' focus nodes.
    pub(super) fn restore(&mut self, previous: Self) {
        *self = previous;
    }
}
