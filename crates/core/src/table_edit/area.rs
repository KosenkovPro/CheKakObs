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
    src.get(sel.clone()).ok_or("Положение курсора изменилось")?;
    let rows = markdown_rows(src);
    let block = expanded(&rows, sel, scope)?;
    let mut out = String::new();
    for y in block.y.clone() {
        if y != block.y.start {
            out.push('\n')
        }
        for x in block.x.clone() {
            if x != block.x.start {
                out.push('\t')
            }
            let cell = src[block.rows[physical(y)].cells[x].clone()].trim();
            let cell = crate::markup::spreadsheet_text(cell);
            append_tsv_cell(&mut out, &cell)?;
        }
    }
    // Distinguish a trailing empty row from a spreadsheet's final newline.
    if out.is_empty() || out.ends_with('\n') {
        out.push('\n')
    }
    Ok(out)
}

pub fn append_tsv_cell(out: &mut String, cell: &str) -> Result<()> {
    if cell.contains(['\r', '\0']) {
        return Err("В ячейке есть управляющие символы".into());
    }
    if cell.contains(['"', '\t', '\n']) {
        out.push('"');
        out.push_str(&cell.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(cell);
    }
    Ok(())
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

/// None clears the selected rectangle. A single cell anchors the top left
/// of a paste. An explicit rectangle must match the clipboard dimensions.
pub fn replace_cells(src: &str, sel: Range<usize>, clipboard: Option<&str>) -> Result<FormatEdit> {
    src.get(sel.clone()).ok_or("Положение курсора изменилось")?;
    let rows = markdown_rows(src);
    let block = area(&rows, &sel)?;
    let values = clipboard.map(parse).transpose()?;
    let (h, w) = values
        .as_ref()
        .map_or((block.y.len(), block.x.len()), |v| (v.len(), v[0].len()));
    if (block.x.len() > 1 || block.y.len() > 1) && (block.x.len() != w || block.y.len() != h) {
        return Err("Размеры выделения и вставляемого диапазона не совпадают".into());
    }
    let old = block.rows[0].cells.len();
    let width = old.max(block.x.start + w);
    let height = block.rows.len().max(physical(block.y.start + h - 1) + 1);
    if width > 64 {
        return Err("Вставка выйдет за пределы 64 столбцов".into());
    }
    let mut text = String::new();
    let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
    for i in 0..height {
        if i > 0 {
            text.push_str(newline)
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
        let y = i.saturating_sub(1);
        if i != 1 && (block.y.start..block.y.start + h).contains(&y) {
            for x in 0..w {
                line.cells[block.x.start + x] = values
                    .as_ref()
                    .map_or("  ", |v| v[y - block.y.start][x].as_str());
            }
        }
        let start = text.len();
        line.write(&mut text);
        if text.len() - start > 8192 {
            return Err("После вставки строка превысит 8192 байта".into());
        }
    }
    let start = block.rows[0].source.start;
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
