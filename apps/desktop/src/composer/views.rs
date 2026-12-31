use super::*;

impl Tab {
    fn needs_merge_protection(&self, cx: &App) -> bool {
        self.opening
            || self.conflict.is_some()
            || self.draft.is_some()
            || self.e.read(cx).is_composing()
            || self.committed_dirty(cx)
    }
}

impl Desk {
    // False means that the old editor must keep its own path for recovery.
    // Called after the disk transaction, before remapping navigation history.
    pub(super) fn merge_editor_views(
        &mut self,
        old: &str,
        new: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let find = |path: &str| {
            self.tabs
                .iter()
                .chain(self.linked_sources.values())
                .find(|t| t.n.path == path)
        };
        let Some(source) = find(old) else { return true };
        if source.needs_merge_protection(cx) {
            return false;
        }
        let Some(destination) = find(new) else {
            return true;
        };
        let from = source.e.entity_id();
        let to = destination.e.entity_id();
        if from == to {
            return true;
        }
        let protected = destination.needs_merge_protection(cx);

        // A parked editor owns only mirrors. Prefer keeping the writable
        // tab and its window whenever the destination is only a mirror.
        if let Some(tab) = self.linked_sources.remove(&from) {
            self.transfer_linked_views(&tab, to, new, cx);
            return true;
        }
        if self.linked_sources.contains_key(&to) {
            if protected {
                return false;
            }
            if let Some(tab) = self.linked_sources.remove(&to) {
                self.transfer_linked_views(&tab, from, new, cx);
            }
            return true;
        }

        let Some(index) = self.tabs.iter().position(|t| t.e.entity_id() == from) else {
            return false;
        };
        let window = self.tabs[index].popout;
        let visual = self.detach_window_slot(window, from);
        if let Some(rank) = self
            .group_tabs()
            .iter()
            .position(|t| t.e.entity_id() == from)
        {
            self.forget_note_rank(rank);
            self.empty_slots.close_note(rank);
        }
        let before = self.tabs.remove(index);
        self.transfer_linked_views(&before, to, new, cx);
        if self.active == index {
            self.active = self
                .tabs
                .iter()
                .position(|t| t.e.entity_id() == to)
                .unwrap_or_default();
        } else if self.active > index {
            self.active -= 1;
        }
        self.empty_slots.retain_notes(self.group_tabs().len());
        if let Some(h) = window {
            self.finish_trashed_window_tab(h, visual, from, cx);
        }
        true
    }
}
