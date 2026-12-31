use super::*;

fn same_address(a: &vault::ReadingLine, b: &vault::ReadingLine) -> bool {
    a.depth == b.depth
        && a.source_row == b.source_row
        && a.origin
            .as_ref()
            .zip(b.origin.as_ref())
            .is_some_and(|(x, y)| x.path == y.path && x.revision == y.revision)
}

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
        if !old.multiple.is_empty() {
            let ranges = old.literal_ranges(before, rows, &self.selection_hidden(rows))?;
            let mut selected = Selection::default();
            selected.project_ranges(ranges, after, next, &self.selection_hidden(next))?;
            return Some(selected);
        }
        let (anchor, head) = old
            .cells
            .as_ref()
            .map_or((old.anchor, old.head), |c| (c.anchor, c.head));
        let span = anchor.0.min(head.0)..=anchor.0.max(head.0);
        let previous = rows.get(span.clone())?;
        let start = transfer::Location::capture(rows, *span.start())?.locate(next)?;
        let shifted = start..start.checked_add(previous.len())?;
        let current = next.get(shifted.clone())?;
        let anchor = (start + (anchor.0 - span.start()), anchor.1);
        let head = (start + (head.0 - span.start()), head.1);
        for (a, b) in previous.iter().zip(current) {
            if !same_address(a, b)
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
        if hidden[shifted] != self.selection_hidden(rows)[span]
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
