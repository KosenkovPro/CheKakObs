type TablePosition = (usize, usize, bool, u64, bool);

use super::*;
use std::ops::Range;

use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone)]
pub(super) struct Geometry {
    pub width: Pixels,
    pub gutter: Pixels,
    pub edges: Rc<[Pixels]>,
}

pub(super) fn container_inset(row: &vault::MarkdownRow, gutter: Pixels) -> Pixels {
    gutter * (1.5 * row.quote_depth as f32).max(row.list_columns as f32)
}

// The input layer supplies sorted, non-overlapping edits. Work against the
// original rope for every cursor and reject the batch before touching text.
pub(super) fn typed_pipes(
    text: &gpui_component::input::Rope,
    rows: &[vault::MarkdownRow],
    edits: &mut [(Range<usize>, String)],
) -> bool {
    let mut current = None;
    let mut line = String::new();
    let mut length = 0;
    for (range, value) in edits {
        let i = rows.partition_point(|row| row.source.end < range.start);
        let Some(row) = rows.get(i) else { continue };
        if range.start < row.source.start {
            if range.end > row.source.start {
                return false;
            }
            continue;
        }
        if row.divider() {
            continue;
        }
        if !row.contains_span(range) {
            if range.start == range.end {
                continue;
            }
            return false;
        }
        if current != Some(i) {
            let header = rows.partition_point(|r| r.header < row.header);
            if !rows[header].complete() {
                return false;
            }
            line = text.slice(row.source.clone()).to_string();
            length = line.len();
            current = Some(i);
        }
        let local = range.start - row.source.start..range.end - row.source.start;
        if value == "|" {
            let Some(pipe) = vault::typed_table_pipe(&line, local) else {
                return false;
            };
            value.clear();
            value.push_str(pipe);
        } else {
            let Some(insert) = vault::typed_table_text(&line, local, value) else {
                return false;
            };
            *value = insert;
        }
        length = length - range.len() + value.len();
        if length > 8192 {
            return false;
        }
    }
    true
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
    let Ok(i) = rows.binary_search_by_key(&start, |r| r.line_start) else {
        return;
    };
    let row = &rows[i];
    let mut layout = aligned.borrow_mut();
    layout.rows.remove(&row.source.start);
    if row.source.end - start != line.len()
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
    let prefix = row.source.start - start;
    let inset = container_inset(row, gutter);
    if prefix > 0 && line.x_for_index(prefix) > inset {
        return;
    }
    let col = (width - inset - gutter) / row.cells.len() as f32;
    if col < gutter * 2. {
        return;
    }
    let needs: Vec<_> = row
        .cells
        .iter()
        .map(|cell| line.x_for_index(cell.end - start) - line.x_for_index(cell.start - start))
        .collect();
    let geometry = layout.observe(row.header, width - inset, gutter, &needs, changed, w);
    let gutter = geometry.gutter;
    let mut shifts = Vec::new();
    // Keep list markers, indentation and quote markers at their original positions.
    if prefix > 0 {
        shifts.push((0..prefix, px(0.)));
    }
    let mut prev = prefix;
    for (j, cell) in row.cells.iter().enumerate() {
        let l = cell.start - start;
        let r = cell.end - start;
        let x = inset + geometry.edges[j];
        let col = geometry.edges[j + 1] - geometry.edges[j];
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
    layout.rows.insert(row.source.start, geometry);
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
        if !self.active_live()
            || self.preview()
            || self.special_view()
            || self.graph.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return false;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return false;
        };
        let Some(next) = editor_step(t, back, w, cx) else {
            return false;
        };
        match next {
            Step::Select(range) => select_target(&t.e, (range, false, false), &t.live.1, w, cx),
            Step::Append(span) => {
                if let Err(error) = self.table_grip_action(
                    t.e.entity_id(),
                    &span,
                    false,
                    &Cmd::Table(vault::TableAction::AppendRow),
                    w,
                    cx,
                ) {
                    self.status = error;
                    cx.notify();
                }
            }
        }
        true
    }
    pub(super) fn window_table_tab(
        &mut self,
        back: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        if !self
            .window_tab(w.window_handle())
            .is_some_and(|t| self.note_live(t))
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return Ok(false);
        }
        let Some(tab) = self.window_tab(w.window_handle()) else {
            return Ok(false);
        };
        let Some(step) = editor_step(tab, back, w, cx) else {
            return Ok(false);
        };
        match step {
            Step::Select(range) => select_target(&tab.e, (range, false, false), &tab.live.1, w, cx),
            Step::Append(span) => self.table_grip_action(
                tab.e.entity_id(),
                &span,
                false,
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
    t.live.next_cell(e, back)
}

pub(super) enum Step {
    Select(Range<usize>),
    Append(Range<usize>),
}

#[derive(Default)]
pub(super) struct Anchor(std::cell::Cell<Option<TablePosition>>);

impl Anchor {
    pub(super) fn right(&self, state: &EditorState) -> bool {
        let reversed = state.is_selection_reversed();
        if let Some((start, end, back, revision, right)) = self.0.get()
            && state.editor_history().0 == revision
        {
            return if state.selected_range() == (start..end) && reversed == back {
                right
            } else {
                reversed
            };
        }
        state.replayed_anchor_right().unwrap_or(reversed)
    }

    pub(super) fn saved(&self, state: &EditorState) -> Option<bool> {
        if state.is_composing()
            || state.selected_range().is_empty()
            || state.selection_summary().0 != 1
        {
            return None;
        }
        let right = self.right(state);
        (right != state.is_selection_reversed()).then_some(right)
    }

    // Queued just before set_selections. Ignore offsets clipped by the editor,
    // a different undo revision, and all legacy or plain text selections.
    pub(super) fn queue(&self, view: &vault::View, state: &EditorState) {
        self.0.set(
            match (view.selections.as_slice(), view.table_anchor_right) {
                ([(a, b, back)], Some(right))
                    if a < b && *back != right && *b <= state.text().len() =>
                {
                    Some((*a, *b, *back, state.editor_history().0, right))
                }
                _ => None,
            },
        );
    }

    pub(super) fn remember(&self, state: &EditorState, right: bool) {
        let span = state.selected_range();
        // An explicit ordinary direction must override a replayed off-diagonal
        // corner even if both selections cover exactly the same bytes.
        self.0.set(Some((
            span.start,
            span.end,
            state.is_selection_reversed(),
            state.editor_history().0,
            right,
        )));
    }
}

#[derive(Clone, Copy)]
pub(super) enum CellKey {
    Move(vault::CellArrow),
    Extend(vault::CellArrow),
}

pub(super) fn cell_key(ev: &KeyDownEvent) -> Option<CellKey> {
    let mods = ev.keystroke.modifiers;
    if mods.control || mods.alt || mods.platform || mods.function {
        return None;
    }
    match (ev.keystroke.key.as_str(), mods.shift) {
        ("up", false) => Some(CellKey::Move(vault::CellArrow::Up)),
        ("down", false) => Some(CellKey::Move(vault::CellArrow::Down)),
        ("left", false) => Some(CellKey::Move(vault::CellArrow::Left)),
        ("right", false) => Some(CellKey::Move(vault::CellArrow::Right)),
        ("up", true) => Some(CellKey::Extend(vault::CellArrow::Up)),
        ("down", true) => Some(CellKey::Extend(vault::CellArrow::Down)),
        ("left", true) => Some(CellKey::Extend(vault::CellArrow::Left)),
        ("right", true) => Some(CellKey::Extend(vault::CellArrow::Right)),
        _ => None,
    }
}

pub(super) fn cell_target(
    state: &EditorState,
    rows: &[vault::MarkdownRow],
    key: CellKey,
    media: &live_media::Media,
    w: &Window,
    cx: &App,
) -> Option<(Range<usize>, bool, bool)> {
    if rows.is_empty()
        || state.is_composing()
        || !state.focus_handle(cx).is_focused(w)
        || state.selections().len() != 1
    {
        return None;
    }
    let selected = state.selected_range();
    let content = |cell| cell_content(state.text(), cell);
    match key {
        CellKey::Extend(arrow) => vault::extend_cell_selection(
            rows,
            &selected,
            state.is_selection_reversed(),
            media.table_anchor.right(state),
            arrow,
            content,
        ),
        CellKey::Move(arrow) => vault::step_cell_selection(
            rows,
            &selected,
            state.is_selection_reversed(),
            media.table_anchor.right(state),
            arrow,
            content,
        )
        .map(|target| (target, false, false)),
    }
}

pub(super) fn select_target(
    editor: &Entity<EditorState>,
    target: (Range<usize>, bool, bool),
    media: &live_media::Media,
    w: &mut Window,
    cx: &mut App,
) {
    let (span, reversed, right) = target;
    editor.update(cx, |field, cx| {
        groups::reveal_selection(field, &span, cx);
        field.set_selected_range_with_direction(span, reversed, cx);
        media.table_anchor.remember(field, right);
    });
    cx.stop_propagation();
    w.prevent_default();
}

pub(super) fn neighbor(
    rope: &gpui_component::input::Rope,
    rows: &[vault::MarkdownRow],
    selection: Range<usize>,
    back: bool,
) -> Option<Range<usize>> {
    let cell = vault::adjacent_cell_range(rows, selection, back)?;
    cell_content(rope, cell)
}

pub(super) fn editor_next(
    state: &EditorState,
    rows: &[vault::MarkdownRow],
    media: &live_media::Media,
    back: bool,
) -> Option<Step> {
    let rope = state.text();
    let mut selection = state.selected_range();
    if !selection.is_empty()
        && let Some(active) = vault::active_cell_range(
            rows,
            &selection,
            state.is_selection_reversed(),
            media.table_anchor.right(state),
            |cell| cell_content(rope, cell),
        )
    {
        selection = active;
    }
    next(rope, rows, selection, back)
}

fn cell_content(rope: &gpui_component::input::Rope, cell: Range<usize>) -> Option<Range<usize>> {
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
        return Some(Step::Append(selection));
    }
    let at = if back { r.source.start } else { r.source.end };
    Some(Step::Select(at..at))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Cells {
    CutRange,
    ReplaceCellText,
    PrependCellText,
    AppendCellText,
    SelectRow,
    SelectColumn,
    SelectTable,
    CopyRange,
    CopyHtml,
    CopyRowHtml,
    CopyColumnHtml,
    CopyTableHtml,
    CopyText,
    CopyRowText,
    CopyColumnText,
    CopyTableText,
    CopyRow,
    CopyColumn,
    CopyTable,
    ClearContents,
    PasteBlock,
    PasteTransposed,
    RepeatBlock,
    PasteTable,
    ConvertTable,
    ChooseSize,
}

impl Cells {
    pub(crate) fn html_scope(self) -> Option<vault::TableCopy> {
        Some(match self {
            Self::CopyHtml => vault::TableCopy::Range,
            Self::CopyRowHtml => vault::TableCopy::Row,
            Self::CopyColumnHtml => vault::TableCopy::Column,
            Self::CopyTableHtml => vault::TableCopy::Table,
            _ => return None,
        })
    }

    pub(crate) fn paste_block(
        self,
        src: &str,
        span: std::ops::Range<usize>,
        text: &str,
    ) -> vault::Result<vault::FormatEdit> {
        match self {
            Self::PasteBlock => vault::replace_cells(src, span, Some(text)),
            Self::RepeatBlock => vault::repeat_cells(src, span, text),
            Self::PasteTransposed => vault::paste_transposed(src, span, text, false),
            _ => Err("Недоступная операция вставки".into()),
        }
    }

    // The pending clipboard value belongs to the edit. Publish it only after
    // the writer has accepted the replacement, including a linked-view transfer.
    pub(crate) fn clipboard_edit(
        self,
        src: &str,
        span: std::ops::Range<usize>,
        cx: &mut Context<Desk>,
    ) -> vault::Result<(vault::FormatEdit, Option<String>)> {
        use Cells::*;
        if matches!(self, CutRange | ClearContents) {
            let copied = (self == CutRange)
                .then(|| vault::copy_cells(src, span.clone()))
                .transpose()?;
            return Ok((vault::replace_cells(src, span, None)?, copied));
        }
        let text = read_cells(cx).ok_or("В буфере обмена нет текста")?;
        let edit = match self {
            ReplaceCellText | PrependCellText | AppendCellText => {
                let mode = match self {
                    PrependCellText => vault::CellTextMode::Prepend,
                    AppendCellText => vault::CellTextMode::Append,
                    _ => vault::CellTextMode::Replace,
                };
                // A context click can target a caret inside one cell. Preserve the
                // core's rejection of partially selected multi-cell rectangles.
                let span = if span.is_empty() {
                    vault::table_selection(src, span, vault::TableCopy::Range)?
                } else {
                    span
                };
                vault::paste_live_cells(
                    src,
                    &[(span, false)],
                    vault::CellPaste::Block(&text, mode),
                )?
                .ok_or("Выберите ячейки таблицы")?
            }
            _ => return Err("Недоступная операция с ячейками".into()),
        };
        Ok((edit, None))
    }
}

/// The editor stores vertical direction in its range. Table selections also
/// need the horizontal axis when the fixed corner is off the diagonal.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Corner {
    bottom: bool,
    right: bool,
}

impl Corner {
    pub(crate) fn capture(state: &EditorState, media: &live_media::Media) -> Self {
        Self {
            bottom: state.is_selection_reversed(),
            right: media.table_anchor.right(state),
        }
    }

    pub(crate) fn for_span(
        state: &EditorState,
        media: &live_media::Media,
        span: &Range<usize>,
        reversed: bool,
    ) -> Self {
        if state.selected_range() == *span {
            Self::capture(state, media)
        } else {
            Self {
                bottom: reversed,
                right: reversed,
            }
        }
    }

    pub(crate) fn edit(
        self,
        src: &str,
        span: Range<usize>,
        action: vault::TableAction,
    ) -> vault::Result<vault::FormatEdit> {
        vault::edit_table_at_corner(src, &[(span, self.bottom)], action, Some(self.right))
    }

    pub(crate) fn orient(self, edit: &mut vault::FormatEdit) {
        if let [(span, reversed)] = edit.selections.as_mut_slice() {
            *reversed = self.bottom && span.start != span.end;
        }
    }

    pub(crate) fn remember(self, state: &EditorState, media: &live_media::Media) {
        media.table_anchor.remember(state, self.right);
    }

    pub(crate) fn after(self, action: vault::TableAction) -> Option<Self> {
        use vault::TableAction::*;
        match action {
            Transpose => Some(Self {
                bottom: self.right,
                right: self.bottom,
            }),
            InsertTable | InsertSized(..) | DeleteTable | CellBreak | AppendRow | NextCellDown
            | ExtendRows(_) | ExtendColumns(_) => None,
            _ => Some(self),
        }
    }
}

pub(crate) fn apply_directed(
    editor: &Entity<EditorState>,
    src: &str,
    mut edit: vault::FormatEdit,
    media: Option<&live_media::Media>,
    corner: Option<Corner>,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<bool> {
    if let Some(corner) = corner {
        corner.orient(&mut edit);
    }
    let selects = edit.range.is_empty() && edit.text.is_empty();
    let before = media.and_then(|m| m.table_anchor.saved(editor.read(cx)));
    let after = corner.and_then(|c| (c.right != c.bottom).then_some(c.right));
    let changed = apply_with_sides(editor, src, edit, [before, after], w, cx)?;
    if (changed || selects)
        && let (Some(media), Some(corner)) = (media, corner)
    {
        corner.remember(editor.read(cx), media);
    }
    Ok(changed)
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
    apply_with_sides(editor, src, edit, [None; 2], w, cx)
}

fn apply_with_sides(
    editor: &Entity<EditorState>,
    src: &str,
    edit: vault::FormatEdit,
    sides: [Option<bool>; 2],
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
        if changed {
            if !field.replace_rectangular_selection_edit(
                edit.range,
                edit.text,
                edit.selections,
                sides,
                w,
                cx,
            ) {
                return Err("Редактор отклонил изменение таблицы".into());
            }
        } else if selection_only {
            field.set_selections(edit.selections, cx);
        }
        Ok(changed)
    })
}

pub(super) const TABLE_CLIP: &str = "CheKakObs/table-tsv/v1";
pub(super) fn table_clip(text: String) -> ClipboardItem {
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
pub(crate) fn write_html_cells(data: vault::TableClipboard, _cx: &mut App) -> vault::Result<()> {
    // X11 needs a live owner after the copy returns. Keep one handle per UI
    // thread and let the next copy replace its contents.
    thread_local! {
        static HTML: std::cell::RefCell<Option<arboard::Clipboard>> = const { std::cell::RefCell::new(None) };
    }
    HTML.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot = Some(arboard::Clipboard::new().map_err(|_| "Буфер обмена недоступен")?);
        }
        let clipboard = slot.as_mut().ok_or("Буфер обмена недоступен")?;
        if clipboard.set_html(data.html, Some(data.tsv)).is_err() {
            *slot = None;
            return Err("Не удалось скопировать таблицу".into());
        }
        Ok(())
    })
}

#[cfg(test)]
pub(crate) fn write_html_cells(data: vault::TableClipboard, cx: &mut App) -> vault::Result<()> {
    write_cells(data.tsv, cx);
    Ok(())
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

#[cfg(test)]
mod corner_tests {
    use super::*;
    #[test]
    fn transpose_swaps_both_selection_axes() {
        use vault::TableAction::*;
        for bottom in [false, true] {
            for right in [false, true] {
                let old = Corner { bottom, right };
                let next = old.after(Transpose).unwrap();
                assert_eq!((next.bottom, next.right), (right, bottom));
                assert!(next.after(Transpose) == Some(old));
                assert!(old.after(ColumnRight) == Some(old));
                assert!(old.after(FillUp) == Some(old));
                assert!(old.after(NextCellDown).is_none());
            }
        }
    }
}
