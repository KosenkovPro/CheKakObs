use super::*;
use std::ops::Range;

use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone)]
pub(super) struct Geometry {
    pub width: Pixels,
    pub gutter: Pixels,
    pub edges: Rc<[Pixels]>,
}

// Pick representative cells during the background Markdown pass. Shape at
// most two candidates per column when the table first enters the viewport.
#[derive(Default)]
pub(super) struct Samples(BTreeMap<usize, Vec<Sample>>);

#[derive(Default)]
struct Sample {
    longest: (usize, String),
    widest: (usize, String),
}

pub(super) fn samples(
    src: &str,
    rows: &[vault::MarkdownRow],
    parts: &projection::Parts,
) -> Samples {
    let mut result = Samples::default();
    let mut text = String::new();
    let mut next = 0;
    for row in rows {
        let columns = result
            .0
            .entry(row.header)
            .or_insert_with(|| (0..row.cells.len()).map(|_| Sample::default()).collect());
        for (cell, sample) in row.cells.iter().zip(columns) {
            text.clear();
            let mut at = cell.start;
            while next < parts.len() && parts[next].0.end <= at {
                next += 1;
            }
            // Measure the visible alias without its hidden URL.
            for (r, replacement) in &parts[next..] {
                if r.start >= cell.end {
                    break;
                }
                if r.start < at
                    || r.end > cell.end
                    || !src.is_char_boundary(r.start)
                    || !src.is_char_boundary(r.end)
                {
                    continue;
                }
                text.push_str(&src[at..r.start]);
                if let Some(ch) = replacement {
                    text.push(projection::measure_as(*ch));
                }
                at = r.end;
            }
            text.push_str(&src[at..cell.end]);
            if text.len() > 1024 || text.contains('\t') {
                continue;
            }
            let mut count = 0;
            let mut weight = 0;
            for ch in text.chars() {
                count += 1;
                // Rank proportional-font candidates only. GPUI measures
                // actual advances below, including font fallback.
                weight += match ch {
                    'i' | 'l' | '!' | '.' | ',' | ':' | ' ' | '│' => 1,
                    'M' | 'W' | 'Ж' | 'Ш' | 'Щ' | 'Ы' | 'Ю' | 'ш' | 'щ' => 3,
                    '\u{2e80}'..='\u{9fff}'
                    | '\u{ac00}'..='\u{d7af}'
                    | '\u{1f000}'..='\u{1faff}' => 4,
                    _ => 2,
                };
            }
            if count > sample.longest.0 {
                sample.longest.0 = count;
                sample.longest.1.clone_from(&text);
            }
            if weight > sample.widest.0 {
                sample.widest.0 = weight;
                sample.widest.1.clone_from(&text);
            }
        }
    }
    // Most columns select the same string by both criteria. Keep one copy.
    for sample in result.0.values_mut().flatten() {
        if sample.longest.1 == sample.widest.1 {
            sample.widest.1 = String::new();
        }
    }
    result
}

impl Sample {
    fn measure(&self, style: &TextStyle, size: Pixels, w: &Window) -> Pixels {
        let measure = |s: &str| {
            if s.is_empty() {
                return px(0.);
            }
            w.text_system()
                .layout_line(s, size, &[style.to_run(s.len())], None)
                .width
        };
        measure(&self.longest.1).max(measure(&self.widest.1))
    }
}

struct Columns {
    font: gpui::Font,
    desired: Vec<Pixels>,
    geometry: Geometry,
}

#[derive(Default)]
pub(super) struct Layout {
    pub rows: BTreeMap<usize, Geometry>,
    tables: BTreeMap<usize, Columns>,
    samples: Rc<Samples>,
}

// Keep equal widths when possible. Give long cells space from shorter
// neighbours. When minima cannot all fit, cap the widest requests first.
pub(super) fn boundaries(desired: &[Pixels], space: Pixels) -> Rc<[Pixels]> {
    let mut sorted = desired.to_vec();
    sorted.sort_by(|a, b| f32::from(*a).total_cmp(&f32::from(*b)));
    let fits = sorted.iter().copied().fold(px(0.), |a, b| a + b) <= space;
    if fits {
        sorted.reverse();
    }
    let mut remaining = space;
    let mut level = px(0.);
    for (i, &w) in sorted.iter().enumerate() {
        level = remaining / ((sorted.len() - i) as f32);
        if (fits && w <= level) || (!fits && w >= level) {
            break;
        }
        remaining -= w;
    }
    let mut edges = Vec::with_capacity(desired.len() + 1);
    let mut x = px(0.);
    for &w in desired {
        edges.push(x);
        x += if fits { w.max(level) } else { w.min(level) };
    }
    edges.push(space);
    edges.into()
}

impl Layout {
    pub(super) fn new(samples: Samples) -> Self {
        Self {
            samples: Rc::new(samples),
            ..Self::default()
        }
    }

    /// The document is shared, but each pane measures its own font and width.
    pub(super) fn for_mirror(&self) -> Self {
        Self {
            samples: self.samples.clone(),
            ..Self::default()
        }
    }

    fn observe(
        &mut self,
        header: usize,
        width: Pixels,
        font: Pixels,
        needs: &[Pixels],
        changed: &mut bool,
        w: &Window,
    ) -> Geometry {
        let style = w.text_style();
        let face = style.to_run(0).font;
        if self
            .tables
            .get(&header)
            .is_some_and(|c| c.font != face || c.geometry.gutter != font)
        {
            self.tables.remove(&header);
            *changed = true;
        }
        let entry = self.tables.entry(header).or_insert_with(|| Columns {
            font: face,
            desired: self.samples.0[&header]
                .iter()
                .map(|s| s.measure(&style, font, w))
                .collect(),
            geometry: Geometry {
                width,
                gutter: font,
                edges: Rc::from([]),
            },
        });
        let g = &mut entry.geometry;
        // Resizing changes available space, not intrinsic text advances.
        let mut dirty = g.width != width;
        g.width = width;
        for (old, &new) in entry.desired.iter_mut().zip(needs) {
            if new > *old {
                *old = new;
                dirty = true;
            }
        }
        if dirty || g.edges.is_empty() {
            let desired: Vec<_> = entry
                .desired
                .iter()
                .map(|&w| (w + g.gutter + px(1.)).max(g.gutter * 2.))
                .collect();
            let edges = boundaries(&desired, width - g.gutter);
            *changed |= !g.edges.is_empty() && edges != g.edges;
            g.edges = edges;
        }
        g.clone()
    }
}

// Preserve source indices and advance widths within each cell. Only align
// complete visual rows; a wrapped fragment must never shift off screen.
pub(super) fn align(
    rows: &[vault::MarkdownRow],
    aligned: &std::cell::RefCell<Layout>,
    changed: &mut bool,
    start: usize,
    line: &mut ShapedLine,
    width: Pixels,
    w: &Window,
) {
    let Ok(i) = rows.binary_search_by_key(&start, |r| r.source.start) else {
        return;
    };
    let row = &rows[i];
    let mut layout = aligned.borrow_mut();
    layout.rows.remove(&start);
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
    let needs: Vec<_> = row
        .cells
        .iter()
        .map(|cell| line.x_for_index(cell.end - start) - line.x_for_index(cell.start - start))
        .collect();
    let geometry = layout.observe(row.header, width, gutter, &needs, changed, w);
    let gutter = geometry.gutter;
    let mut shifts = Vec::new();
    let mut prev = 0;
    for (j, cell) in row.cells.iter().enumerate() {
        let l = cell.start - start;
        let r = cell.end - start;
        let x = geometry.edges[j];
        let col = geometry.edges[j + 1] - x;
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
    layout.rows.insert(start, geometry);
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
        .next_cell(e.text(), e.selected_range(), back)
}

pub(super) enum Step {
    Select(Range<usize>),
    Append,
}

pub(super) fn neighbor(
    rope: &gpui_component::input::Rope,
    rows: &[vault::MarkdownRow],
    selection: Range<usize>,
    back: bool,
) -> Option<Range<usize>> {
    let cell = vault::adjacent_cell_range(rows, selection, back)?;
    let raw = rope.slice(cell.clone()).to_string();
    let local = vault::cell_content(&raw, 0..raw.len())?;
    Some(cell.start + local.start..cell.start + local.end)
}

pub(super) fn next(
    rope: &gpui_component::input::Rope,
    rows: &[vault::MarkdownRow],
    selection: Range<usize>,
    back: bool,
) -> Option<Step> {
    if let Some(r) = neighbor(rope, rows, selection.clone(), back) {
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
    ChooseSize,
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
pub(super) fn write_cells(text: String, cx: &mut App) {
    write_clipboard(table_clip(text), cx)
}
#[cfg(not(test))]
pub(super) fn write_clipboard(item: ClipboardItem, cx: &mut App) {
    cx.write_to_clipboard(item)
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
pub(super) fn write_clipboard(item: ClipboardItem, _cx: &mut App) {
    TEST_CLIP.with_borrow_mut(|v| *v = Some(item))
}
