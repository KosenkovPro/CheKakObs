use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Source {
    pub anchor: usize,
    pub head: usize,
}

impl Source {
    fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn point(rows: &[vault::ReadingLine], at: usize, end: bool) -> Option<PointInText> {
        for (i, line) in rows.iter().enumerate() {
            if line.depth != 0 || line.origin.is_none() || !selectable(line) {
                continue;
            }
            for (shown, base) in &line.source_map {
                let Some(delta) = at.checked_sub(*base) else {
                    continue;
                };
                if delta > shown.len() || (end && delta == 0) || (!end && delta == shown.len()) {
                    continue;
                }
                let byte = shown.start + delta;
                if byte >= prefix(line) && line.text.is_char_boundary(byte) {
                    return Some((i, byte));
                }
            }
        }
        None
    }

    pub(crate) fn from_editor(editor: &EditorState) -> Option<Self> {
        if editor.is_composing() || editor.selection_summary().0 != 1 {
            return None;
        }
        let range = editor.selected_range();
        if range.is_empty() {
            return None;
        }
        let (anchor, head) = if editor.is_selection_reversed() {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        Some(Self { anchor, head })
    }

    pub(crate) fn apply(self, editor: &Entity<EditorState>, cx: &mut App) {
        let range = self.range();
        let state = editor.read(cx);
        if state.is_composing()
            || state.selection_summary().0 != 1
            || !state.text().is_char_boundary(range.start)
            || !state.text().is_char_boundary(range.end)
            || Self::from_editor(state) == Some(self)
        {
            return;
        }
        editor.update(cx, |field, cx| {
            crate::groups::reveal_selection(field, &range, cx);
            field.set_selected_range_with_direction(range, self.anchor > self.head, cx);
        });
    }
}

impl Selection {
    // Every visible byte must be copied literally. Never include a hidden
    // delimiter, list marker, embed, folded row or synthetic table separator.
    pub(crate) fn source(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<Source> {
        let (first, source) = if self.rectangle(page).is_some() {
            self.cell_source(page, rows, hidden)?
        } else {
            self.origin_selection(page, rows, hidden)?
        };
        (rows[first].depth == 0).then_some(source)
    }

    /// The same file can appear twice, even at the same nesting depth. Only a
    /// single rendered occurrence can supply both ends of an editor selection.
    pub(crate) fn origin_selection(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<(usize, Source)> {
        if self.dragging {
            return None;
        }
        let ((first, left), (last, right)) = self.bounds(page)?;
        let origin = rows.get(first)?.origin.as_ref()?;
        let mut start = None;
        let mut end = None;
        let mut previous = None;
        for (offset, line) in rows.get(first..=last)?.iter().enumerate() {
            let i = first + offset;
            if *hidden.get(i)?
                || !Arc::ptr_eq(line.origin.as_ref()?, origin)
                || line.depth != rows[first].depth
                || !selectable(line)
            {
                return None;
            }
            let a = if i == first { left } else { prefix(line) };
            let b = if i == last { right } else { line.text.len() };
            if a < prefix(line)
                || line
                    .table
                    .as_ref()
                    .is_some_and(|table| !table.cells.iter().any(|c| a >= c.start && b <= c.end))
            {
                return None;
            }
            let range = line.literal_source(a..b)?;
            if let Some(prev) = end {
                if prev + 1 != range.start || previous != Some(line.source_row) {
                    return None;
                }
            }
            start.get_or_insert(range.start);
            end = Some(range.end);
            previous = line
                .layout
                .last_source_row
                .unwrap_or(line.source_row)
                .checked_add(1);
        }
        let (anchor, head) = if self.anchor > self.head {
            (end?, start?)
        } else {
            (start?, end?)
        };
        Some((first, Source { anchor, head }))
    }

    /// Map the logical rectangle to the editor's canonical pair of whole
    /// Markdown cells. The delimiter row is absent from the reader.
    pub(crate) fn cell_source(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<(usize, Source)> {
        if self.dragging {
            return None;
        }
        let rect = self.rectangle(page)?;
        let [(top, left), (bottom, right)] = rect.corners();
        let first = rows.get(top)?;
        let origin = first.origin.as_ref()?;
        let mut expected = first.table.as_ref()?.original.row;
        for (dy, line) in rows.get(top..=bottom)?.iter().enumerate() {
            let table = line.table.as_ref()?;
            let row = &table.original;
            if *hidden.get(top + dy)?
                || !rect.same(table)
                || !row.complete()
                || row.divider()
                || row.row != expected
                || right >= row.cells.len()
                || right >= table.cells.len()
                || line.depth != first.depth
                || !Arc::ptr_eq(line.origin.as_ref()?, origin)
            {
                return None;
            }
            expected = row.row + if row.row == row.header { 2 } else { 1 };
        }
        let content = |y: usize, x: usize| {
            let t = rows.get(y)?.table.as_ref()?;
            let base = t.original.source.start;
            let cell = t.original.cells.get(x)?;
            let local = cell.start.checked_sub(base)?..cell.end.checked_sub(base)?;
            let r = vault::cell_content(&t.raw, local)?;
            Some(base + r.start..base + r.end)
        };
        let start = content(top, left)?.start;
        let end = content(bottom, right)?.end;
        let (anchor, head) = if rect.anchor > rect.head {
            (end, start)
        } else {
            (start, end)
        };
        Some((top, Source { anchor, head }))
    }

    pub(crate) fn editor_target(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<(
        crate::reading::source::Target,
        crate::reading::source::Action,
    )> {
        if let Some((top, source)) = self.cell_source(page, rows, hidden) {
            return Some((
                crate::reading::source::Target::new(&rows[top], page)?,
                crate::reading::source::Action::SelectedCells(source.anchor, source.head),
            ));
        }
        let (first, source) = self.origin_selection(page, rows, hidden)?;
        let target = crate::reading::source::Target::new(&rows[first], page)?;
        Some((
            target,
            crate::reading::source::Action::Selected(source.anchor, source.head),
        ))
    }

    pub(crate) fn select_source(
        &mut self,
        source: Source,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<()> {
        let range = source.range();
        if range.is_empty() {
            return None;
        }
        let first = Source::point(rows, range.start, false)?;
        let last = Source::point(rows, range.end, true)?;
        let (anchor, head) = if source.anchor > source.head {
            (last, first)
        } else {
            (first, last)
        };
        let next = Self {
            page: Arc::downgrade(page),
            anchor,
            head,
            layouts: self.layouts.clone(),
            ..Default::default()
        };
        if next.source(page, rows, hidden) != Some(source) {
            return None;
        }
        *self = next;
        Some(())
    }

    fn restore_cells(
        &mut self,
        source: Source,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<()> {
        let locate = |at: usize| {
            rows.iter().enumerate().find_map(|(i, line)| {
                let row = &line.table.as_ref()?.original;
                if line.depth != 0 || at < row.source.start || at > row.source.end {
                    return None;
                }
                let x = row
                    .cells
                    .iter()
                    .position(|c| c.start <= at && at <= c.end)?;
                Some((i, x))
            })
        };
        let anchor = locate(source.anchor)?;
        let head = locate(source.head)?;
        let mut next = Self {
            layouts: self.layouts.clone(),
            ..Default::default()
        };
        next.select_cells(page, rows, hidden, anchor, head).ok()?;
        // Never expand a partial text selection to whole cells.
        if next.cell_source(page, rows, hidden)?.1 != source {
            return None;
        }
        *self = next;
        Some(())
    }

    pub(crate) fn show_editor_selection(
        &mut self,
        editor: &EditorState,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        scroll: &Viewport,
    ) {
        if let Some(source) = Source::from_editor(editor)
            && self
                .select_source(source, page, rows, hidden)
                .or_else(|| self.restore_cells(source, page, rows, hidden))
                .is_some()
        {
            let _ = self.reveal_endpoint(scroll, page, hidden, source.head > source.anchor);
        }
    }
}

impl Desk {
    pub(crate) fn selection_to_editor(
        &self,
        target: PaneTarget,
        editor: &Entity<EditorState>,
        cx: &mut App,
    ) {
        let (selection, rows, embeds) = if let Some(p) = target.pane(self) {
            (&p.selection, &p.page, &p.embeds)
        } else if target == PaneTarget::Active {
            (&self.reader_selection, &self.page, &self.embeds)
        } else {
            return;
        };
        if !selection.active(&embeds.sources) || embeds.draft_render.is_some() {
            return;
        }
        let Some(map) = &embeds.viewport else { return };
        let text = editor.read(cx).committed_text();
        if !map.matches_source(text) && &map.source != text {
            return;
        }
        if let Some(source) = selection.source(&embeds.sources, rows, &self.selection_hidden(rows))
        {
            source.apply(editor, cx);
        }
    }

    pub(crate) fn selection_to_reader(
        &mut self,
        target: PaneTarget,
        editor: &Entity<EditorState>,
        cx: &App,
    ) {
        let state = editor.read(cx);
        if Source::from_editor(state).is_none() {
            return;
        }
        if target == PaneTarget::Active {
            let Some(t) = self
                .tabs
                .get(self.active)
                .filter(|t| t.reading && t.e == *editor && self.embeds.media_ready(t, cx))
            else {
                return;
            };
            let hidden = self.selection_hidden(&self.page);
            self.reader_selection.show_editor_selection(
                state,
                &self.embeds.sources,
                &self.page,
                &hidden,
                &t.reading_scroll,
            );
        } else if let Some(p) = target
            .pane(self)
            .filter(|p| p.state.reading && p.mirror == *editor)
            && p.embeds
                .viewport
                .as_ref()
                .is_some_and(|map| &map.source == state.committed_text())
        {
            let hidden = self.selection_hidden(&p.page);
            if let Some(p) = target.pane_mut(self) {
                p.selection.show_editor_selection(
                    state,
                    &p.embeds.sources,
                    &p.page,
                    &hidden,
                    &p.scroll,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_rows(src: &str) -> Vec<vault::ReadingLine> {
        let owner = Arc::new(vault::ReadingOrigin {
            path: "table.md".into(),
            revision: "saved".into(),
            base_path: None,
        });
        vault::markdown_rows(src)
            .into_iter()
            .filter(|r| !r.divider())
            .map(|r| vault::ReadingLine {
                origin: Some(owner.clone()),
                source_row: r.row as u32,
                table: Some(vault::ReadingRow {
                    raw: Arc::from(&src[r.source.clone()]),
                    cells: vec![0..0; r.cells.len()],
                    original: r,
                }),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn source_table_actions_resolve_beyond_visible_card_rows() {
        use crate::reading::source::{Action, table};
        let src = "| A | B |\n| --- | --- |\n| C | D |\n| E | F |";
        let rows = table_rows(src);
        let t = rows[1].table.as_ref().unwrap();
        assert!(table::part_action(t, "copyColumn", None).is_none());
        assert!(table::part_action(t, "selectRow", Some(0)).is_none());
        assert!(table::part_action(t, "selectColumn", Some(2)).is_none());
        for (key, column, expected) in [
            ("copyRow", None, "C\tD"),
            ("copyColumn", Some(1), "B\nD\nF"),
            ("copyTable", None, "A\tB\nC\tD\nE\tF"),
        ] {
            let Some(Action::TablePart(start, end, scope, true)) =
                table::part_action(t, key, column)
            else {
                panic!("Missing table action")
            };
            let content = vault::cell_content(src, start..end).unwrap();
            assert_eq!(
                vault::copy_table_part(src, content.clone(), scope).unwrap(),
                expected
            );
            let span = vault::table_selection(src, content, scope).unwrap();
            assert_eq!(vault::copy_cells(src, span).unwrap(), expected);
        }
    }

    #[test]
    fn table_parts_stay_in_one_occurrence_and_preserve_selection_on_error() {
        let page = Arc::new(Page::default());
        let src = "| A | B |\n| --- | --- |\n| C | D |";
        let mut rows = table_rows(src);
        rows.extend(table_rows(src));
        let hidden = [false; 4];
        let mut selected = Selection::default();
        for (part, corners) in [
            (TablePart::Cell(1), [(3, 1), (3, 1)]),
            (TablePart::Row, [(3, 0), (3, 1)]),
            (TablePart::Table, [(2, 0), (3, 1)]),
            (TablePart::Column(0), [(2, 0), (3, 0)]),
        ] {
            selected
                .select_part(&page, &rows, &hidden, 3, part)
                .unwrap();
            assert_eq!(selected.rectangle(&page).unwrap().corners(), corners);
        }
        let folded = [false, false, true, false];
        assert!(
            selected
                .select_part(&page, &rows, &folded, 3, TablePart::Table)
                .is_err()
        );
        assert!(
            selected
                .select_part(&page, &rows, &hidden, 2, TablePart::Column(2))
                .is_err()
        );
        assert_eq!(
            selected.rectangle(&page).unwrap().corners(),
            [(2, 0), (3, 0)]
        );
    }

    #[test]
    fn reading_rectangle_round_trip_requires_whole_visible_cells() {
        let page = Arc::new(Page::default());
        let src = "| First | Second | Last |\n| --- | --- | --- |\n| **é** |   | Z |";
        let rows = table_rows(src);
        let hidden = [false; 2];
        let mut selected = Selection::default();
        selected
            .select_cells(&page, &rows, &hidden, (1, 0), (0, 1))
            .unwrap();
        let source = selected.source(&page, &rows, &hidden).unwrap();
        assert!(source.anchor > source.head);
        assert_eq!(
            source.range(),
            vault::table_selection(src, source.range(), vault::TableCopy::Range).unwrap()
        );
        assert!(
            selected
                .editor_target(&page, &rows, &[false, true])
                .is_none()
        );
        let mut restored = Selection::default();
        restored
            .restore_cells(source, &page, &rows, &hidden)
            .unwrap();
        assert_eq!(
            restored.rectangle(&page).unwrap().corners(),
            [(0, 0), (1, 1)]
        );
        let partial = Source {
            head: source.head + 1,
            ..source
        };
        assert!(
            restored
                .restore_cells(partial, &page, &rows, &hidden)
                .is_none()
        );
        selected
            .select_cells(&page, &rows, &hidden, (1, 1), (1, 1))
            .unwrap();
        assert!(
            selected
                .source(&page, &rows, &hidden)
                .unwrap()
                .range()
                .is_empty()
        );
    }

    #[test]
    fn embedded_selection_requires_one_occurrence_and_visible_literal_bytes() {
        let page = Arc::new(Page::default());
        let origin = || {
            Arc::new(vault::ReadingOrigin {
                path: "nested.md".into(),
                revision: "same".into(),
                base_path: None,
            })
        };
        let owner = origin();
        let mut rows = [0, 1].map(|i| vault::ReadingLine {
            origin: Some(owner.clone()),
            depth: 1,
            source_row: i as u32,
            text: "Жа".into(),
            source_map: vec![(0..3, 10 + i * 4)],
            ..Default::default()
        });
        let selected = Selection {
            page: Arc::downgrade(&page),
            anchor: (1, 2),
            head: (0, 2),
            ..Default::default()
        };
        let visible = [false; 2];
        assert!(selected.source(&page, &rows, &visible).is_none());
        let (_, range) = selected.origin_selection(&page, &rows, &visible).unwrap();
        assert_eq!((range.anchor, range.head), (16, 12));
        assert!(
            selected
                .editor_target(&page, &rows, &[false, true])
                .is_none()
        );
        rows[1].origin = Some(origin());
        assert!(selected.editor_target(&page, &rows, &visible).is_none());
        rows[1].origin = Some(owner);
        rows[1].source_map[0].1 += 1;
        assert!(selected.editor_target(&page, &rows, &visible).is_none());
    }
}
