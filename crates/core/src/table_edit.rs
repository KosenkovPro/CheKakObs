use crate::{FormatEdit, Result, cell_content, markdown_rows};
use std::ops::Range;
mod area;
mod tsv;
pub(crate) use tsv::parse_properties;
pub(crate) use area::escape_pipes;
pub use area::{
    CellSelection, TableCopy, append_tsv_cell, copy_cells, copy_table_part, in_cell, is_cell_rectangle,
    rectangle_origin, replace_cells, selected_cells, table_selection, table_selection_bounds,
};
pub use tsv::table_from_tsv;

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
        let mut inserted = escape_pipes(text);
        // A backslash immediately before the insertion may already escape
        // the first separator. Preserve the existing source bytes.
        if src[..r.start]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count()
            % 2
            == 1
        {
            let slashes = text.bytes().take_while(|&b| b == b'\\').count();
            if text.as_bytes().get(slashes) == Some(&b'|') {
                if slashes % 2 == 0 {
                    inserted.remove(0);
                } else {
                    inserted.insert(0, '\\');
                }
            }
        }
        if src[r.end..].starts_with('|')
            && inserted.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
        {
            inserted.push('\\');
        }
        let end = inserted.len();
        patches.push((r.clone(), inserted, end..end, i));
    }
    crate::formatting::combine(src, selections, patches).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAction {
    InsertTable,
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
    AlignDefault,
    AlignLeft,
    AlignCenter,
    AlignRight,
    DuplicateRow,
    DuplicateColumn,
    SortAscending,
    SortDescending,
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
    use TableAction::*;
    let [(sel, _)] = selections else {
        return Err("Выберите одну ячейку".into());
    };
    if src.get(sel.clone()).is_none() {
        return Err("Положение курсора изменилось".into());
    }
    let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
    if matches!(action, InsertTable | InsertSized(..)) {
        let (height, width) = match action {
            InsertSized(h, w) => (h, w),
            _ => (2, 2),
        };
        if !(1..=64).contains(&height) || !(1..=64).contains(&width) {
            return Err("Выберите от 1 до 64 строк и столбцов".into());
        }
        let start = src[..sel.start].rfind('\n').map_or(0, |i| i + 1);
        let end = src[start..]
            .find(['\r', '\n'])
            .map_or(src.len(), |i| start + i);
        if sel.end > end || !src[start..end].trim().is_empty() {
            return Err("Поставьте курсор на пустую строку".into());
        }
        let mut text = String::new();
        if start > 0
            && src[..start]
                .lines()
                .next_back()
                .is_some_and(|s| !s.trim().is_empty())
        {
            text.push_str(newline)
        }
        let header = start + text.len();
        for i in 0..=height {
            if i > 0 {
                text.push_str(newline);
            }
            text.push('|');
            for _ in 0..width {
                text.push_str(if i == 1 { " --- |" } else { "  |" });
            }
        }
        if end < src.len() {
            text.push_str(newline)
        }
        let edit = checked(src, start..end, text, header, height + 1, width, (0, 0))?;
        if !edit.body_only(src) {
            return Err("Таблица не может менять свойства заметки".into());
        }
        return Ok(edit);
    }
    let all = markdown_rows(src);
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
                inserted.push_str(newline);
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
        SortAscending | SortDescending => {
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
                        let s = src[row.cells[key].clone()].trim();
                        (s.to_lowercase(), number(s))
                    })
                    .collect::<Vec<_>>();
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
                    if action == SortDescending {
                        order.reverse()
                    } else {
                        order
                    }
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
        CellBreak | InsertTable | InsertSized(..) | ExtendRows(_) | ExtendColumns(_) => {
            unreachable!()
        }
    }
    let mut text = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            // Preserve each existing line boundary, including mixed LF and CRLF.
            let boundary = i.min(rows.len() - 1);
            text.push_str(&src[rows[boundary - 1].source.end..rows[boundary].source.start]);
        }
        line.write(&mut text);
    }
    let start = rows[0].source.start;
    checked_range(
        src,
        start..rows.last().unwrap().source.end,
        text,
        start,
        lines.len(),
        lines[0].cells.len(),
        (index..index + height, col..col + width),
    )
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
    fn apply(src: &str, at: usize, action: TableAction) -> (String, Range<usize>) {
        let edit = edit_table(src, &[(at..at, false)], action).unwrap();
        let mut out = src.to_owned();
        out.replace_range(edit.range, &edit.text);
        (out, edit.selections[0].0.clone())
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
        let src = "# Title\r\n\n|A|B|C|\n|---|---|---|\r\n|b|1|x|\n|a|10|y|\r\n|A|2|z|\n|a|2|w|\n|a||q|";
        let span = src.find("b|1").unwrap()..src.find("10").unwrap() + 2;
        for (action, expected) in [
            (SortAscending, "|A|2|z|\n|a|2|w|\r\n|a|10|y|\n|a||q|\n|b|1|x|"),
            (SortDescending, "|b|1|x|\n|a|10|y|\r\n|A|2|z|\n|a|2|w|\n|a||q|"),
        ] {
            let edit = edit_table(src, &[(span.clone(), false)], action).unwrap();
            let mut out = src.to_owned();
            out.replace_range(edit.range, &edit.text);
            assert_eq!(out, format!("# Title\r\n\n|A|B|C|\n|---|---|---|\r\n{expected}"));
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
