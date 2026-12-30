use std::collections::hash_map::Entry;

use super::*;

impl Swayward {
    pub fn set_mark(&mut self, window: MappedId, mark: &str, add: bool, toggle: bool) {
        let had_mark = self.marks.get(mark) == Some(&window);
        if !add {
            if let Some(existing) = self.marks_by_window.remove(&window) {
                for mark in existing {
                    self.marks.remove(&mark);
                }
            }
        }
        self.unmark(None, Some(mark));
        if !toggle || !had_mark {
            self.marks.insert(mark.to_owned(), window);
            self.marks_by_window
                .entry(window)
                .or_default()
                .push(mark.to_owned());
        }
    }

    pub(crate) fn remap_container_marks(&mut self, remapped: crate::layout::NodeRemap) {
        if remapped.is_empty() {
            return;
        }
        let moved = remapped
            .iter()
            .filter_map(|&(old, new)| Some((new, self.marks_by_container.remove(&old)?)))
            .collect::<Vec<_>>();
        if let Some(batches) = &mut self.command_node_remaps {
            batches.push(remapped);
        }
        for (new, marks) in moved {
            self.marks_by_container
                .entry(new)
                .or_default()
                .extend(marks);
        }
    }

    /// Call only once layout mutations and their node remaps are complete.
    pub(crate) fn prune_container_marks(&mut self) {
        if self.marks_by_container.is_empty() {
            return;
        }
        let layout = &self.layout;
        self.marks_by_container.retain(|&node, marks| {
            !marks.is_empty()
                && (layout.workspace_containing_node(node).is_some()
                    || layout.contains_hidden_scratchpad_node(node))
        });
    }

    /// Call after removing the window from the layout, which can reap its split.
    pub(crate) fn clear_window_command_state(&mut self, id: MappedId) {
        self.executed_for_window
            .retain(|(window, _, _)| *window != id);
        self.unmark(Some(id), None);
        self.prune_container_marks();
    }

    pub fn unmark(&mut self, window: Option<MappedId>, mark: Option<&str>) {
        match (window, mark) {
            (window, Some(mark))
                if window.is_none_or(|window| self.marks.get(mark) == Some(&window)) =>
            {
                if let Some(window) = self.marks.remove(mark) {
                    if let Entry::Occupied(mut entry) = self.marks_by_window.entry(window) {
                        entry.get_mut().retain(|existing| existing != mark);
                        if entry.get().is_empty() {
                            entry.remove();
                        }
                    }
                }
            }
            (Some(window), None) => {
                for mark in self.marks_by_window.remove(&window).unwrap_or_default() {
                    self.marks.remove(&mark);
                }
            }
            (None, None) => {
                self.marks.clear();
                self.marks_by_window.clear();
            }
            _ => {}
        }
    }
}
