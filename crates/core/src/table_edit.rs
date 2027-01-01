use crate::{FormatEdit, Result, cell_content, markdown_rows};
use std::ops::Range;
mod area;
mod html;
mod insert;
mod tsv;
pub(crate) use area::escape_pipes;
pub use area::{
    CellArrow, CellSelection, TableClipboard, TableCopy, active_cell_range, append_tsv_cell,
    copy_cells, copy_table_html, copy_table_part, copy_table_text, extend_cell_selection, in_cell,
    is_cell_rectangle, paste_transposed, reading_cells_html, rectangle_origin, repeat_cells,
    replace_cells, selected_cells, step_cell_selection, table_highlight_ranges,
    table_rectangle_bounds, table_selection, table_selection_bounds, visit_tsv_cell,
};
pub(crate) use tsv::parse_properties;
pub use tsv::table_from_tsv;

/// Preserve both the new literal pipe and the role of the next pipe. A caret
/// can sit *inside* the backslash run escaping an existing alias or delimiter.
pub fn typed_table_pipe(line: &str, range: Range<usize>) -> Option<&'static str> {
    line.get(range.clone())?;
    let odd = |end: usize| {
        line[..end]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count()
            % 2
            == 1
    };
    let restore = odd(range.end) && line[range.end..].trim_start_matches('\\').starts_with('|');
    Some(match (odd(range.start), restore) {
        (false, false) => "\\|",
        (false, true) => "\\|\\",
        (true, false) => "|",
        (true, true) => "|\\",
    })
}

/// Literal single-line input, including a confirmed IME candidate. The
/// caller has already checked membership in one complete Markdown cell.
pub fn typed_table_text(line: &str, range: Range<usize>, text: &str) -> Option<String> {
    if text.len() > 8192 || text.contains(['\n', '\r', '\0']) {
        return None;
    }
    line.get(range.clone())?;
    Some(cell_insert(line, &range, text))
}

fn cell_insert(src: &str, range: &Range<usize>, text: &str) -> String {
    let odd = |s: &str| s.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
    let prefix = odd(&src[..range.start]);
    let mut inserted = escape_pipes(text);
    if prefix && text.trim_start_matches('\\').starts_with('|') {
        if (text.len() - text.trim_start_matches('\\').len()).is_multiple_of(2) {
            inserted.remove(0);
        } else {
            inserted.insert(0, '\\');
        }
    }
    // A replacement may split the escape sequence of the next existing pipe.
    if src[range.end..].trim_start_matches('\\').starts_with('|') {
        let trailing = odd(&inserted) ^ (prefix && inserted.trim_start_matches('\\').is_empty());
        if trailing != odd(&src[..range.end]) {
            inserted.push('\\');
        }
    }
    inserted
}

#[derive(Clone, Copy)]
pub enum CellTextMode {
    Replace,
    Prepend,
    Append,
}

pub enum CellPaste<'a> {
    /// Plain paste repeats one value over a whole rectangle in Live Preview.
    Plain(&'a str),
    /// Addressed cell contents only, never fall back to prose replacement.
    Block(&'a str, CellTextMode),
    Clipboard(&'a str),
    Repeat(&'a str),
    Fragments(&'a [&'a str]),
}

/// None leaves the ordinary prose clipboard route in charge.
pub fn paste_live_cells(
    src: &str,
    selections: &[(Range<usize>, bool)],
    input: CellPaste<'_>,
) -> Result<Option<FormatEdit>> {
    let count = selections.len();
    if count == 0 || !src.contains('|') {
        return Ok(None);
    }
    if count > 4096 {
        return Err("Для вставки доступно до 4096 позиций".into());
    }
    let rows = markdown_rows(src);
    let block = match (&input, selections) {
        (CellPaste::Block(_, mode), [(span, reversed)]) => Some((span, *mode, *reversed)),
        (CellPaste::Block(..), _) => return Err("Укажите один диапазон таблицы".into()),
        (CellPaste::Plain(_), [(span, reversed)])
            if !span.is_empty()
                && area::in_cell(&rows, span.start)
                && area::in_cell(&rows, span.end)
                && !rows
                    .get(rows.partition_point(|r| r.source.end < span.start))
                    .is_some_and(|r| r.contains_span(span)) =>
        {
            Some((span, CellTextMode::Replace, *reversed))
        }
        _ => None,
    };
    let targets;
    let selections = if let Some((span, mode, _)) = block {
        targets = area::text_targets(src, &rows, span, mode)?;
        targets.as_slice()
    } else {
        selections
    };
    let count = selections.len();
    let mut positions: Vec<_> = selections.iter().enumerate().collect();
    positions.sort_unstable_by_key(|(_, (r, _))| r.start);
    let cell = |r: &Range<usize>| {
        let i = rows.partition_point(|row| row.source.end < r.start);
        rows.get(i).filter(|row| row.contains_span(r)).map(|_| i)
    };
    if !positions.iter().any(|(_, (r, _))| cell(r).is_some()) {
        return Ok(None);
    }
    let parts = match input {
        CellPaste::Fragments(values) => {
            if count < 2 || values.len() != count || values.iter().any(|v| v.is_empty()) {
                return Err("Для каждой позиции нужен непустой фрагмент".into());
            }
            values.to_vec()
        }
        CellPaste::Clipboard(text)
        | CellPaste::Repeat(text)
        | CellPaste::Plain(text)
        | CellPaste::Block(text, _) => {
            if text.is_empty() || text.len() > 16 * 1024 * 1024 {
                return Err("Для вставки нужен текст до 16 МиБ".into());
            }
            let lines = if count > 1 && matches!(input, CellPaste::Clipboard(_)) {
                text.split_terminator('\n')
                    .take(count + 1)
                    .map(|s| s.strip_suffix('\r').unwrap_or(s))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            if lines.len() == count {
                lines
            } else {
                vec![text; count]
            }
        }
    };
    let mut patches = Vec::with_capacity(count);
    let mut remaining = 16 * 1024 * 1024usize;
    let mut current = None;
    let mut length = 0;
    let mut previous_end = 0;
    let mut delta = 0isize;
    let mut expected = Vec::new();
    let mut last_header = None;
    for ((index, (r, _)), value) in positions.into_iter().zip(parts) {
        src.get(r.clone()).ok_or("Недопустимое выделение")?;
        if r.start < previous_end || value.len() > remaining || value.contains('\0') {
            return Err("Проверьте выделения и размер вставки до 16 МиБ".into());
        }
        previous_end = r.end;
        let inserted = if let Some(i) = cell(r) {
            let row = &rows[i];
            if current != Some(i) {
                let header = rows.partition_point(|other| other.header < row.header);
                if last_header != Some(header) {
                    if !rows[header].complete() {
                        return Err("Таблица разобрана не полностью".into());
                    }
                    let end = rows.partition_point(|other| other.header <= row.header);
                    expected.push((
                        rows[header].source.start.saturating_add_signed(delta),
                        header..end,
                    ));
                    last_header = Some(header);
                }
                current = Some(i);
                length = row.source.len();
            }
            if value.len() > 8192 {
                return Err("Строка таблицы превышает 8192 байта".into());
            }
            // Match quoted TSV fields. A text fragment belongs to one cell,
            // even when it contains paragraph breaks or literal tabs.
            let normalized;
            let value = if value.contains(['\n', '\r', '\t']) {
                normalized = value
                    .replace("\r\n", "\n")
                    .replace(['\n', '\r'], "<br>")
                    .replace('\t', "&#9;");
                normalized.as_str()
            } else {
                value
            };
            let inserted = cell_insert(src, r, value);
            length = length - r.len() + inserted.len();
            if length > 8192 {
                return Err("Строка таблицы превышает 8192 байта".into());
            }
            inserted
        } else {
            let i = rows.partition_point(|row| row.source.end < r.start);
            if rows.get(i).is_some_and(|row| row.source.start <= r.end) {
                return Err("Выделение пересекает границу ячейки".into());
            }
            value.replace("\r\n", "\n").replace('\r', "\n")
        };
        remaining = remaining
            .checked_sub(inserted.len())
            .ok_or("Размер вставки превышает 16 МиБ")?;
        let end = inserted.len();
        delta += end as isize - r.len() as isize;
        patches.push((r.clone(), inserted, end..end, index));
    }
    let mut edit = crate::formatting::combine(src, selections, patches)?;
    if !edit.body_only(src) {
        return Err("Вставка затрагивает свойства заметки".into());
    }
    // Markdown can stop recognizing a table even with every pipe escaped,
    // e.g. after a block marker in an unbordered first cell. Reparse once
    // for the whole batch, accounting for edits in preceding prose.
    let mut after = src.to_owned();
    after.replace_range(edit.range.clone(), &edit.text);
    let parsed = markdown_rows(&after);
    let message = "Вставка изменит структуру таблицы";
    for (start, original) in expected {
        let first = parsed.partition_point(|row| row.source.start < start);
        let header = parsed.get(first).ok_or(message)?;
        let end = parsed.partition_point(|row| row.header <= header.header);
        if header.source.start != start
            || header.row != header.header
            || !header.complete()
            || end - first != original.len()
            || parsed[first..end]
                .iter()
                .zip(&rows[original])
                .any(|(new, old)| new.cells.len() != old.cells.len())
        {
            return Err(message.into());
        }
    }
    if let Some((_, _, reversed)) = block {
        // Keep one logical rectangle, not a cursor at every modified cell.
        let first = edit.selections.first().ok_or(message)?.0.start;
        let last = edit.selections.last().ok_or(message)?.0.end;
        let bounds = area::text_bounds(&after, &parsed, first..last)?;
        edit.selections = vec![(bounds, reversed)];
    }
    Ok(Some(edit))
}

/// Paste a single line into one or more cells without creating columns.
/// Multiline/TSV input remains the responsibility of the range editor.
pub fn paste_cell_text(
    src: &str,
    selections: &[(Range<usize>, bool)],
    text: &str,
) -> Option<FormatEdit> {
    if text.is_empty()
        || selections.is_empty()
        || text.len().saturating_mul(selections.len()) > 16 * 1024 * 1024
        || text.contains(['\n', '\r', '\t', '\0'])
        || text.len() > 8192
        || !src.contains('|')
    {
        return None;
    }
    let rows = markdown_rows(src);
    let mut patches = Vec::new();
    for (i, (r, _)) in selections.iter().enumerate() {
        src.get(r.clone())?;
        let row = rows.get(rows.partition_point(|row| row.source.end < r.start))?;
        if !row.contains_span(r) {
            return None;
        }
        let inserted = cell_insert(src, r, text);
        let end = inserted.len();
        patches.push((r.clone(), inserted, end..end, i));
    }
    crate::formatting::combine(src, selections, patches).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAction {
    InsertTable,
    DeleteTable,
    Transpose,
    /// Visible rows including the heading, then columns.
    InsertSized(usize, usize),
    RowAbove,
    RowBelow,
    /// Zero-based data row, excluding heading and delimiter.
    RowTo(usize),
    RowUp,
    RowDown,
    RemoveRow,
    ColumnBefore,
    ColumnAfter,
    ColumnTo(usize),
    ColumnLeft,
    ColumnRight,
    RemoveColumn,
    ClearRow,
    ClearColumn,
    FillDown,
    FillUp,
    FillRight,
    FillLeft,
    AlignDefault,
    AlignLeft,
    AlignCenter,
    AlignRight,
    DuplicateRow,
    DuplicateColumn,
    SortAscending,
    SortDescending,
    SortVisibleAscending,
    SortVisibleDescending,
    AppendRow,
    ExtendRows(usize),
    ExtendColumns(usize),
    NextCellDown,
    CellBreak,
}

#[derive(Clone)]
struct Line<'a> {
    original: usize,
    prefix: &'a str,
    cells: Vec<&'a str>,
    suffix: &'a str,
}
impl Line<'_> {
    fn write(&self, out: &mut String) {
        out.push_str(self.prefix);
        // Outer pipes are necessary when an edge cell goes blank or a
        // two-column table shrinks to one column.
        if self.prefix.is_empty() && (self.cells.len() == 1 || self.cells[0].trim().is_empty()) {
            out.push('|');
        }
        out.push_str(&self.cells.join("|"));
        if self.suffix.is_empty()
            && (self.cells.len() == 1 || self.cells.last().unwrap().trim().is_empty())
        {
            out.push('|');
        }
        out.push_str(self.suffix);
    }
}

pub fn edit_table(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: TableAction,
) -> Result<FormatEdit> {
    edit_table_at_corner(src, selections, action, None)
}

/// For Enter commands, resolve a complete rectangle before editing. A caret
/// or partial selection in one cell keeps its exact original byte offsets.
/// Explicit coordinate ranges without a corner still require a single cell.
pub fn edit_table_at_corner(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: TableAction,
    anchor_right: Option<bool>,
) -> Result<FormatEdit> {
    use TableAction::*;
    let [(sel, reversed)] = selections else {
        return Err("Выберите одну ячейку".into());
    };
    if src.get(sel.clone()).is_none() {
        return Err("Положение курсора изменилось".into());
    }
    if matches!(action, InsertTable | InsertSized(..)) {
        let (height, width) = match action {
            InsertSized(h, w) => (h, w),
            _ => (2, 2),
        };
        if !(1..=64).contains(&height) || !(1..=64).contains(&width) {
            return Err("Выберите от 1 до 64 строк и столбцов".into());
        }
        return insert::insert(src, sel.clone(), height, width, None, None);
    }
    let all = markdown_rows(src);
    let active = anchor_right
        .filter(|_| matches!(action, CellBreak | NextCellDown) && !sel.is_empty())
        .and_then(|right| active_cell_range(&all, sel, *reversed, right, |r| cell_content(src, r)))
        .and_then(|raw| cell_content(src, raw));
    let sel = active.as_ref().unwrap_or(sel);
    let at = all.partition_point(|r| r.source.end < sel.start);
    let msg = "Поставьте курсор в ячейку таблицы";
    let row = all.get(at).ok_or(msg)?;
    if row.divider() {
        return Err(msg.into());
    }
    let single = row
        .cells
        .iter()
        .position(|r| r.start <= sel.start && sel.end <= r.end);
    let first = all.partition_point(|r| r.header < row.header);
    let rows = &all[first..all.partition_point(|r| r.header <= row.header)];
    if rows[0].incomplete {
        return Err("Проверьте число ячеек и длину строк во всей таблице".into());
    }
    let (vertical, horizontal) = if let Some(col) = single {
        let i = at - first;
        (i..i + 1, col..col + 1)
    } else {
        let bounds = area::structural_range(src, &all, sel)?;
        if matches!(action, CellBreak | NextCellDown | AppendRow) {
            return Err("Для этой команды выберите одну ячейку".into());
        }
        bounds
    };
    if matches!(action, FillDown | FillUp | FillRight | FillLeft) {
        let mut edit = area::fill(src, rows, vertical, horizontal, action)?;
        edit.selections[0].1 = selections[0].1;
        return Ok(edit);
    }
    if action == DeleteTable {
        // Keep the list or quote prefix and final line ending in place.
        let header = rows[0].source.start;
        let line = src[..header].rfind('\n').map_or(0, |i| i + 1);
        let start = if rows[0].line_start < header {
            header
        } else if line == 0 && src.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            line
        };
        let end = rows.last().ok_or(msg)?.source.end;
        if !src[start..header.max(start)]
            .trim_matches([' ', '\t'])
            .is_empty()
            || !(end == src.len() || src[end..].starts_with('\n') || src[end..].starts_with("\r\n"))
        {
            return Err("Не удалось определить границы таблицы".into());
        }
        let edit = FormatEdit {
            range: start..end,
            text: String::new(),
            selections: vec![(start..start, false)],
        };
        if !edit.body_only(src) {
            return Err("Удаление таблицы не может менять свойства заметки".into());
        }
        return Ok(edit);
    }
    let (mut index, mut col) = (vertical.start, horizontal.start);
    // Physical height includes the separator only for selections starting
    // at the header. Row mutations below reject those selections.
    let (mut height, mut width) = (vertical.len(), horizontal.len());
    let n = row.cells.len();
    if action == CellBreak {
        // A cell selected by navigation keeps its contents. An explicit caret
        // places the break inside the cell without splitting the source row.
        let at = sel.end;
        let mut edit = checked(
            src,
            at..at,
            "<br>".into(),
            rows[0].source.start,
            rows.len(),
            n,
            (index, col),
        )?;
        let cursor = at + "<br>".len();
        edit.selections = vec![(cursor..cursor, false)];
        return Ok(edit);
    }
    if action == NextCellDown {
        let below = if index == 0 { 2 } else { index + 1 };
        if let Some(next) = rows.get(below) {
            let target = cell_content(src, next.cells[col].clone()).ok_or(msg)?;
            return Ok(FormatEdit {
                range: sel.start..sel.start,
                text: String::new(),
                selections: vec![(target, false)],
            });
        }
    }
    if let ExtendRows(count) | ExtendColumns(count) = action {
        if !(1..=64).contains(&count) {
            return Err("За один раз можно добавить от 1 до 64 строк или столбцов".into());
        }
        let start = rows[0].source.start;
        let end = rows.last().unwrap().source.end;
        if matches!(action, ExtendRows(_)) {
            // Append without serializing existing lines. A header-only table
            // has no body row to inherit outer pipes and indentation from.
            let template = if rows.len() == 2 {
                &rows[0]
            } else {
                rows.last().unwrap()
            };
            let blank = Line {
                original: usize::MAX,
                prefix: &src[template.source.start..template.cells[0].start],
                cells: vec!["  "; n],
                suffix: &src[template.cells[n - 1].end..template.source.end],
            };
            let mut inserted = String::new();
            for _ in 0..count {
                let last = rows.last().unwrap();
                inserted.push_str(&src[rows[rows.len() - 2].source.end..last.source.start]);
                blank.write(&mut inserted);
            }
            return checked(
                src,
                end..end,
                inserted,
                start,
                rows.len() + count,
                n,
                (rows.len(), 0),
            );
        }
        if n + count > 64 {
            return Err("В таблице не может быть больше 64 столбцов".into());
        }
        // Bound the expansion before materializing a very tall table.
        let growth = rows.iter().try_fold(0usize, |total, r| {
            let at = r.cells[n - 1].end;
            let extra = count * if r.divider() { 6 } else { 3 } + usize::from(at == r.source.end);
            if r.source.len() + extra > 8192 {
                return Err("После добавления столбцов строка превысит 8192 байта");
            }
            if total + extra > 16 * 1024 * 1024 {
                return Err("Объём новых ячеек превышает 16 МиБ");
            }
            Ok(total + extra)
        })?;
        // Keep existing cell text and line endings byte-for-byte, including
        // escaped pipes, indentation and a missing leading pipe.
        let mut text = String::with_capacity(end - start + growth);
        let mut cursor = start;
        for r in rows {
            let at = r.cells[n - 1].end;
            text.push_str(&src[cursor..at]);
            for _ in 0..count {
                text.push_str(if r.divider() { "| --- " } else { "|  " });
            }
            if at == r.source.end {
                text.push('|');
            }
            cursor = at;
        }
        text.push_str(&src[cursor..end]);
        return checked(src, start..end, text, start, rows.len(), n + count, (0, n));
    }
    let mut lines = rows
        .iter()
        .map(|r| Line {
            original: r.row,
            prefix: &src[r.source.start..r.cells[0].start],
            cells: r.cells.iter().map(|c| &src[c.clone()]).collect(),
            suffix: &src[r.cells[n - 1].end..r.source.end],
        })
        .collect::<Vec<_>>();
    match action {
        Transpose => {
            let columns = lines.len() - 1;
            if columns > 64 {
                return Err(
                    "Для транспонирования выберите таблицу до 64 строк вместе с заголовком".into(),
                );
            }
            // The Markdown separator is syntax, not a row of data. Retain
            // alignment by output column and the outer pipes of each line.
            let physical = |logical: usize| logical + usize::from(logical != 0);
            let mut output = Vec::with_capacity(n + 1);
            for y in 0..=n {
                let template = if y < lines.len() {
                    y
                } else if lines.len() == 2 {
                    0
                } else {
                    lines.len() - 1
                };
                let cells = if y == 1 {
                    let mut divider = lines[1].cells.clone();
                    divider.resize(columns, " --- ");
                    divider
                } else {
                    let x = y.saturating_sub(1);
                    (0..columns).map(|k| lines[physical(k)].cells[x]).collect()
                };
                output.push(Line {
                    original: y,
                    prefix: lines[template].prefix,
                    suffix: lines[template].suffix,
                    cells,
                });
            }
            lines = output;
            index = physical(horizontal.start);
            height = physical(horizontal.end - 1) + 1 - index;
            col = vertical.start.saturating_sub(1);
            width = (vertical.end - 1).saturating_sub(1) + 1 - col;
        }
        RowAbove | RowBelow | AppendRow | NextCellDown => {
            if action == RowAbove && index == 0 {
                return Err("Нельзя вставить строку над заголовком".into());
            }
            if action == AppendRow {
                if col + 1 != n || index != if lines.len() == 2 { 0 } else { lines.len() - 1 } {
                    return Err(msg.into());
                }
                col = 0;
            }
            if action != RowAbove {
                index = vertical.end.max(2);
            }
            height = 1;
            lines.insert(
                index,
                Line {
                    original: usize::MAX,
                    prefix: &src[row.source.start..row.cells[0].start],
                    cells: vec!["  "; n],
                    suffix: &src[row.cells[n - 1].end..row.source.end],
                },
            );
        }
        RowUp | RowDown | RowTo(_) => {
            let next = match action {
                RowTo(to) => to.saturating_add(2),
                RowUp => index.saturating_sub(1),
                _ => index + 1,
            };
            if index < 2 || next < 2 || next > lines.len() - height {
                return Err("Достигнута граница строк данных".into());
            }
            let moved = lines.drain(vertical).collect::<Vec<_>>();
            lines.splice(next..next, moved);
            index = next;
        }
        DuplicateRow => {
            if index < 2 {
                return Err("Выберите строку данных".into());
            }
            index = vertical.end;
            let copies = lines[vertical].to_vec();
            lines.splice(index..index, copies);
        }
        DuplicateColumn => {
            if n + width > 64 {
                return Err("После дублирования будет больше 64 столбцов".into());
            }
            col = horizontal.end;
            for line in &mut lines {
                let copies = line.cells[horizontal.clone()].to_vec();
                line.cells.splice(col..col, copies);
            }
        }
        SortAscending | SortDescending | SortVisibleAscending | SortVisibleDescending => {
            let displayed = matches!(action, SortVisibleAscending | SortVisibleDescending);
            let descending = matches!(action, SortDescending | SortVisibleDescending);
            let (source, comments) = if displayed {
                crate::delimiters::project(src)
            } else {
                (
                    std::borrow::Cow::Borrowed(src),
                    crate::delimiters::comment_ranges(src),
                )
            };
            // Moving one half of a multi-line comment could reveal hidden text.
            if let Some(row) = rows.get(2) {
                let end = rows.last().unwrap().source.end;
                if comments.iter().any(|r| {
                    r.start < end && r.end > row.source.start && src[r.clone()].contains('\n')
                }) {
                    return Err("Сначала завершите многострочные комментарии в пределах одной строки таблицы".into());
                }
            }
            let projection = displayed.then(|| area::Projection::new(&source, &comments));
            let selected = lines[index].original;
            let data = &mut lines[2..];
            let number = |s: &str| {
                s.trim()
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
            };
            let first = rows[0].row + 2;
            // Stable passes from the least significant key keep memory bounded
            // to one column. Index keys by source row, independent of prior passes.
            for key in horizontal.rev() {
                let keys = rows[2..]
                    .iter()
                    .map(|row| {
                        let range = row.cells[key].clone();
                        let text;
                        let s = if let Some(view) = &projection {
                            text = view.cell(src, range)?.text;
                            text.trim()
                        } else {
                            src[range].trim()
                        };
                        Ok((s.to_lowercase(), number(s)))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let numeric = keys.iter().all(|(s, n)| s.is_empty() || n.is_some());
                data.sort_by(|a, b| {
                    let (x, m) = &keys[a.original - first];
                    let (y, n) = &keys[b.original - first];
                    if x.is_empty() || y.is_empty() {
                        return x.is_empty().cmp(&y.is_empty());
                    }
                    let order = if numeric {
                        m.unwrap().total_cmp(&n.unwrap())
                    } else {
                        x.cmp(y)
                    };
                    if descending { order.reverse() } else { order }
                });
            }
            // A single row follows its content. Multiple rows may separate,
            // so keep the selected rectangle at its original coordinates.
            if height == 1 {
                index = lines
                    .iter()
                    .position(|line| line.original == selected)
                    .unwrap();
            }
        }
        RemoveRow => {
            if index < 2 {
                return Err("Заголовок таблицы должен остаться".into());
            }
            lines.drain(vertical);
            height = 1;
            index = if lines.len() == 2 {
                0
            } else {
                index.min(lines.len() - 1)
            };
        }
        ColumnBefore | ColumnAfter => {
            if n == 64 {
                return Err("В таблице уже 64 столбца".into());
            }
            if action == ColumnAfter {
                col = horizontal.end;
            }
            width = 1;
            for (i, line) in lines.iter_mut().enumerate() {
                line.cells.insert(col, if i == 1 { " --- " } else { "  " })
            }
        }
        RemoveColumn => {
            if n == width {
                return Err("Последний столбец должен остаться".into());
            }
            for line in &mut lines {
                line.cells.drain(horizontal.clone());
            }
            col = col.min(n - width - 1);
            width = 1;
        }
        ColumnLeft | ColumnRight | ColumnTo(_) => {
            let next = match action {
                ColumnTo(to) => Some(to),
                ColumnLeft => col.checked_sub(1),
                _ => Some(col + 1),
            }
            .filter(|&i| i <= n - width)
            .ok_or("Достигнута граница столбцов")?;
            for line in &mut lines {
                let moved = line.cells.drain(horizontal.clone()).collect::<Vec<_>>();
                line.cells.splice(next..next, moved);
            }
            col = next;
        }
        ClearRow => {
            if index < 2 {
                return Err("Выберите строку данных".into());
            }
            for line in &mut lines[vertical] {
                line.cells.fill("  ");
            }
        }
        ClearColumn => {
            if lines.len() == 2 {
                return Err("В таблице нет строк данных".into());
            }
            for line in &mut lines[2..] {
                line.cells[horizontal.clone()].fill("  ");
            }
        }
        AlignDefault | AlignLeft | AlignCenter | AlignRight => {
            lines[1].cells[horizontal].fill(match action {
                AlignDefault => " --- ",
                AlignLeft => " :--- ",
                AlignRight => " ---: ",
                _ => " :---: ",
            });
        }
        FillDown | FillUp | FillRight | FillLeft | CellBreak | InsertTable | DeleteTable
        | InsertSized(..) | ExtendRows(_) | ExtendColumns(_) => {
            unreachable!()
        }
    }
    let sorting = matches!(
        action,
        SortAscending | SortDescending | SortVisibleAscending | SortVisibleDescending
    );
    let mut text = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            // Preserve each existing line boundary, including mixed LF and CRLF.
            let boundary = i.min(rows.len() - 1);
            text.push_str(&src[rows[boundary - 1].source.end..rows[boundary].source.start]);
        }
        if sorting {
            // Only reorder the original rows. Keep optional pipes and whitespace.
            let original = &rows[line.original - rows[0].row];
            text.push_str(&src[original.source.clone()]);
        } else {
            line.write(&mut text);
        }
    }
    let start = rows[0].source.start;
    let edit = checked_range(
        src,
        start..rows.last().unwrap().source.end,
        text,
        start,
        lines.len(),
        lines[0].cells.len(),
        (index..index + height, col..col + width),
    )?;
    if sorting && !edit.body_only(src) {
        return Err("Сортировка не может менять свойства заметки".into());
    }
    if action == Transpose && !edit.body_only(src) {
        return Err("Транспонирование не может менять свойства заметки".into());
    }
    Ok(edit)
}

// Check the new syntax in its real Markdown context before touching the editor.
fn checked(
    src: &str,
    range: Range<usize>,
    text: String,
    start: usize,
    height: usize,
    width: usize,
    target: (usize, usize),
) -> Result<FormatEdit> {
    let (y, x) = target;
    checked_range(src, range, text, start, height, width, (y..y + 1, x..x + 1))
}

fn checked_range(
    src: &str,
    range: Range<usize>,
    text: String,
    start: usize,
    height: usize,
    width: usize,
    (ys, xs): (Range<usize>, Range<usize>),
) -> Result<FormatEdit> {
    let mut after = src.to_owned();
    after.replace_range(range.clone(), &text);
    let parsed = markdown_rows(&after);
    let msg = "Не удалось сохранить структуру таблицы";
    let first = parsed
        .iter()
        .position(|r| r.source.start == start)
        .ok_or(msg)?;
    let table = &parsed[first..parsed.partition_point(|r| r.header <= parsed[first].header)];
    if table.len() != height || table[0].cells.len() != width || table[0].incomplete {
        return Err(msg.into());
    }
    let cell = |y: usize, x: usize| {
        let row = table.get(y).filter(|r| !r.divider()).ok_or(msg)?;
        cell_content(&after, row.cells.get(x).ok_or(msg)?.clone()).ok_or(msg)
    };
    let selected = cell(ys.start, xs.start)?.start..cell(ys.end - 1, xs.end - 1)?.end;
    // Strip identical edges so appending a row is an insertion and unchanged
    // lines keep their editor decorations. Never cut inside a UTF-8 scalar.
    let old = &src[range.clone()];
    let prefix = old
        .chars()
        .zip(text.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    let suffix = old[prefix..]
        .chars()
        .rev()
        .zip(text[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    Ok(FormatEdit {
        range: range.start + prefix..range.end - suffix,
        text: text[prefix..text.len() - suffix].to_owned(),
        selections: vec![(selected, false)],
    })
}

#[cfg(test)]
mod tests {
    use super::{TableAction::*, *};
    const NOTE: &str = "---\nx: ё\n---\n\n🌻\n\nИмя | Где | №\n:--- | :---: | ---:\nЁж | [[А\\|сюда]] | 42\nЖук | сад | 1\n\n# Конец";
    #[test]
    fn text_per_cell_preserves_rectangle_and_note_edges() {
        let src =
            "---\r\nkey: keep\r\n---\r\n\r\n| A | B |\r\n| --- | --- |\r\n| Л | Ю |\r\n\r\nend";
        let span = src.find('Л').unwrap()..src.find('Ю').unwrap() + 'Ю'.len_utf8();
        for (mode, expected) in [
            (CellTextMode::Replace, "| ✦ | ✦ |"),
            (CellTextMode::Prepend, "| ✦Л | ✦Ю |"),
            (CellTextMode::Append, "| Л✦ | Ю✦ |"),
        ] {
            let edit = paste_live_cells(src, &[(span.clone(), true)], CellPaste::Block("✦", mode))
                .unwrap()
                .unwrap();
            let mut out = src.to_owned();
            out.replace_range(edit.range, &edit.text);
            assert_eq!(out, src.replace("| Л | Ю |", expected));
            assert_eq!(edit.selections.len(), 1);
            assert!(edit.selections[0].1);
            assert!(is_cell_rectangle(&out, edit.selections[0].0.clone()));
        }
    }

    fn apply(src: &str, at: usize, action: TableAction) -> (String, Range<usize>) {
        let edit = edit_table(src, &[(at..at, false)], action).unwrap();
        let mut out = src.to_owned();
        out.replace_range(edit.range, &edit.text);
        (out, edit.selections[0].0.clone())
    }
    #[test]
    fn list_tables_keep_markers_out_of_cells_and_row_templates() {
        let task = "- [ ] A | B\n  --- | ---\n  C | D";
        assert!(markdown_rows(task).is_empty());
        for (start, continuation, marker) in [
            ("- ", "  ", Some("•")),
            ("12. ", "    ", Some("12.")),
            ("> 1) ", ">    ", Some("1)")),
            ("- parent\r\n\r\n  + ", "    ", Some("•")),
            ("- parent\r\n\r\n  ", "  ", None),
        ] {
            let src = format!(
                "{start}| A | B |\r\n{continuation}| --- | --- |\r\n{continuation}| Я | 2 |\r\n\r\nend"
            );
            let at = src.find('Я').unwrap();
            let rows = markdown_rows(&src);
            assert_eq!(rows.len(), 3, "{src}");
            assert_eq!(rows[0].display_marker(), marker);
            assert_eq!(rows[0].source.start, start.len());
            assert!(rows[2].display_marker().is_none());
            let data = copy_table_html(&src, at..at, TableCopy::Table).unwrap();
            assert_eq!(data.tsv, "A\tB\nЯ\t2");
            let (more, _) = apply(&src, at, ExtendRows(2));
            assert_eq!(
                more[start.len()..]
                    .matches(&format!("\r\n{continuation}|"))
                    .count(),
                4
            );
            let (removed, _) = apply(&src, at, DeleteTable);
            assert_eq!(removed, format!("{start}\r\n\r\nend"));
            let (moved, _) = apply(&src, at, ColumnRight);
            assert!(moved.starts_with(&format!("{start}| B | A |")));
            assert!(moved.ends_with(&format!("{continuation}| 2 | Я |\r\n\r\nend")));
        }
    }

    #[test]
    fn nested_quote_edits_preserve_containers_and_absolute_offsets() {
        let prefix = "---\r\nkey: keep\r\n---\r\n\r\n> [!note]\r\n>\r\n";
        let table = "> > | A | B |\r\n> > | --- | --- |\r\n> > | Я | [[A\\|Б]] |\r\n> > | А | 2 |";
        let src = format!("{prefix}{table}\r\n\r\nend");
        let at = src.find('Я').unwrap();
        let rows = markdown_rows(&src);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[2].quote_depth, 2);
        let (sorted, sel) = apply(&src, at, SortAscending);
        assert_eq!(&sorted[sel], "Я");
        assert!(sorted.contains("> > | А | 2 |\r\n> > | Я | [[A\\|Б]] |"));
        let (longer, _) = apply(&src, at, ExtendRows(2));
        assert_eq!(longer.matches("\r\n> > |").count(), 6);
        assert!(longer.starts_with(prefix));
        let (removed, _) = apply(&src, at, DeleteTable);
        assert_eq!(removed, format!("{prefix}> > \r\n\r\nend"));
        let html = copy_table_html(&src, at..at, TableCopy::Table).unwrap();
        assert_eq!(html.tsv, "A\tB\nЯ\tБ\nА\t2");
    }

    #[test]
    fn transpose_maps_header_and_selection_without_rewriting_frontmatter() {
        let src =
            "---\r\nkey: yes\r\n---\r\n\r\n|A|B|C|\r\n|:---|---:|---|\n|Ё|[[a\\|b]]|9|\r\n\r\nend";
        let (out, selected) = apply(src, src.find('9').unwrap(), Transpose);
        assert_eq!(
            out,
            "---\r\nkey: yes\r\n---\r\n\r\n|A|Ё|\r\n|:---|---:|\n|B|[[a\\|b]]|\n|C|9|\r\n\r\nend"
        );
        assert_eq!(&out[selected], "9");
        let span = src.find('B').unwrap()..src.find('9').unwrap() + 1;
        let edit = edit_table(src, &[(span, false)], Transpose).unwrap();
        assert_eq!(&out[edit.selections[0].0.clone()], "B|[[a\\|b]]|\n|C|9");
    }

    #[test]
    fn transpose_handles_single_column_and_rejects_excess_width() {
        let (out, selected) = apply("|A|\n|---|\n|B|\n|C|", 1, Transpose);
        assert_eq!(out, "|A|B|C|\n|---| --- | --- |");
        assert_eq!(&out[selected], "A");
        assert_eq!(apply(&out, 1, Transpose).0, "|A|\n|---|\n|B|\n|C|");
        let tall = format!("|A|\n|---|\n{}", "|x|\n".repeat(64));
        assert!(edit_table(&tall, &[(1..1, false)], Transpose).is_err());
    }

    #[test]
    fn enter_uses_active_corner_and_keeps_caret_inside_text() {
        let src = "| а | б |\r\n|---|---|\r\n| вв | г |";
        let span = src.find('а').unwrap()..src.find('г').unwrap() + 'г'.len_utf8();
        let command = |back, right, action| {
            edit_table_at_corner(src, &[(span.clone(), back)], action, Some(right)).unwrap()
        };
        for (back, right, value) in [
            (true, true, "а"),
            (true, false, "б"),
            (false, true, "вв"),
            (false, false, "г"),
        ] {
            let edit = command(back, right, CellBreak);
            assert_eq!(edit.range.start, src.find(value).unwrap() + value.len());
            assert_eq!(edit.text, "<br>");
            let down = command(back, right, NextCellDown);
            if back {
                assert!(down.range.is_empty() && down.text.is_empty());
                assert_eq!(
                    &src[down.selections[0].0.clone()],
                    if right { "вв" } else { "г" }
                );
            } else {
                let mut out = src.to_owned();
                out.replace_range(down.range, &down.text);
                assert_eq!(out, format!("{src}\r\n|  |  |"));
                assert_eq!(
                    down.selections[0].0.start,
                    src.len() + if right { 4 } else { 7 }
                );
            }
        }
        let at = src.find("вв").unwrap() + 'в'.len_utf8();
        let caret = edit_table_at_corner(src, &[(at..at, false)], CellBreak, Some(false)).unwrap();
        assert_eq!(caret.range, at..at);
        assert!(edit_table(src, &[(span, false)], CellBreak).is_err());
    }

    #[test]
    fn enter_skips_separator_and_preserves_column() {
        let (same, selected) = apply(NOTE, NOTE.find("Где").unwrap(), NextCellDown);
        assert_eq!(same, NOTE);
        assert_eq!(&same[selected], r"[[А\|сюда]]");
        let (grown, caret) = apply(NOTE, NOTE.find("сад").unwrap(), NextCellDown);
        assert!(grown.contains("Жук | сад | 1\n|  |  |  |\n\n# Конец"));
        assert!(caret.is_empty());
        assert_eq!(&grown[caret.start - 2..caret.start + 2], "|  |");
        let at = NOTE.find("ад").unwrap();
        let (broken, caret) = apply(NOTE, at, CellBreak);
        assert_eq!(broken, NOTE.replace("сад", "с<br>ад"));
        assert_eq!(caret, at + 4..at + 4);
    }
    #[test]
    fn table_edit_move_column_and_restore() {
        let (out, sel) = apply(NOTE, NOTE.find("сюда").unwrap(), ColumnRight);
        assert_eq!(&out[sel.clone()], r"[[А\|сюда]]");
        assert!(
            out.contains(
                "Имя | №| Где \n:--- | ---:| :---: \nЁж | 42| [[А\\|сюда]] \nЖук | 1| сад "
            )
        );
        assert_eq!(apply(&out, sel.start, ColumnLeft).0, NOTE);
        let (out, sel) = apply(NOTE, NOTE.find("42").unwrap(), ColumnBefore);
        assert!(sel.is_empty());
        assert_eq!(apply(&out, sel.start, RemoveColumn).0, NOTE);
    }
    #[test]
    fn table_edit_rows_and_header() {
        let (out, sel) = apply(NOTE, NOTE.find("сад").unwrap(), RowUp);
        assert_eq!(&out[sel.clone()], "сад");
        assert_eq!(apply(&out, sel.start, RowDown).0, NOTE);
        for action in [RowAbove, RowBelow] {
            let (out, sel) = apply(NOTE, NOTE.find("сюда").unwrap(), action);
            assert!(out.contains("\n|  |  |  |\n"));
            assert_eq!(apply(&out, sel.start, RemoveRow).0, NOTE);
        }
        let raw = "| а | б |\n| - | - |";
        let (out, sel) = apply(raw, raw.find('б').unwrap(), AppendRow);
        assert_eq!(out, format!("{raw}\n|  |  |"));
        assert_eq!(sel.start, raw.len() + 3);
        assert_eq!(apply(&out, sel.start, RemoveRow).0, raw);
    }
    #[test]
    fn table_edit_edge_cells_and_alignment() {
        let raw = "a|b\n-|-\nx|y";
        let (out, sel) = apply(raw, raw.find('y').unwrap(), ColumnAfter);
        assert_eq!(out, "a|b|  |\n-|-| --- \nx|y|  |");
        assert!(sel.is_empty());
        let (out, sel) = apply(raw, raw.find('y').unwrap(), RemoveColumn);
        assert_eq!(out, "|a|\n|-|\n|x|");
        assert!(edit_table(&out, &[(sel, false)], RemoveColumn).is_err());
        for (action, marker) in [
            (AlignLeft, ":---"),
            (AlignRight, "---:"),
            (AlignCenter, ":---:"),
        ] {
            let (out, sel) = apply(raw, 0, action);
            assert_eq!(out, format!("a|b\n {marker} |-\nx|y"));
            assert_eq!(&out[sel], "a");
        }
    }
    #[test]
    fn table_size_limits_and_header() {
        let src = "---\r\ntitle: Ёж\r\n---\r\n\r\n";
        for (h, w) in [(1, 1), (2, 2), (7, 10), (64, 64)] {
            let (out, sel) = apply(src, src.len(), InsertSized(h, w));
            assert!(out.starts_with(src));
            assert_eq!(out.matches("\r\n").count(), src.matches("\r\n").count() + h);
            let rows = markdown_rows(&out);
            assert_eq!(rows.len(), h + 1);
            assert!(rows.iter().all(|r| r.cells.len() == w));
            assert_eq!(cell_content(&out, rows[0].cells[0].clone()), Some(sel));
        }
        for (h, w) in [(0, 1), (1, 0), (65, 1), (1, usize::MAX)] {
            assert!(edit_table("", &[(0..0, false)], InsertSized(h, w)).is_err());
        }
    }

    #[test]
    fn table_edit_insert_and_append() {
        let (out, sel) = apply("Заголовок\n\nТекст", "Заголовок\n".len(), InsertTable);
        assert_eq!(out, "Заголовок\n\n|  |  |\n| --- | --- |\n|  |  |\n\nТекст");
        assert_eq!(sel.start, "Заголовок\n\n| ".len());
        let at = NOTE.find("1\n").unwrap();
        let edit = edit_table(NOTE, &[(at..at + 1, false)], AppendRow).unwrap();
        assert_eq!(edit.range, at + 1..at + 1);
        assert_eq!(edit.text, "\n|  |  |  |");
    }
    #[test]
    fn visible_sort_uses_captions_preserves_markup_and_keeps_blanks_last() {
        let header = "---\r\nid: 007\r\n---\r\n\n| № | B |\n| --- | --- |\r\n";
        let a = "| **10** | big |";
        let b = "| [2](https://example.org/99) | first |";
        let c = "| *2* | second |";
        let blank = "| %%42%% | empty |";
        let src = format!("{header}{a}\n{blank}\r\n{b}\n{c}");
        let (sorted, sel) = apply(&src, src.find("10").unwrap(), SortVisibleAscending);
        assert_eq!(sorted, format!("{header}{b}\n{c}\r\n{a}\n{blank}"));
        assert_eq!(&sorted[sel.clone()], "**10**");
        let (reverse, _) = apply(&sorted, sel.start, SortVisibleDescending);
        assert_eq!(reverse, format!("{header}{a}\n{b}\r\n{c}\n{blank}"));
    }

    #[test]
    fn visible_sort_uses_multiple_keys_and_external_definitions() {
        let src =
            "A|B|C\n---|---|---\n**B**|2|z\n[a][ref]|10|y\na|**2**|x\n\n[ref]: https://example.org";
        let range = src.find("**B**").unwrap()..src.find("10").unwrap() + 2;
        let edit = edit_table(src, &[(range, false)], SortVisibleAscending).unwrap();
        let mut out = src.to_owned();
        out.replace_range(edit.range, &edit.text);
        assert_eq!(
            out,
            "A|B|C\n---|---|---\na|**2**|x\n[a][ref]|10|y\n**B**|2|z\n\n[ref]: https://example.org"
        );
    }

    #[test]
    fn table_edit_sort_duplicate_and_keep_selection() {
        let src = "| Имя | № |\n| --- | --- |\n| Ёж | 10 |\n| Пёс | 2 |\n| Кот | 2 |\n| Жук |  |";
        let (out, sel) = apply(src, src.find("10").unwrap(), SortAscending);
        assert!(out.ends_with("| Пёс | 2 |\n| Кот | 2 |\n| Ёж | 10 |\n| Жук |  |"));
        assert_eq!(&out[sel.clone()], "10");
        assert_eq!(apply(&out, sel.start, SortDescending).0, src);
        for (dup, remove) in [(DuplicateColumn, RemoveColumn), (DuplicateRow, RemoveRow)] {
            let (out, sel) = apply(src, src.find("Кот").unwrap(), dup);
            assert_eq!(out.matches("Кот").count(), 2);
            assert_eq!(apply(&out, sel.start, remove).0, src);
        }
        let (out, sel) = apply("a|b\n-|-\nZ|1\na|2", 8, SortAscending);
        assert_eq!(out, "a|b\n-|-\na|2\nZ|1");
        assert_eq!(&out[sel], "Z");
    }
    #[test]
    fn table_sort_block_uses_stable_keys_and_preserves_line_boundaries() {
        let src =
            "# Title\r\n\n|A|B|C|\n|---|---|---|\r\n|b|1|x|\n|a|10|y|\r\n|A|2|z|\n|a|2|w|\n|a||q|";
        let span = src.find("b|1").unwrap()..src.find("10").unwrap() + 2;
        for (action, expected) in [
            (
                SortAscending,
                "|A|2|z|\n|a|2|w|\r\n|a|10|y|\n|a||q|\n|b|1|x|",
            ),
            (
                SortDescending,
                "|b|1|x|\n|a|10|y|\r\n|A|2|z|\n|a|2|w|\n|a||q|",
            ),
        ] {
            let edit = edit_table(src, &[(span.clone(), false)], action).unwrap();
            let mut out = src.to_owned();
            out.replace_range(edit.range, &edit.text);
            assert_eq!(
                out,
                format!("# Title\r\n\n|A|B|C|\n|---|---|---|\r\n{expected}")
            );
            let block = selected_cells(&markdown_rows(&out), &edit.selections[0].0).unwrap();
            assert_eq!((block.height, block.width), (2, 2));
        }
    }

    #[test]
    fn table_edit_crlf_keeps_yaml_and_eof() {
        let src = "---\r\nx: |\r\n  a|b\r\n  -|-\r\n---\r\n\r\na|b\r\n-|-\r\nx|y";
        assert!(
            edit_table(
                src,
                &[(src.find("a|b").unwrap()..src.find("a|b").unwrap(), false)],
                ColumnAfter
            )
            .is_err()
        );
        let (out, _) = apply(src, src.len(), AppendRow);
        assert_eq!(out, format!("{src}\r\n|  |  |"));
    }
    #[test]
    fn table_edit_non_adjacent_moves_are_stable_and_reversible() {
        let src = "# Заголовок\n\n| A | B | C |\n| :- | -: | :-: |\n| Я | 2 | 3 |\n| Ю | 4 | 5 |\n| Э | 6 | 7 |\n\nТекст";
        let at = src.find('Я').unwrap();
        let (down, sel) = apply(src, at, RowTo(2));
        assert!(down.contains("| Ю | 4 | 5 |\n| Э | 6 | 7 |\n| Я | 2 | 3 |"));
        assert_eq!(&down[sel.clone()], "Я");
        assert_eq!(apply(&down, sel.start, RowTo(0)).0, src);
        let (right, sel) = apply(src, at, ColumnTo(2));
        assert!(right.contains("| B | C | A |\n| -: | :-: | :- |\n| 2 | 3 | Я |"));
        assert_eq!(&right[sel.clone()], "Я");
        assert_eq!(apply(&right, sel.start, ColumnTo(0)).0, src);
        for action in [
            RowTo(3),
            RowTo(usize::MAX),
            ColumnTo(3),
            ColumnTo(usize::MAX),
        ] {
            assert!(edit_table(src, &[(at..at, false)], action).is_err());
        }
        let header = src.find('A').unwrap();
        assert!(edit_table(src, &[(header..header, false)], RowTo(1)).is_err());
    }
    #[test]
    fn table_block_move_duplicate_and_remove_preserve_context() {
        let src = "---\r\nkey: ё\r\n---\r\n\r\n|A|B|C|\r\n|:---|---:|:---:|\r\n|а|б|в|\r\n|г|д|е|\r\n|ж|з|и|\r\n\r\n# End";
        let span = src.find('а').unwrap()..src.find('д').unwrap() + 'д'.len_utf8();
        let change = |src: &str, span: Range<usize>, action| {
            let edit = edit_table(src, &[(span, false)], action).unwrap();
            let mut out = src.to_owned();
            out.replace_range(edit.range, &edit.text);
            (out, edit.selections[0].0.clone())
        };
        for (forward, back) in [
            (RowTo(1), RowUp),
            (ColumnTo(1), ColumnLeft),
            (DuplicateRow, RemoveRow),
            (DuplicateColumn, RemoveColumn),
        ] {
            let (out, selected) = change(src, span.clone(), forward);
            assert_ne!(out, src);
            let block = selected_cells(&markdown_rows(&out), &selected).unwrap();
            assert_eq!((block.height, block.width), (2, 2));
            assert_eq!(change(&out, selected, back).0, src);
        }
        let (aligned, _) = change(src, span.clone(), AlignLeft);
        assert!(aligned.contains("| :--- | :--- |:---:|"));
        let all_data = span.start..src.find('и').unwrap() + 'и'.len_utf8();
        let (header, _) = change(src, all_data.clone(), RemoveRow);
        assert_eq!(markdown_rows(&header).len(), 2);
        for (sel, action) in [
            (span.clone(), RowTo(2)),
            (span.clone(), ColumnTo(2)),
            (all_data, RemoveColumn),
            (src.find('A').unwrap()..span.end, RemoveRow),
        ] {
            assert!(edit_table(src, &[(sel, false)], action).is_err());
        }
    }

    #[test]
    fn table_extend_header_only_and_preserve_endings() {
        let src = "---\r\ntitle: Ёж\r\n---\r\n\r\nИмя|№\r\n:---|---:";
        let at = src.find("Имя").unwrap();
        let (more, caret) = apply(src, at, ExtendRows(2));
        assert_eq!(more, format!("{src}\r\n|  |  |\r\n|  |  |"));
        assert!(caret.is_empty());
        assert_eq!(caret.start, src.len() + 4);
        let (wide, target) = apply(&more, caret.start, ExtendColumns(2));
        assert!(wide.contains("Имя|№|  |  |\r\n:---|---:| --- | --- |"));
        assert!(wide.ends_with("|  |  |  |  |"));
        let rows = markdown_rows(&wide);
        assert_eq!(rows.len(), 4);
        assert_eq!(cell_content(&wide, rows[0].cells[2].clone()), Some(target));
        for action in [
            ExtendRows(0),
            ExtendRows(65),
            ExtendColumns(0),
            ExtendColumns(63),
        ] {
            assert!(edit_table(src, &[(at..at, false)], action).is_err());
        }
    }

    #[test]
    fn table_edit_refuses_unsafe_targets() {
        for (raw, at, op) in [
            ("~~~\n\n~~~", 4, InsertTable),
            ("---\na: 2\n\n---", 9, InsertTable),
            ("a|b\n-|-\nx|y|z", 0, ColumnAfter),
            ("a|b\n-|-", 0, RemoveRow),
            ("a|b\n-|-", 0, AppendRow),
            ("a|b\n-|-", 4, ColumnAfter),
        ] {
            assert!(edit_table(raw, &[(at..at, false)], op).is_err(), "{raw}");
        }
        assert!(edit_table(NOTE, &[], ColumnLeft).is_err());
    }
}
