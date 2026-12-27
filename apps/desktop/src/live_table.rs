use super::*;
use std::ops::Range;

// Preserve source indices and advance widths within each cell. Only align
// complete visual rows; a wrapped fragment must never shift off screen.
pub(super) fn align(
    rows: &[vault::MarkdownRow],
    start: usize,
    line: &mut ShapedLine,
    width: Pixels,
) {
    let Ok(i) = rows.binary_search_by_key(&start, |r| r.source.start) else {
        return;
    };
    let row = &rows[i];
    if row.source.len() != line.len()
        || row.cells.is_empty()
        || !line
            .runs
            .iter()
            .flat_map(|r| &r.glyphs)
            .map(|g| g.index)
            .is_sorted()
    {
        return;
    }
    let gutter = line.font_size;
    let col = (width - gutter) / row.cells.len() as f32;
    if col < gutter * 2. {
        return;
    }
    let mut shifts = Vec::new();
    let mut prev = 0;
    for (j, cell) in row.cells.iter().enumerate() {
        let l = cell.start - start;
        let r = cell.end - start;
        let x = col * j as f32;
        let left = line.x_for_index(l);
        let right = line.x_for_index(r);
        let free = col - gutter - (right - left);
        if free < px(0.) || left - line.x_for_index(prev) > gutter {
            return;
        }
        let pad = match row.align[j] {
            vault::ColumnAlignment::Right => free,
            vault::ColumnAlignment::Center => free * 0.5,
            _ => px(0.),
        };
        shifts.push((prev..l, x - line.x_for_index(prev)));
        shifts.push((l..r, x + gutter + pad - left));
        prev = r;
    }
    if line.width - line.x_for_index(prev) > gutter {
        return;
    }
    shifts.push((prev..line.len(), width - gutter - line.x_for_index(prev)));
    let mut runs = line.runs.clone();
    let mut shifts = shifts.into_iter().peekable();
    for run in &mut runs {
        run.glyphs = run
            .glyphs
            .iter()
            .cloned()
            .map(|mut g| {
                while shifts.peek().is_some_and(|(r, _)| r.end <= g.index) {
                    shifts.next();
                }
                if let Some((_, dx)) = shifts.peek() {
                    g.position.x += *dx;
                }
                g
            })
            .collect();
    }
    **line = Arc::new(LineLayout {
        font_size: line.font_size,
        width,
        ascent: line.ascent,
        descent: line.descent,
        runs,
        len: line.len(),
    });
}

impl Desk {
    pub(super) fn table_tab(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.workspace.live || self.preview() || self.special_view() {
            return false;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return false;
        };
        let Some(next) = editor_step(t, back, w, cx) else {
            return false;
        };
        match next {
            Step::Select(range) => t.e.update(cx, |e, cx| e.set_selected_range(range, cx)),
            Step::Append => self.action(Cmd::Table(vault::TableAction::AppendRow), w, cx),
        }
        true
    }
    pub(super) fn window_table_tab(
        &mut self,
        back: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        if !self.workspace.live || self.review.is_some() || self.move_progress.is_some() {
            return Ok(false);
        }
        let Some(tab) = self.window_tab(w.window_handle()) else {
            return Ok(false);
        };
        let Some(step) = editor_step(tab, back, w, cx) else {
            return Ok(false);
        };
        match step {
            Step::Select(range) => tab.e.update(cx, |e, cx| e.set_selected_range(range, cx)),
            Step::Append => self.format_note(
                tab.e.entity_id(),
                &Cmd::Table(vault::TableAction::AppendRow),
                w,
                cx,
            )?,
        }
        Ok(true)
    }
}

fn editor_step(t: &Tab, back: bool, w: &Window, cx: &App) -> Option<Step> {
    let e = t.e.read(cx);
    if t.opening
        || t.conflict.is_some()
        || !e.is_editable()
        || !e.focus_handle(cx).is_focused(w)
        || e.is_composing()
        || e.selections().len() != 1
    {
        return None;
    }
    t.live
        .next_cell(&e.value(), e.text(), e.selected_range(), back)
}

pub(super) enum Step {
    Select(Range<usize>),
    Append,
}

pub(super) fn next(
    src: &str,
    rows: &[vault::MarkdownRow],
    selection: Range<usize>,
    back: bool,
) -> Option<Step> {
    if let Some(r) = vault::adjacent_cell(src, rows, selection.clone(), back) {
        return Some(Step::Select(r));
    }
    let i = rows.partition_point(|r| r.source.end < selection.start);
    let r = rows.get(i)?;
    if r.divider() || selection.start < r.source.start || selection.end > r.source.end {
        return None;
    }
    if !back
        && r.cells
            .last()
            .is_some_and(|c| selection.start >= c.start && selection.end <= c.end)
    {
        return Some(Step::Append);
    }
    let at = if back { r.source.start } else { r.source.end };
    Some(Step::Select(at..at))
}

#[derive(Clone, Copy)]
pub(super) enum Cells {
    SelectRow,
    SelectColumn,
    SelectTable,
    CopyRange,
    CopyRow,
    CopyColumn,
    CopyTable,
    ClearContents,
    PasteBlock,
    PasteTable,
    ConvertTable,
}

/// Keep the current selection as the undo origin, even for an action on a
/// handle outside it. A single exact edit cannot run typing auto-pairs.
pub(crate) fn apply_edit(
    editor: &Entity<EditorState>,
    src: &str,
    edit: vault::FormatEdit,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<bool> {
    if !edit.body_only(src) {
        return Err("Проверьте границы таблицы и свойств заметки".into());
    }
    let selection_only = edit.range.is_empty() && edit.text.is_empty();
    let changed = src.get(edit.range.clone()) != Some(edit.text.as_str());
    editor.update(cx, |field, cx| {
        if field.is_composing() || !field.is_editable() || field.value().as_ref() != src {
            return Err("Редактор или текст таблицы изменился".into());
        }
        field.focus(w, cx);
        if changed && !field.replace_exact_edit(edit.range, edit.text, w, cx) {
            return Err("Редактор отклонил изменение таблицы".into());
        }
        if changed || selection_only {
            field.set_selections(edit.selections, cx);
        }
        Ok(changed)
    })
}

pub(super) const TABLE_CLIP: &str = "CheKakObs/table-tsv/v1";
fn table_clip(text: String) -> ClipboardItem {
    ClipboardItem::new_string_with_metadata(text, TABLE_CLIP.to_owned())
}
pub(super) fn read_cells(cx: &mut Context<Desk>) -> Option<String> {
    clipboard(cx).and_then(|item| item.text())
}
#[cfg(not(test))]
pub(super) fn clipboard(cx: &mut Context<Desk>) -> Option<ClipboardItem> {
    cx.read_from_clipboard()
}
#[cfg(not(test))]
pub(super) fn write_cells(text: String, cx: &mut App) {
    cx.write_to_clipboard(table_clip(text))
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_CLIP:std::cell::RefCell<Option<ClipboardItem>>=const{std::cell::RefCell::new(None)};
}
#[cfg(test)]
pub(super) fn clipboard(_cx: &mut Context<Desk>) -> Option<ClipboardItem> {
    TEST_CLIP.with_borrow(Clone::clone)
}
#[cfg(test)]
pub(super) fn write_cells(text: String, _cx: &mut App) {
    TEST_CLIP.with_borrow_mut(|v| *v = Some(table_clip(text)))
}
