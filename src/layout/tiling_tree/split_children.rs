use std::ops::Deref;

use super::{Layout, NodeId};

/// A split's ordered children and their fractions on both axes. Structural
/// edits keep the fractions paired with their children; callers can only
/// mutate the active fractions through a fixed-length slice.
#[derive(Debug, Clone)]
pub struct SplitChildren<C = NodeId> {
    children: Vec<C>,
    percents: Vec<f64>,
    fraction_axis: Option<Layout>,
    latent_shares: Vec<(NodeId, f64)>,
}

impl<C> Default for SplitChildren<C> {
    fn default() -> Self {
        Self {
            children: Vec::new(),
            percents: Vec::new(),
            fraction_axis: None,
            latent_shares: Vec::new(),
        }
    }
}

impl<C> Deref for SplitChildren<C> {
    type Target = [C];

    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl<'a, C> IntoIterator for &'a SplitChildren<C> {
    type Item = &'a C;
    type IntoIter = std::slice::Iter<'a, C>;

    fn into_iter(self) -> Self::IntoIter {
        self.children.iter()
    }
}

impl<C> SplitChildren<C> {
    pub(super) fn new(children: [C; 1]) -> Self {
        Self::from_shares(children.map(|child| (child, 1.)))
    }

    pub(super) fn from_shares(entries: impl IntoIterator<Item = (C, f64)>) -> Self {
        let (children, percents) = entries.into_iter().unzip();
        Self {
            children,
            percents,
            ..Self::default()
        }
    }

    pub(super) fn as_slice(&self) -> &[C] {
        &self.children
    }

    pub(super) fn percents(&self) -> &[f64] {
        &self.percents
    }

    pub(super) fn percents_mut(&mut self) -> &mut [f64] {
        &mut self.percents
    }

    pub(super) fn try_map<D, E>(
        self,
        mut f: impl FnMut(C) -> Result<D, E>,
    ) -> Result<SplitChildren<D>, E> {
        Ok(SplitChildren {
            children: self
                .children
                .into_iter()
                .map(&mut f)
                .collect::<Result<_, _>>()?,
            percents: self.percents,
            fraction_axis: self.fraction_axis,
            latent_shares: self.latent_shares,
        })
    }

    pub(super) fn map<D>(self, mut f: impl FnMut(C) -> D) -> SplitChildren<D> {
        SplitChildren {
            children: self.children.into_iter().map(&mut f).collect(),
            percents: self.percents,
            fraction_axis: self.fraction_axis,
            latent_shares: self.latent_shares,
        }
    }

    pub(super) fn normalize(&mut self) -> bool {
        let total: f64 = self.percents.iter().sum();
        if total > 0. {
            for share in &mut self.percents {
                *share /= total;
            }
            true
        } else {
            false
        }
    }
}

impl<W: super::LayoutElement> SplitChildren<super::DetachedNode<W>> {
    pub(super) fn iter_mut(&mut self) -> std::slice::IterMut<'_, super::DetachedNode<W>> {
        self.children.iter_mut()
    }
}

impl SplitChildren {
    pub(super) fn index(&self, child: NodeId) -> Option<usize> {
        self.children.iter().position(|id| *id == child)
    }

    pub(super) fn percent(&self, child: NodeId) -> Option<f64> {
        self.index(child)
            .and_then(|index| self.percents.get(index))
            .copied()
    }

    pub(super) fn set_percent(&mut self, child: NodeId, share: f64) {
        if let Some(slot) = self
            .index(child)
            .and_then(|index| self.percents.get_mut(index))
        {
            *slot = share;
        }
    }

    pub(super) fn insert_fresh(&mut self, index: usize, child: NodeId) {
        // Sway adds the average share, then normalizes in child order. The
        // float operations matter: `resize` compares fractions bitwise.
        let existing: f64 = self.percents.iter().sum();
        let share = if self.is_empty() || existing <= 0. {
            1.
        } else {
            existing / self.len() as f64
        };
        self.insert(index, child, share);
        self.normalize();
    }

    pub(super) fn share_as_fresh(&mut self, fresh: &[NodeId]) {
        let (count, total) = self
            .children
            .iter()
            .zip(&self.percents)
            .filter(|(child, _)| !fresh.contains(child))
            .fold((0usize, 0.), |(count, total), (_, percent)| {
                (count + 1, total + percent)
            });
        let share = if count == 0 { 1. } else { total / count as f64 };
        for (child, percent) in self.children.iter().zip(&mut self.percents) {
            if fresh.contains(child) {
                *percent = share;
            }
        }
        self.normalize();
    }

    pub(super) fn insert_halving(&mut self, index: usize, child: NodeId, target: NodeId) -> bool {
        let Some(share) = self
            .index(target)
            .and_then(|index| self.percents.get_mut(index))
        else {
            return false;
        };
        *share /= 2.;
        let share = *share;
        self.insert(index, child, share);
        true
    }

    pub(super) fn insert_at_share(&mut self, index: usize, child: NodeId, share: f64) {
        for percent in &mut self.percents {
            *percent *= 1. - share;
        }
        self.insert(index, child, share);
    }

    fn insert(&mut self, index: usize, child: NodeId, share: f64) {
        let index = index.min(self.len());
        self.children.insert(index, child);
        self.percents.insert(index, share);
    }

    pub(super) fn remove(&mut self, child: NodeId) {
        if let Some(index) = self.index(child) {
            self.children.remove(index);
            self.percents.remove(index);
            self.latent_shares.retain(|(id, _)| *id != child);
            // Rescale against what the remaining siblings actually hold,
            // not against 1 - removed. An all-zero remainder splits evenly.
            if !self.normalize() && !self.is_empty() {
                let equal = 1. / self.len() as f64;
                self.percents.fill(equal);
            }
        }
    }

    /// A replacement inherits the old child's fractions on both axes.
    pub(super) fn replace(&mut self, old: NodeId, new: NodeId) -> Option<()> {
        let slot = self.children.iter_mut().find(|child| **child == old)?;
        *slot = new;
        self.remap_latent(|id| if id == old { new } else { id });
        Some(())
    }

    pub(super) fn swap_order(&mut self, first: usize, second: usize) {
        self.children.swap(first, second);
        self.percents.swap(first, second);
    }

    /// Unlike reordering, `swap_places` trades both fractions between children.
    pub(super) fn swap_places(&mut self, first: usize, second: usize) {
        let (Some(&a), Some(&b)) = (self.get(first), self.get(second)) else {
            return;
        };
        self.children.swap(first, second);
        self.remap_latent(|id| {
            if id == a {
                b
            } else if id == b {
                a
            } else {
                id
            }
        });
    }

    pub(super) fn move_to(&mut self, old_index: usize, new_index: usize) {
        let child = self.children.remove(old_index);
        let share = self.percents.remove(old_index);
        self.insert(new_index, child, share);
    }

    /// Replaces a squashed container with the inner split's children. A
    /// directional move reverses them and uses their own fractions rather
    /// than dividing the removed container's fraction among them.
    pub(super) fn adopt(&mut self, old: NodeId, inner: &Self, directional: bool) -> Option<()> {
        let index = self.index(old)?;
        self.children.remove(index);
        let share = self.percents.remove(index);
        for (offset, (&child, &percent)) in inner.children.iter().zip(&inner.percents).enumerate() {
            if directional {
                self.insert(index, child, percent);
            } else {
                self.insert(index + offset, child, share * percent);
            }
        }
        if directional {
            self.normalize();
        }
        self.latent_shares.retain(|(id, _)| *id != old);
        self.latent_shares.extend_from_slice(&inner.latent_shares);
        Some(())
    }

    pub(super) fn fraction_axis(&self) -> Option<Layout> {
        self.fraction_axis
    }

    pub(super) fn remember_fraction_axis(&mut self, layout: Layout) {
        self.fraction_axis.get_or_insert(layout);
    }

    /// Sway keeps a width and height fraction on every container. On an axis
    /// change, park the old fractions and give children with no new fraction
    /// the average of those already set (`apply_horiz_layout`/`apply_vert_layout`).
    pub(super) fn sync_fraction_axis(&mut self, axis: Layout) {
        if !matches!(axis, Layout::SplitH | Layout::SplitV) {
            return;
        }
        if self.fraction_axis.is_some_and(|old| old != axis) {
            let latent = std::mem::take(&mut self.latent_shares);
            let mut shares: Vec<f64> = self
                .children
                .iter()
                .map(|child| {
                    latent
                        .iter()
                        .find(|(id, _)| id == child)
                        .map_or(0., |(_, share)| *share)
                })
                .collect();
            let (known, total) = shares
                .iter()
                .filter(|share| **share > 0.)
                .fold((0usize, 0.), |(count, sum), share| (count + 1, sum + share));
            let fresh = if known == 0 { 1. } else { total / known as f64 };
            for share in shares.iter_mut().filter(|share| **share <= 0.) {
                *share = fresh;
            }
            let sum: f64 = shares.iter().sum();
            if sum > 0. && sum.is_finite() {
                for share in &mut shares {
                    *share /= sum;
                }
                self.latent_shares = self
                    .children
                    .iter()
                    .copied()
                    .zip(self.percents.iter().copied())
                    .collect();
                self.percents = shares;
            }
        }
        self.fraction_axis = Some(axis);
    }

    pub(super) fn latent_share(&self, child: NodeId) -> Option<f64> {
        self.latent_shares
            .iter()
            .find(|(id, _)| *id == child)
            .map(|(_, share)| *share)
    }

    pub(super) fn set_latent_share(&mut self, child: NodeId, share: f64) {
        debug_assert!(self.contains(&child));
        self.latent_shares.retain(|(id, _)| *id != child);
        self.latent_shares.push((child, share));
    }

    pub(super) fn remap_latent(&mut self, mut f: impl FnMut(NodeId) -> NodeId) {
        for (id, _) in &mut self.latent_shares {
            *id = f(*id);
        }
    }
}
