use crate::{FormatEdit, Result, cell_content, markdown_rows};
use std::ops::Range;
mod area;
mod tsv;
pub(crate) use area::escape_pipes;
pub use area::{
    CellSelection, TableCopy, copy_cells, copy_table_part, in_cell, is_cell_rectangle,
    rectangle_origin, replace_cells, selected_cells, table_selection,
};
pub use tsv::table_from_tsv;

/// Paste a single line into one or more cells without creating columns.
/// Multiline/TSV input remains the responsibility of the range editor.
pub fn paste_cell_text(
    src: &str,
    selections: &[(Range<usize>, bool)],
    text: &str,
) -> Option<FormatEdit> {
    if !text.contains('|')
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
    if action == InsertTable {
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
        text.push_str(&["|  |  |", "| --- | --- |", "|  |  |"].join(newline));
        if end < src.len() {
            text.push_str(newline)
        }
        return checked(src, start..end, text, header, 3, 2, (0, 0));
    }
    let all = markdown_rows(src);
    let at = all.partition_point(|r| r.source.end < sel.start);
    let msg = "Поставьте курсор в ячейку таблицы";
    let row = all.get(at).ok_or(msg)?;
    if row.divider() {
        return Err(msg.into());
    }
    let mut col = row
        .cells
        .iter()
        .position(|r| r.start <= sel.start && sel.end <= r.end)
        .ok_or(msg)?;
    let first = all.partition_point(|r| r.header < row.header);
    let rows = &all[first..all.partition_point(|r| r.header <= row.header)];
    if rows[0].incomplete {
        return Err("Проверьте число ячеек и длину строк во всей таблице".into());
    }
    let mut index = at - first;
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
            index = if index == 0 {
                2
            } else {
                index + usize::from(action != RowAbove)
            };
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
            if index < 2 || next < 2 || next >= lines.len() {
                return Err("Достигнута граница строк данных".into());
            }
            let moved = lines.remove(index);
            lines.insert(next, moved);
            index = next;
        }
        DuplicateRow => {
            if index < 2 {
                return Err("Выберите строку данных".into());
            }
            lines.insert(index + 1, lines[index].clone());
            index += 1;
        }
        DuplicateColumn => {
            if n == 64 {
                return Err("В таблице уже 64 столбца".into());
            }
            for line in &mut lines {
                line.cells.insert(col + 1, line.cells[col]);
            }
            col += 1;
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
            let keys = data
                .iter()
                .map(|line| {
                    let s = line.cells[col].trim();
                    (s.to_lowercase(), number(s))
                })
                .collect::<Vec<_>>();
            let numeric = keys.iter().all(|(s, n)| s.is_empty() || n.is_some());
            let first = rows[0].row + 2;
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
            index = lines
                .iter()
                .position(|line| line.original == selected)
                .unwrap();
        }
        RemoveRow => {
            if index < 2 {
                return Err("Заголовок таблицы должен остаться".into());
            }
            lines.remove(index);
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
            col += usize::from(action == ColumnAfter);
            for (i, line) in lines.iter_mut().enumerate() {
                line.cells.insert(col, if i == 1 { " --- " } else { "  " })
            }
        }
        RemoveColumn => {
            if n == 1 {
                return Err("Последний столбец должен остаться".into());
            }
            for line in &mut lines {
                line.cells.remove(col);
            }
            col = col.min(n - 2);
        }
        ColumnLeft | ColumnRight | ColumnTo(_) => {
            let next = match action {
                ColumnTo(to) => Some(to),
                ColumnLeft => col.checked_sub(1),
                _ => Some(col + 1),
            }
            .filter(|&i| i < n)
            .ok_or("Достигнута граница столбцов")?;
            for line in &mut lines {
                let moved = line.cells.remove(col);
                line.cells.insert(next, moved);
            }
            col = next;
        }
        ClearRow => {
            if index < 2 {
                return Err("Выберите строку данных".into());
            }
            lines[index].cells.fill("  ");
        }
        ClearColumn => {
            if lines.len() == 2 {
                return Err("В таблице нет строк данных".into());
            }
            for line in &mut lines[2..] {
                line.cells[col] = "  ";
            }
        }
        AlignDefault | AlignLeft | AlignCenter | AlignRight => {
            lines[1].cells[col] = match action {
                AlignDefault => " --- ",
                AlignLeft => " :--- ",
                AlignRight => " ---: ",
                _ => " :---: ",
            };
        }
        CellBreak | InsertTable => unreachable!(),
    }
    let mut text = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            text.push_str(newline)
        }
        line.write(&mut text);
    }
    let start = rows[0].source.start;
    checked(
        src,
        start..rows.last().unwrap().source.end,
        text,
        start,
        lines.len(),
        lines[0].cells.len(),
        (index, col),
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
    let selected = cell_content(&after, table[target.0].cells[target.1].clone()).ok_or(msg)?;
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
