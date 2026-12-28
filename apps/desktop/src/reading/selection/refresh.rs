use super::*;

impl Desk {
    // A render has a new generation even when its text is unchanged. Rebuild
    // endpoints only, never transplant measured geometry, gestures or tokens.
    pub(crate) fn refreshed_selection(
        &self,
        old: &Selection,
        before: &Arc<Page>,
        rows: &[vault::ReadingLine],
        after: &Arc<Page>,
        next: &[vault::ReadingLine],
    ) -> Option<Selection> {
        if old.dragging || !old.page.ptr_eq(&Arc::downgrade(before)) {
            return None;
        }
        let (anchor, head) = old
            .cells
            .as_ref()
            .map_or((old.anchor, old.head), |c| (c.anchor, c.head));
        let span = anchor.0.min(head.0)..=anchor.0.max(head.0);
        let previous = rows.get(span.clone())?;
        let current = next.get(span.clone())?;
        for (a, b) in previous.iter().zip(current) {
            let origin = a.origin.as_ref()?;
            let other = b.origin.as_ref()?;
            if origin.path != other.path
                || origin.revision != other.revision
                || a.depth != b.depth
                || a.source_row != b.source_row
                || a.source_map != b.source_map
                || a.text != b.text
                || selectable(a) != selectable(b)
                || prefix(a) != prefix(b)
                || a.table.as_ref().map(|t| &t.cells) != b.table.as_ref().map(|t| &t.cells)
            {
                return None;
            }
        }
        let hidden = self.selection_hidden(next);
        if hidden[span.clone()] != self.selection_hidden(rows)[span]
            || hidden[anchor.0]
            || hidden[head.0]
        {
            return None;
        }
        let mut selection = Selection::default();
        if old.cells.is_some() {
            selection
                .select_cells(after, next, &hidden, anchor, head)
                .ok()?;
        } else {
            selection.page = Arc::downgrade(after);
            selection.anchor = anchor;
            selection.head = head;
        }
        Some(selection)
    }
}
