use super::tsv::parse;
use super::{FormatEdit, Line, Range, Result, checked, markdown_rows};
use crate::MarkdownRow;

struct Area<'a> {
    rows: &'a [MarkdownRow],
    // Logical indices skip the delimiter between header and body.
    y: Range<usize>,
    x: Range<usize>,
}

fn locate(rows: &[MarkdownRow], at: usize) -> Option<(usize, usize)> {
    let i = rows.partition_point(|r| r.source.end < at);
    let row = rows.get(i)?;
    if row.divider() {
        return None;
    }
    let col = row
        .cells
        .iter()
        .position(|c| c.start <= at && at <= c.end)?;
    Some((i, col))
}

pub fn in_cell(rows: &[MarkdownRow], at: usize) -> bool {
    locate(rows, at).is_some()
}

fn physical(y: usize) -> usize {
    y + usize::from(y != 0)
}

fn area<'a>(rows: &'a [MarkdownRow], sel: &Range<usize>) -> Result<Area<'a>> {
    let msg = "Укажите две ячейки одной таблицы";
    let (a, left) = locate(rows, sel.start).ok_or(msg)?;
    let (b, right) = locate(rows, sel.end).ok_or(msg)?;
    let header = rows[a].header;
    if rows[b].header != header || a > b {
        return Err(msg.into());
    }
    let first = rows.partition_point(|r| r.header < header);
    let table = &rows[first..rows.partition_point(|r| r.header <= header)];
    if table[0].incomplete {
        return Err("Проверьте число ячеек и длину строк во всей таблице".into());
    }
    Ok(Area {
        rows: table,
        y: (a - first).saturating_sub(1)..(b - first).saturating_sub(1) + 1,
        x: left.min(right)..left.max(right) + 1,
    })
}

// Structural edits require both complete corner cells. A partial selection
// spanning two cells must not remove whole rows or columns.
pub(super) fn structural_range(
    src: &str,
    rows: &[MarkdownRow],
    sel: &Range<usize>,
) -> Result<(Range<usize>, Range<usize>)> {
    let block = area(rows, sel)?;
    if endpoints(src, &block)? != *sel {
        return Err("Выделите ячейки целиком".into());
    }
    Ok((
        physical(block.y.start)..physical(block.y.end - 1) + 1,
        block.x,
    ))
}

/// Keep the byte span in row-major order even when the fixed corner is
/// top right or bottom left. A single direction bit cannot encode both axes.
#[derive(Clone, Copy)]
pub enum CellArrow {
    Up,
    Down,
    Left,
    Right,
}

/// Return the raw active cell only when both corner cells are fully selected.
/// The source selection stays intact until a navigation or edit succeeds.
pub fn active_cell_range(
    rows: &[MarkdownRow],
    sel: &Range<usize>,
    reversed: bool,
    anchor_right: bool,
    content: impl Fn(Range<usize>) -> Option<Range<usize>>,
) -> Option<Range<usize>> {
    let block = area(rows, sel).ok()?;
    let raw = |bottom: bool, right: bool| {
        let y = if bottom {
            block.y.end - 1
        } else {
            block.y.start
        };
        let x = if right {
            block.x.end - 1
        } else {
            block.x.start
        };
        Some(block.rows.get(physical(y))?.cells.get(x)?.clone())
    };
    let first = raw(false, false)?;
    let last = raw(true, true)?;
    let start = content(first.clone())?;
    if start.start != sel.start
        || (if first == last {
            start.end
        } else {
            content(last)?.end
        }) != sel.end
    {
        return None;
    }
    raw(!reversed, !anchor_right)
}

/// Move from the active corner of a whole-cell selection. Horizontal
/// steps wrap within this table only, without appending a row.
pub fn step_cell_selection(
    rows: &[MarkdownRow],
    sel: &Range<usize>,
    reversed: bool,
    anchor_right: bool,
    arrow: CellArrow,
    content: impl Fn(Range<usize>) -> Option<Range<usize>>,
) -> Option<Range<usize>> {
    let source = active_cell_range(rows, sel, reversed, anchor_right, &content)?;
    let target = match arrow {
        CellArrow::Up | CellArrow::Down => {
            crate::vertical_cell_ranges(rows, source, matches!(arrow, CellArrow::Up))?.1
        }
        CellArrow::Left | CellArrow::Right => {
            crate::adjacent_cell_range(rows, source, matches!(arrow, CellArrow::Left))?
        }
    };
    content(target)
}

pub fn extend_cell_selection(
    rows: &[MarkdownRow],
    sel: &Range<usize>,
    reversed: bool,
    anchor_right: bool,
    arrow: CellArrow,
    content: impl Fn(Range<usize>) -> Option<Range<usize>>,
) -> Option<(Range<usize>, bool, bool)> {
    let block = area(rows, sel).ok()?;
    let cell = |y: usize, x: usize| content(block.rows.get(physical(y))?.cells.get(x)?.clone());
    let span = |y1: usize, x1: usize, y2: usize, x2: usize| {
        Some(cell(y1.min(y2), x1.min(x2))?.start..cell(y1.max(y2), x1.max(x2))?.end)
    };
    let ends = |r: Range<usize>, back| {
        if back {
            (r.end - 1, r.start)
        } else {
            (r.start, r.end - 1)
        }
    };
    let (ay, mut y) = ends(block.y.clone(), reversed);
    let (ax, mut x) = ends(block.x.clone(), anchor_right);
    if span(ay, ax, y, x)? != *sel {
        return None;
    }
    match arrow {
        CellArrow::Up => y = y.saturating_sub(1),
        CellArrow::Down => y = (y + 1).min(block.rows.len().checked_sub(2)?),
        CellArrow::Left => x = x.saturating_sub(1),
        CellArrow::Right => x = (x + 1).min(block.rows.first()?.cells.len().checked_sub(1)?),
    }
    Some((span(ay, ax, y, x)?, (y, x) < (ay, ax), x < ax))
}

/// Physical source rows (including the delimiter if crossed) and zero-based
/// columns for painting. Avoid enumerating off-screen cells in large tables.
pub fn table_selection_bounds(
    rows: &[MarkdownRow],
    sel: &Range<usize>,
) -> Option<(Range<usize>, Range<usize>)> {
    let block = area(rows, sel).ok()?;
    let first = block.rows[physical(block.y.start)].row;
    let last = block.rows[physical(block.y.end - 1)].row;
    Some((first..last + 1, block.x))
}

/// Whole-cell rectangles only. Linear selections crossing partial cells
/// remain ordinary text even if both endpoints happen to be in this table.
pub fn table_rectangle_bounds(
    rows: &[MarkdownRow],
    sel: &Range<usize>,
    content: impl Fn(&Range<usize>) -> Option<Range<usize>>,
) -> Option<(Range<usize>, Range<usize>)> {
    let block = area(rows, sel).ok()?;
    if block.y.len() == 1 && block.x.len() == 1 {
        return None;
    }
    let top = &block.rows[physical(block.y.start)];
    let bottom = &block.rows[physical(block.y.end - 1)];
    if content(top.cells.get(block.x.start)?)?.start != sel.start
        || content(bottom.cells.get(block.x.end - 1)?)?.end != sel.end
    {
        return None;
    }
    Some((top.row..bottom.row + 1, block.x))
}

/// Limit paint work to visible source lines, independent of rectangle height.
/// The separator row has no selected cells.
pub fn table_highlight_ranges(
    rows: &[MarkdownRow],
    bounds: &(Range<usize>, Range<usize>),
    visible: Range<usize>,
) -> Vec<Range<usize>> {
    let (ys, xs) = bounds;
    if xs.is_empty() || ys.is_empty() || visible.is_empty() {
        return Vec::new();
    }
    let first = rows.partition_point(|r| r.row < ys.start || r.source.end <= visible.start);
    rows[first..]
        .iter()
        .take_while(|r| r.row < ys.end && r.source.start < visible.end)
        .filter(|r| !r.divider())
        .filter_map(|r| {
            let from = r.cells.get(xs.start)?.start.max(visible.start);
            let to = r.cells.get(xs.end - 1)?.end.min(visible.end);
            (from < to).then_some(from..to)
        })
        .collect()
}

/// Row and column count plus the original byte ranges in row-major order.
/// A text selection within one cell remains ordinary text.
pub fn selected_cells(rows: &[MarkdownRow], sel: &Range<usize>) -> Option<CellSelection> {
    let block = area(rows, sel).ok()?;
    let height = block.y.len();
    let width = block.x.len();
    if height * width <= 1 {
        return None;
    }
    let mut ranges = Vec::new();
    if height * width <= 4096 {
        for y in block.y {
            ranges.extend_from_slice(&block.rows[physical(y)].cells[block.x.clone()]);
        }
    }
    Some(CellSelection {
        height,
        width,
        ranges,
    })
}

pub struct CellSelection {
    pub height: usize,
    pub width: usize,
    /// Omit per-cell highlights on large selections to bound layout work.
    pub ranges: Vec<Range<usize>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TableCopy {
    Range,
    Row,
    Column,
    Table,
}

pub fn copy_cells(src: &str, sel: Range<usize>) -> Result<String> {
    copy_table_part(src, sel, TableCopy::Range)
}

fn expanded(rows: &[MarkdownRow], sel: Range<usize>, scope: TableCopy) -> Result<Area<'_>> {
    let mut block = area(rows, &sel)?;
    if matches!(scope, TableCopy::Row | TableCopy::Table) {
        block.x = 0..block.rows[0].cells.len();
    }
    if matches!(scope, TableCopy::Column | TableCopy::Table) {
        block.y = 0..block.rows.len() - 1;
    }
    Ok(block)
}

/// Text endpoints encode the logical rectangle used by range commands.
pub fn table_selection(src: &str, sel: Range<usize>, scope: TableCopy) -> Result<Range<usize>> {
    src.get(sel.clone()).ok_or("Положение курсора изменилось")?;
    let rows = markdown_rows(src);
    let block = expanded(&rows, sel, scope)?;
    endpoints(src, &block)
}

pub fn is_cell_rectangle(src: &str, sel: Range<usize>) -> bool {
    rectangle_origin(src, sel).is_some()
}

/// Resolve a whole rectangle to its first editable cell. Partial text selections
/// and single cells retain their ordinary editor semantics.
pub fn rectangle_origin(src: &str, sel: Range<usize>) -> Option<Range<usize>> {
    let rows = markdown_rows(src);
    let block = area(&rows, &sel).ok()?;
    if (block.x.len() == 1 && block.y.len() == 1) || endpoints(src, &block).ok()? != sel {
        return None;
    }
    crate::cell_content(
        src,
        block.rows[physical(block.y.start)].cells[block.x.start].clone(),
    )
}

pub(super) fn text_targets(
    src: &str,
    rows: &[MarkdownRow],
    span: &Range<usize>,
    mode: super::CellTextMode,
) -> Result<Vec<(Range<usize>, bool)>> {
    let block = area(rows, span)?;
    if endpoints(src, &block)? != *span {
        return Err("Для вставки текста в диапазон выделите ячейки целиком".into());
    }
    let count = block.x.len() * block.y.len();
    if count > 4096 {
        return Err("За один раз можно заполнить до 4096 ячеек".into());
    }
    let mut targets = Vec::with_capacity(count);
    for y in block.y {
        for raw in &block.rows[physical(y)].cells[block.x.clone()] {
            let cell =
                crate::cell_content(src, raw.clone()).ok_or("Положение ячейки изменилось")?;
            let range = match mode {
                super::CellTextMode::Replace => cell,
                super::CellTextMode::Prepend => cell.start..cell.start,
                super::CellTextMode::Append => cell.end..cell.end,
            };
            targets.push((range, false));
        }
    }
    Ok(targets)
}

pub(super) fn text_bounds(
    src: &str,
    rows: &[MarkdownRow],
    span: Range<usize>,
) -> Result<Range<usize>> {
    endpoints(src, &area(rows, &span)?)
}

fn endpoints(src: &str, block: &Area<'_>) -> Result<Range<usize>> {
    let content = |y, x: usize| {
        crate::cell_content(src, block.rows[physical(y)].cells[x].clone())
            .ok_or("Положение ячейки изменилось")
    };
    Ok(
        content(block.y.start, block.x.start)?.start
            ..content(block.y.end - 1, block.x.end - 1)?.end,
    )
}

/// Expand the logical rectangle without selecting Markdown delimiters in the editor.
pub fn copy_table_part(src: &str, sel: Range<usize>, scope: TableCopy) -> Result<String> {
    copy_tsv(src, sel, scope, false, None)
}

/// Export reading text without opening links or loading any embedded files.
pub fn copy_table_text(src: &str, sel: Range<usize>, scope: TableCopy) -> Result<String> {
    copy_tsv(src, sel, scope, true, None)
}

/// Both formats come from the same projected cell text, never from raw HTML.
pub struct TableClipboard {
    pub html: String,
    pub tsv: String,
}

pub fn copy_table_html(src: &str, sel: Range<usize>, scope: TableCopy) -> Result<TableClipboard> {
    let mut html = String::from("<table>");
    let tsv = copy_tsv(src, sel, scope, true, Some(&mut html))?;
    html.push_str("</table>");
    Ok(TableClipboard { html, tsv })
}

/// Project a rectangle from the rendered rows, including any resolved labels.
/// Callers validate page identity and visibility before passing this slice.
pub fn reading_cells_html(
    rows: &[crate::ReadingLine],
    columns: std::ops::RangeInclusive<usize>,
    limit: usize,
) -> Option<String> {
    if columns.is_empty() {
        return None;
    }
    let first = &rows.first()?.table.as_ref()?.original;
    let mut html = String::from("<table>");
    let mut body = false;
    for (i, line) in rows.iter().enumerate() {
        let row = line.table.as_ref()?;
        if !std::sync::Arc::ptr_eq(&first.align, &row.original.align) {
            return None;
        }
        let header = row.original.row == row.original.header;
        if header {
            if i != 0 {
                return None;
            }
            html.push_str("<thead>");
        } else if !body {
            html.push_str("<tbody>");
            body = true;
        }
        html.push_str("<tr>");
        for x in columns.clone() {
            let span = row.cells.get(x)?;
            let text = line.text.get(span.clone())?;
            if text.len() > limit.saturating_sub(html.len()) {
                return None;
            }
            let mut cell = crate::markup::Output {
                text: text.into(),
                ..Default::default()
            };
            for (r, style) in &line.formats {
                let start = span.start.max(r.start);
                let end = span.end.min(r.end);
                if start < end {
                    cell.formats
                        .push((start - span.start..end - span.start, *style));
                }
            }
            html_cell(&mut html, &cell, header, *first.align.get(x)?);
            if html.len() > limit {
                return None;
            }
        }
        html.push_str("</tr>");
        if header {
            html.push_str("</thead>");
        }
    }
    if body {
        html.push_str("</tbody>");
    }
    html.push_str("</table>");
    (html.len() <= limit).then_some(html)
}

fn html_cell(
    out: &mut String,
    cell: &crate::markup::Output,
    header: bool,
    align: crate::ColumnAlignment,
) {
    use crate::ColumnAlignment::*;
    out.push_str(if header { "<th scope=\"col\"" } else { "<td" });
    out.push_str(match align {
        Left => " style=\"text-align:left\">",
        Center => " style=\"text-align:center\">",
        Right => " style=\"text-align:right\">",
        None => ">",
    });
    super::html::write_inline(out, cell);
    out.push_str(if header { "</th>" } else { "</td>" });
}

// Shared by HTML/TSV export and sorting by displayed values. Link definitions
// can be outside the table, so resolve them only once per document edit.
pub(super) struct Projection<'a> {
    source: &'a str,
    comments: &'a [Range<usize>],
    links: Vec<crate::defined_links::Link<'a>>,
}

impl<'a> Projection<'a> {
    pub(super) fn new(source: &'a str, comments: &'a [Range<usize>]) -> Self {
        let visible = crate::references::mask_code(source);
        let defined = crate::defined_links::Defined::parse(source);
        let links = crate::web_links::clickable(source, &visible, &defined).collect();
        Self {
            source,
            comments,
            links,
        }
    }

    pub(super) fn cell(&self, src: &str, range: Range<usize>) -> Result<crate::markup::Output> {
        let r = crate::cell_content(src, range).ok_or("Положение ячейки изменилось")?;
        // Never feed hidden source bytes to the link caption renderer.
        let raw = self
            .source
            .get(r.clone())
            .ok_or("Проверьте границы комментария в ячейке")?;
        Ok(crate::markup::visible_inline(
            raw,
            r.start,
            self.comments,
            &self.links,
            true,
        ))
    }
}

fn copy_tsv(
    src: &str,
    sel: Range<usize>,
    scope: TableCopy,
    plain: bool,
    mut html: Option<&mut String>,
) -> Result<String> {
    src.get(sel.clone()).ok_or("Положение курсора изменилось")?;
    let rows = markdown_rows(src);
    let block = expanded(&rows, sel, scope)?;
    // Definitions and comments can start outside the selected cells.
    let (source, comments) = if plain {
        crate::delimiters::project(src)
    } else {
        (std::borrow::Cow::Borrowed(src), Vec::new())
    };
    let projection = plain.then(|| Projection::new(&source, &comments));
    let mut out = String::new();
    for y in block.y.clone() {
        if let Some(h) = html.as_deref_mut() {
            if y == 0 {
                h.push_str("<thead>");
            }
            if y == block.y.start.max(1) {
                h.push_str("<tbody>");
            }
            h.push_str("<tr>");
        }
        if y != block.y.start {
            out.push('\n')
        }
        for x in block.x.clone() {
            if x != block.x.start {
                out.push('\t')
            }
            let range = block.rows[physical(y)].cells[x].clone();
            if let Some(projection) = &projection {
                let cell = projection.cell(src, range)?;
                append_tsv_cell(&mut out, &cell.text)?;
                if let Some(h) = html.as_deref_mut() {
                    let align = block.rows[0]
                        .align
                        .get(x)
                        .copied()
                        .unwrap_or(crate::ColumnAlignment::None);
                    html_cell(h, &cell, y == 0, align);
                    if h.len() > 16 * 1024 * 1024 {
                        return Err("Размер HTML-таблицы превышает 16 МиБ".into());
                    }
                }
            } else {
                let cell = crate::markup::spreadsheet_text(src[range].trim());
                append_tsv_cell(&mut out, &cell)?;
            }
        }
        if let Some(h) = html.as_deref_mut() {
            h.push_str("</tr>");
            if y == 0 {
                h.push_str("</thead>");
            } else if y + 1 == block.y.end {
                h.push_str("</tbody>");
            }
        }
    }
    // Distinguish a trailing empty row from a spreadsheet's final newline.
    if out.is_empty() || out.ends_with('\n') {
        out.push('\n')
    }
    Ok(out)
}

pub fn append_tsv_cell(out: &mut String, cell: &str) -> Result<()> {
    visit_tsv_cell(cell, |part| {
        out.push_str(part);
        Some(())
    })
    .ok_or_else(|| "В ячейке есть управляющие символы".into())
}

/// Emit the same quoted field for bounded readers and clipboard copies.
/// Quotes are doubled without allocating a second copy of the cell.
pub fn visit_tsv_cell(cell: &str, mut emit: impl FnMut(&str) -> Option<()>) -> Option<()> {
    if cell.contains(['\r', '\0']) {
        return None;
    }
    if !cell.contains(['"', '\t', '\n']) {
        return emit(cell);
    }
    emit("\"")?;
    let mut start = 0;
    for (at, _) in cell.match_indices('"') {
        emit(&cell[start..at])?;
        emit("\"\"")?;
        start = at + 1;
    }
    emit(&cell[start..])?;
    emit("\"")
}

pub(crate) fn escape_pipes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut escaped = false;
    for c in text.chars() {
        if c == '|' && !escaped {
            out.push('\\')
        }
        escaped = c == '\\' && !escaped;
        out.push(c);
    }
    out
}

/// Copy the edge of a complete rectangle without round-tripping through TSV.
pub(super) fn fill(
    src: &str,
    rows: &[MarkdownRow],
    ys: Range<usize>,
    xs: Range<usize>,
    action: super::TableAction,
) -> Result<FormatEdit> {
    use super::TableAction::*;
    // A whole-column selection includes the header. Only data cells take
    // part in a fill, both as sources and destinations.
    let data = ys.start.max(2)..ys.end;
    if data.is_empty() {
        return Err("Выберите ячейки под заголовком".into());
    }
    if matches!(action, FillDown | FillUp) && data.len() < 2 {
        return Err("Выберите не менее двух строк данных".into());
    }
    if matches!(action, FillRight | FillLeft) && xs.len() < 2 {
        return Err("Выберите не менее двух столбцов".into());
    }
    let content = |y: usize, x: usize| {
        crate::cell_content(src, rows[y].cells[x].clone()).ok_or("Положение ячейки изменилось")
    };
    let start = rows[data.start].source.start;
    let end = rows[data.end - 1].source.end;
    let mut text = String::new();
    let mut cursor = start;
    let mut growth = 0usize;
    for y in data.clone() {
        let mut size = rows[y].source.len();
        for x in xs.clone() {
            let from = match action {
                FillDown => (data.start, x),
                FillUp => (data.end - 1, x),
                FillRight => (y, xs.start),
                FillLeft => (y, xs.end - 1),
                _ => unreachable!(),
            };
            if from == (y, x) {
                continue;
            }
            let value = &src[content(from.0, from.1)?];
            let to = content(y, x)?;
            if &src[to.clone()] == value {
                continue;
            }
            // Trimmed source text may end in a backslash. Keep it from
            // escaping a pipe immediately after a compact destination.
            let pad = src.as_bytes().get(to.end) == Some(&b'|')
                && value.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
            let inserted = value.len() + usize::from(pad);
            size = size - to.len() + inserted;
            growth += inserted.saturating_sub(to.len());
            if growth > 16 * 1024 * 1024 {
                return Err("Объём новых ячеек превышает 16 МиБ".into());
            }
            text.push_str(&src[cursor..to.start]);
            text.push_str(value);
            if pad {
                text.push(' ');
            }
            cursor = to.end;
        }
        if size > 8192 {
            return Err("После заполнения строка превысит 8192 байта".into());
        }
    }
    text.push_str(&src[cursor..end]);
    super::checked_range(
        src,
        start..end,
        text,
        rows[0].source.start,
        rows.len(),
        rows[0].cells.len(),
        (ys, xs),
    )
}

/// None clears the selected rectangle. A single cell anchors the top left
/// of a paste. An explicit rectangle must match the clipboard dimensions.
pub fn replace_cells(src: &str, sel: Range<usize>, clipboard: Option<&str>) -> Result<FormatEdit> {
    paste_range(src, sel, clipboard, false, false)
}

/// Repeat a rectangular TSV pattern only across complete selected data cells.
pub fn repeat_cells(src: &str, sel: Range<usize>, clipboard: &str) -> Result<FormatEdit> {
    paste_range(src, sel, Some(clipboard), true, false)
}

/// Transpose parsed fields, never delimiters inside quoted TSV values.
/// Orientation changes only the clipboard block, not the destination table.
pub fn paste_transposed(
    src: &str,
    sel: Range<usize>,
    clipboard: &str,
    repeat: bool,
) -> Result<FormatEdit> {
    paste_range(src, sel, Some(clipboard), repeat, true)
}

fn paste_range(
    src: &str,
    sel: Range<usize>,
    clipboard: Option<&str>,
    repeat: bool,
    transpose: bool,
) -> Result<FormatEdit> {
    src.get(sel.clone()).ok_or("Положение курсора изменилось")?;
    let rows = markdown_rows(src);
    let block = area(&rows, &sel)?;
    let values = clipboard.map(parse).transpose()?;
    let (tile_h, tile_w) = values
        .as_ref()
        .map_or((block.y.len(), block.x.len()), |v| (v.len(), v[0].len()));
    let (tile_h, tile_w) = if transpose {
        (tile_w, tile_h)
    } else {
        (tile_h, tile_w)
    };
    if block.x.start + tile_w > 64 {
        return Err("Вставка выйдет за пределы 64 столбцов".into());
    }
    let (top, h, w) = if repeat {
        if endpoints(src, &block)? != sel {
            return Err("Для заполнения выделите ячейки целиком".into());
        }
        let top = block.y.start.max(1);
        let height = block.y.end.saturating_sub(top);
        if height == 0 || height % tile_h != 0 || block.x.len() % tile_w != 0 {
            return Err(
                "Блок должен целиком повторяться в выделенных ячейках под заголовком".into(),
            );
        }
        (top, height, block.x.len())
    } else {
        if (block.x.len() > 1 || block.y.len() > 1)
            && (block.x.len() != tile_w || block.y.len() != tile_h)
        {
            return Err("Размеры выделения и вставляемого диапазона не совпадают".into());
        }
        (block.y.start, tile_h, tile_w)
    };
    let old = block.rows[0].cells.len();
    let width = old.max(block.x.start + w);
    let height = block.rows.len().max(physical(top + h - 1) + 1);
    if width > 64 {
        return Err("Вставка выйдет за пределы 64 столбцов".into());
    }
    let mut text = String::new();
    let mut growth = 0usize;
    for i in 0..height {
        if i > 0 {
            // New rows inherit the last local boundary. Existing rows retain
            // their own endings even in mixed LF/CRLF documents.
            let boundary = i.min(block.rows.len() - 1);
            text.push_str(
                &src[block.rows[boundary - 1].source.end..block.rows[boundary].source.start],
            );
        }
        let y = i.saturating_sub(1);
        let affected = i != 1 && (top..top + h).contains(&y);
        if !affected
            && width == old
            && let Some(row) = block.rows.get(i)
        {
            text.push_str(&src[row.source.clone()]);
            continue;
        }
        let mut line = if let Some(row) = block.rows.get(i) {
            Line {
                original: row.row,
                prefix: &src[row.source.start..row.cells[0].start],
                cells: row.cells.iter().map(|r| &src[r.clone()]).collect(),
                suffix: &src[row.cells[old - 1].end..row.source.end],
            }
        } else {
            Line {
                original: i,
                prefix: "|",
                cells: vec![],
                suffix: "|",
            }
        };
        line.cells
            .resize(width, if i == 1 { " --- " } else { "  " });
        if affected {
            for x in 0..w {
                let target = &mut line.cells[block.x.start + x];
                let value = values.as_ref().map_or("  ", |v| {
                    let (r, c) = ((y - top) % tile_h, x % tile_w);
                    if transpose {
                        v[c][r].as_str()
                    } else {
                        v[r][c].as_str()
                    }
                });
                growth += value.len().saturating_sub(target.len());
                if repeat && growth > 16 * 1024 * 1024 {
                    return Err("Объём новых ячеек превышает 16 МиБ".into());
                }
                *target = value;
            }
        }
        let start = text.len();
        line.write(&mut text);
        if text.len() - start > 8192 {
            return Err("После вставки строка превысит 8192 байта".into());
        }
    }
    let start = block.rows[0].source.start;
    if repeat || transpose {
        let span = if repeat {
            (
                physical(block.y.start)..physical(block.y.end - 1) + 1,
                block.x,
            )
        } else {
            (
                physical(top)..physical(top + h - 1) + 1,
                block.x.start..block.x.start + w,
            )
        };
        return super::checked_range(
            src,
            start..block.rows.last().unwrap().source.end,
            text,
            start,
            height,
            width,
            span,
        );
    }
    checked(
        src,
        start..block.rows.last().unwrap().source.end,
        text,
        start,
        height,
        width,
        (physical(block.y.start), block.x.start),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const SRC: &str = "---\nx: ё\n---\n\n🌍\n\n| Имя | Где | № |\n| :--- | :---: | ---: |\n| Ёж | [[А\\|сюда]] | 42 |\n| Жук | сад | 1 |\n\n# Конец";
    fn apply(src: &str, sel: Range<usize>, clip: Option<&str>) -> (String, Range<usize>) {
        let e = replace_cells(src, sel, clip).unwrap();
        let mut after = src.to_owned();
        after.replace_range(e.range, &e.text);
        (after, e.selections[0].0.clone())
    }
    #[test]
    fn html_export_respects_original_headers_alignment_and_hidden_text() {
        let src = "| Имя | Где |\r\n| :--- | ---: |\r\n| **Ёж** | [Лес](https://example.org) %%тайна%% |\r\n| A & B | сад |";
        let at = src.find("Лес").unwrap();
        let data = copy_table_html(src, at..at, TableCopy::Table).unwrap();
        assert_eq!(
            data.tsv,
            copy_table_text(src, at..at, TableCopy::Table).unwrap()
        );
        for hidden in ["тайна", "example.org", "**"] {
            assert!(!data.html.contains(hidden));
            assert!(!data.tsv.contains(hidden));
        }
        assert!(
            data.html
                .contains("<thead><tr><th scope=\"col\" style=\"text-align:left\">Имя</th>")
        );
        assert!(data.html.contains("<strong>Ёж</strong>"));
        assert!(data.html.contains("A &amp; B"));
        let column = copy_table_html(src, at..at, TableCopy::Column).unwrap();
        assert!(column.html.contains("text-align:right"));
        assert!(!column.html.contains("Имя"));
        let row = copy_table_html(src, at..at, TableCopy::Row).unwrap();
        assert!(row.html.starts_with("<table><tbody><tr><td"));
        assert!(!row.html.contains("<th"));
        assert!(!row.html.contains("сад"));
        let mut h = String::new();
        let cell = crate::markup::Output {
            text: "<img src=x>\n&".into(),
            ..Default::default()
        };
        html_cell(&mut h, &cell, false, crate::ColumnAlignment::None);
        assert_eq!(h, "<td>&lt;img src=x&gt;<br>&amp;</td>");
    }

    #[test]
    fn transpose_paste_extends_both_axes_and_selects_only_inserted_cells() {
        let src = "---\r\nkey: yes\r\n---\r\n\r\n|A|B|\r\n|---|---:|\r\n|x|y|\r\n\r\nend";
        let at = src.rfind('y').unwrap();
        let edit = paste_transposed(src, at..at, "ё\tb\tc\r\n\"d\te\"\tf\tg", false).unwrap();
        let mut out = src.to_owned();
        out.replace_range(edit.range, &edit.text);
        assert!(out.contains("|A|B|  |\r\n|---|---:| --- |\r\n|x| ё | d&#9;e |"));
        assert!(out.ends_with("|  | c | g |\r\n\r\nend"));
        assert_eq!(
            copy_cells(&out, edit.selections[0].0.clone()).unwrap(),
            "ё\t\"d\te\"\nb\tf\nc\tg"
        );
        assert!(paste_transposed(src, at..at, &"1\n".repeat(64), false).is_err());
    }

    #[test]
    fn transpose_repeat_checks_dimensions_after_rotation_and_skips_header() {
        let src = "|A|B|\n|---|---|\n|a|b|\n|c|d|";
        let span = 1..src.rfind('d').unwrap() + 1;
        let edit = paste_transposed(src, span.clone(), "1\t2", true).unwrap();
        let mut out = src.to_owned();
        out.replace_range(edit.range, &edit.text);
        assert_eq!(out, "|A|B|\n|---|---|\n| 1 | 1 |\n| 2 | 2 |");
        assert!(paste_transposed(src, span, "1\t2\t3", true).is_err());
    }

    #[test]
    fn rectangular_highlight_omits_neighbors_and_partial_text() {
        let rows = markdown_rows(SRC);
        let cell = |r: &Range<usize>| crate::cell_content(SRC, r.clone());
        let start = cell(&rows[0].cells[1]).unwrap().start;
        let end = cell(&rows[3].cells[1]).unwrap().end;
        let bounds = table_rectangle_bounds(&rows, &(start..end), cell).unwrap();
        let painted = table_highlight_ranges(&rows, &bounds, 0..SRC.len());
        assert_eq!(
            painted,
            vec![
                rows[0].cells[1].clone(),
                rows[2].cells[1].clone(),
                rows[3].cells[1].clone()
            ]
        );
        assert_eq!(
            table_highlight_ranges(&rows, &bounds, rows[2].source.clone()),
            vec![rows[2].cells[1].clone()]
        );
        let partial = SRC.find("сад").unwrap() + "са".len();
        assert!(table_rectangle_bounds(&rows, &(start..partial), cell).is_none());
    }

    #[test]
    fn tab_from_rectangle_appends_only_at_empty_final_corner() {
        let src = "| а | б |\r\n|---|---|\r\n| в |  |";
        let rows = markdown_rows(src);
        let last = crate::cell_content(src, rows[2].cells[1].clone()).unwrap();
        let span = src.find('а').unwrap()..last.end;
        let active = |back, right| {
            active_cell_range(&rows, &span, back, right, |r| crate::cell_content(src, r)).unwrap()
        };
        assert_eq!(crate::cell_content(src, active(false, false)), Some(last));
        let edit = crate::edit_table(
            src,
            &[(active(false, false), false)],
            crate::TableAction::AppendRow,
        )
        .unwrap();
        let mut out = src.to_owned();
        out.replace_range(edit.range, &edit.text);
        assert_eq!(out, format!("{src}\r\n|  |  |"));
        assert_eq!(
            &src[crate::adjacent_cell(src, &rows, active(true, false), false).unwrap()],
            "в"
        );
        assert_eq!(
            &src[crate::adjacent_cell(src, &rows, active(false, true), true).unwrap()],
            "б"
        );
        assert!(crate::adjacent_cell(src, &rows, active(true, true), true).is_none());
    }

    #[test]
    fn arrows_step_from_active_corner_without_crossing_tables() {
        use CellArrow::*;
        let src = "| а | б | в |\r\n|---|---|---|\r\n| г | д | е |\r\n| ж | з | и |\r\n\r\n| к | л |\r\n|---|---|";
        let rows = markdown_rows(src);
        let step = |span, back, right, arrow| {
            step_cell_selection(&rows, &span, back, right, arrow, |r| {
                crate::cell_content(src, r)
            })
            .map(|r| &src[r])
        };
        let span = src.find('б').unwrap()..src.find('е').unwrap() + 'е'.len_utf8();
        assert_eq!(step(span.clone(), true, false, Right), Some("г"));
        assert_eq!(step(span.clone(), false, true, Up), Some("б"));
        assert_eq!(step(span.clone(), false, false, Down), Some("и"));
        assert_eq!(step(span.clone(), true, true, Left), Some("а"));
        assert_eq!(step(span.start..span.start, false, false, Right), None);
        let end = src.find('и').unwrap();
        assert_eq!(step(end..end + 'и'.len_utf8(), false, false, Right), None);
    }

    #[test]
    fn shift_arrows_cross_both_axes_without_losing_anchor() {
        use CellArrow::*;
        let src = "| а | б | в |\r\n|---|---|---|\r\n| г | д | е |\r\n| ж | з | и |";
        let rows = markdown_rows(src);
        let at = src.find('д').unwrap();
        let initial = at..at + 'д'.len_utf8();
        let mut current = (initial.clone(), false, false);
        for (arrow, expected, reversed, right) in [
            (Up, "б\nд", true, false),
            (Right, "б\tв\nд\tе", true, false),
            (Right, "б\tв\nд\tе", true, false),
            (Down, "д\tе", false, false),
            (Down, "д\tе\nз\tи", false, false),
            (Left, "д\nз", false, false),
            (Left, "г\tд\nж\tз", false, true),
            (Up, "г\tд", true, true),
            (Right, "д", false, false),
        ] {
            current = extend_cell_selection(&rows, &current.0, current.1, current.2, arrow, |r| {
                crate::cell_content(src, r)
            })
            .unwrap();
            assert_eq!(copy_cells(src, current.0.clone()).unwrap(), expected);
            assert_eq!((current.1, current.2), (reversed, right));
        }
        assert_eq!(current.0, initial);
        assert!(
            extend_cell_selection(&rows, &(at..at), false, false, Up, |r| crate::cell_content(
                src, r
            ))
            .is_none()
        );
    }

    #[test]
    fn corner_selection_skips_divider_and_preserves_surroundings() {
        let sel = SRC.find('№').unwrap()..SRC.find("сад").unwrap();
        let rows = markdown_rows(SRC);
        let selected = selected_cells(&rows, &sel).unwrap();
        assert_eq!((selected.height, selected.width), (3, 2));
        assert_eq!(
            selected
                .ranges
                .iter()
                .map(|r| SRC[r.clone()].trim())
                .collect::<Vec<_>>(),
            ["Где", "№", r"[[А\|сюда]]", "42", "сад", "1"]
        );
        let copy = copy_cells(SRC, sel.clone()).unwrap();
        assert_eq!(copy, "Где\t№\n[[А\\|сюда]]\t42\nсад\t1");
        let (empty, pos) = apply(SRC, sel, None);
        assert!(pos.is_empty());
        assert!(
            empty.contains("| Имя |  |  |\n| :--- | :---: | ---: |\n| Ёж |  |  |\n| Жук |  |  |")
        );
        assert_eq!(apply(&empty, pos, Some(&copy)).0, SRC);
    }
    #[test]
    fn paste_extends_both_axes_and_escapes_pipes() {
        let at = SRC.find("42").unwrap();
        let clip = "\"тест \"\"Я\"\"\"\tа|б\r\n🌱\t[[В\\|в]]\r\n\t1\r\n";
        let (after, sel) = apply(SRC, at..at, Some(clip));
        assert_eq!(&after[sel], "тест \"Я\"");
        assert!(after.contains("| Имя | Где | № |  |\n| :--- | :---: | ---: | --- |\n| Ёж | [[А\\|сюда]] | тест \"Я\" | а\\|б |\n| Жук | сад | 🌱 | [[В\\|в]] |\n|  |  |  | 1 |\n\n# Конец"));
    }
    #[test]
    fn reject_invalid_or_mismatched_ranges() {
        let a = SRC.find("Ёж").unwrap();
        for clip in [
            "a\tb\nc",
            "a\t\"b\nc",
            "\0\tb",
            "\"x\"y\tz",
            &"a\t".repeat(64),
            &"a".repeat(8192),
        ] {
            assert!(replace_cells(SRC, a..a, Some(clip)).is_err());
        }
        assert!(replace_cells(SRC, a..SRC.find("сад").unwrap(), Some("x\ty")).is_err());
        assert!(copy_cells(SRC, a..SRC.len()).is_err());
        assert!(replace_cells(SRC, 0..0, None).is_err());
        let src = "a|b\n-|-\nx|y\n\nc|d\n-|-\nz|u";
        assert!(replace_cells(src, 0..src.len(), None).is_err());
    }
    #[test]
    fn single_empty_cell_can_be_copied_and_pasted() {
        let src = "| а | б |\n| - | - |\n|  | я |";
        let empty = src.find("  ").unwrap();
        let clip = copy_cells(src, empty..empty).unwrap();
        assert_eq!(clip, "\n");
        let at = src.find('я').unwrap();
        assert_eq!(apply(src, at..at, Some(&clip)).0, src.replace('я', ""));
    }
    #[test]
    fn column_selection_is_a_rectangle_only_at_whole_cell_boundaries() {
        let at = SRC.find("сад").unwrap();
        let col = table_selection(SRC, at..at, TableCopy::Column).unwrap();
        assert_eq!(col, SRC.find("Где").unwrap()..at + "сад".len());
        assert!(is_cell_rectangle(SRC, col.clone()));
        assert!(!is_cell_rectangle(SRC, col.start..at));
        assert!(!is_cell_rectangle(SRC, at..col.end));
        assert_eq!(
            copy_cells(SRC, col.clone()).unwrap(),
            "Где\n[[А\\|сюда]]\nсад"
        );
        let (after, _) = apply(SRC, col, None);
        assert!(
            after.contains(
                "| Имя |  | № |\n| :--- | :---: | ---: |\n| Ёж |  | 42 |\n| Жук |  | 1 |"
            )
        );
    }
    #[test]
    fn quoted_separators_roundtrip_as_one_cell() {
        let at = SRC.find("42").unwrap();
        let clip = "\"тест \"\"Я\"\"\r\n🌱\tсад\"";
        let (after, sel) = apply(SRC, at..at, Some(clip));
        assert_eq!(&after[sel.clone()], "тест \"Я\"<br>🌱&#9;сад");
        assert_eq!(copy_cells(&after, sel).unwrap(), clip.replace("\r\n", "\n"));
    }
    #[test]
    fn one_column_roundtrip_crlf_and_quoted_text() {
        let src = "a|b\r\n-|-\r\nx|\"Я\"\r\ny|  |\r\n";
        let sel = src.find('"').unwrap()..src.rfind('|').unwrap();
        let clip = copy_cells(src, sel.clone()).unwrap();
        assert_eq!(clip, "\"\"\"Я\"\"\"\n\n");
        let (out, _) = apply(src, sel, Some(&clip));
        assert_eq!(out, "a|b\r\n-|-\r\nx| \"Я\" \r\ny|  |\r\n");
    }
}
