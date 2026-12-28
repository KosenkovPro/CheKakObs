use super::*;

impl Desk {
    pub(super) fn reorder_behind_graph(&self, role: usize) -> bool {
        self.graph.is_some()
            || self
                .row_graph(if role >= 2 {
                    &self.grid.branches[role - 2].1.branch_links
                } else {
                    &self.main_links[usize::from(role != self.pane_role(false))]
                })
                .is_some()
    }

    // Drag targets count the spacer and web pages. The mixed document order
    // used by desktop_views and the nested strips excludes both.
    pub(crate) fn move_graph_document(
        &mut self,
        (from_other, other): (bool, bool),
        key: Pick,
        boundary: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if (from_other || other) && self.split.is_none() {
            return Some(false);
        }
        let source = self.pane_role(from_other);
        let role = self.pane_role(other);
        if !self.reorder_behind_graph(role) && !self.reorder_behind_graph(source) {
            return None;
        }
        let row = self.pane_row(self.strip_tabs(other).len(), other);
        let at = row
            .order
            .iter()
            .take(boundary)
            .filter(|&&id| row.document(id) || row.file(id).is_some())
            .count();
        if source == role {
            Some(self.reorder_in_place(role, &key, at, cx).is_ok())
        } else {
            Some(self.transfer_grid((source, role), key, at, None, w, cx))
        }
    }

    // Leave graph ownership, focus, hidden editors and selected files alone.
    // Activating a branch to rebuild its split would replace the visible graph.
    pub(super) fn reorder_in_place(
        &mut self,
        role: usize,
        key: &Pick,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.graph_tabs().any(|g| g.busy(cx))
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || !self.guard_file_edit(cx)
        {
            return Err("Finish editing before reordering tabs");
        }
        let current = self.pane_role(false);
        let mut row = self.visual_keys(role);
        if at > row.len() || !row.contains(key) {
            return Err("Tab order changed");
        }
        let peer = if role >= 2 {
            let pane = &mut self.grid.branches[role - 2].1;
            Some((&mut pane.state, &mut pane.branch_links))
        } else if role != current {
            Some((
                &mut self.split.as_mut().ok_or("Group closed")?.state,
                &mut self.main_links[1],
            ))
        } else {
            None
        };
        let (peer, links) = match peer {
            Some((state, links)) => (Some(state), links),
            None => (None, &mut self.main_links[0]),
        };
        let selected = peer
            .as_ref()
            .map_or(self.empty_tabs.as_slice(), |p| p.empty_tabs.as_slice())
            .iter()
            .position(|&b| b)
            .map(Pick::Blank);
        insert(&mut row, at, key, false);
        let out = Slots::pack(&row, selected.as_ref());
        if let Pick::Blank(old) = key {
            let new = row
                .iter()
                .take_while(|k| *k != key)
                .filter(|k| matches!(k, Pick::Blank(_)))
                .count();
            if new != *old {
                let quick = links.quick_tabs.remove(old);
                let link = links.remove_link(*old);
                links.insert_link(new, link);
                if let Some(q) = quick {
                    links.quick_tabs.insert(new, q);
                }
            }
        }
        if let Some(state) = peer {
            let order: std::collections::HashMap<_, _> = out
                .notes
                .iter()
                .enumerate()
                .map(|(i, path)| (path, i))
                .collect();
            state
                .other
                .sort_by_key(|v| order.get(&v.path).copied().unwrap_or(usize::MAX));
            state.empty_tabs = out.blanks;
            state.empty_slots = out.slots;
            state.file_slots = out.files;
        } else {
            self.empty_tabs = out.blanks;
            self.empty_slots = out.slots;
            self.file_slots = out.files;
            if let Some(p) = &mut self.split {
                p.state.current = out.notes;
            } else {
                self.order_tabs(out.notes);
            }
        }
        cx.notify();
        Ok(())
    }
}
