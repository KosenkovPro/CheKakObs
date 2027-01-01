use crate::{Inline, ReadingLine, markup, properties};
pub use pulldown_cmark::Alignment as ColumnAlignment;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::{ops::Range, sync::Arc};

#[derive(Debug)]
pub struct MarkdownRow {
    pub row: usize,
    pub header: usize,
    pub(crate) incomplete: bool,
    pub line_start: usize,
    pub quote_depth: usize,
    /// Shared gutter in source columns. Only the heading can carry a marker.
    pub list_columns: usize,
    list_marker: Option<Box<str>>,
    /// Editable syntax only. Inter-row gaps retain quote markers.
    pub source: Range<usize>,
    pub cells: Vec<Range<usize>>,
    pub align: Arc<[ColumnAlignment]>,
}
impl MarkdownRow {
    pub fn display_marker(&self) -> Option<&str> {
        match self.list_marker.as_deref() {
            Some("-" | "+" | "*") => Some("•"),
            marker => marker,
        }
    }

    /// Only complete tables can be edited. A truncated prefix is read-only.
    pub fn complete(&self) -> bool {
        !self.incomplete
    }

    pub fn contains_span(&self, span: &Range<usize>) -> bool {
        !self.divider()
            && self
                .cells
                .iter()
                .any(|cell| cell.start <= span.start && span.end <= cell.end)
    }
    pub fn divider(&self) -> bool {
        self.row == self.header + 1
    }
}

pub struct ReadingRow {
    pub raw: Arc<str>,
    pub original: MarkdownRow,
    pub cells: Vec<Range<usize>>,
}

fn cells(line: &str, start: usize) -> Vec<Range<usize>> {
    let mut result = Vec::new();
    let mut left = 0;
    let mut escaped = false;
    for (i, b) in line.bytes().enumerate() {
        if b == b'|' && !escaped {
            if left != 0 || !line[..i].trim().is_empty() {
                result.push(start + left..start + i)
            }
            left = i + 1;
        }
        escaped = b == b'\\' && !escaped;
    }
    if !line[left..].trim().is_empty() {
        result.push(start + left..start + line.len())
    }
    result
}

// Only consume the containers identified by the parser. Lazy continuations
// cannot serve as safe templates for inserting new rows.
fn quoted_content(mut line: &str, depth: usize) -> Option<&str> {
    for _ in 0..depth {
        let marker = line.trim_start_matches(' ');
        if line.len() - marker.len() > 3 {
            return None;
        }
        line = marker.strip_prefix('>')?;
        line = line.strip_prefix(' ').unwrap_or(line);
    }
    Some(line)
}

// Start at the parser's header offset. Following rows have indentation
// instead of list markers. Keep that indentation outside the editable cells.
fn list_content(line: &str, quotes: usize) -> Option<&str> {
    let mut rest = line;
    for _ in 0..quotes {
        rest = rest.trim_start_matches([' ', '\t']).strip_prefix('>')?;
    }
    rest = rest.trim_start_matches([' ', '\t']);
    (rest.len() < line.len()).then_some(rest)
}

fn prefix_columns(prefix: &str) -> usize {
    prefix
        .bytes()
        .fold(0, |col, b| col + if b == b'\t' { 4 - col % 4 } else { 1 })
}

/// Absolute UTF-8 positions in the original document. Never synthesize missing
/// cells or discard surplus text when a permissive GFM parser accepts a row.
pub fn markdown_rows(source: &str) -> Vec<MarkdownRow> {
    let body = if let Some(rest) = source.strip_prefix("---\r\n") {
        let mut lines = rest.split_inclusive('\n');
        let Some(end) =
            lines.find(|line| matches!(line.trim_end_matches(['\n', '\r']), "---" | "..."))
        else {
            return vec![];
        };
        &source[end.as_ptr() as usize - source.as_ptr() as usize + end.len()..]
    } else {
        properties::body(source)
    };
    if !body.contains('|') || (source.starts_with("---\n") && source.len() == body.len()) {
        return vec![];
    }
    let offset = source.len() - body.len();
    let mut result = Vec::new();
    let mut row = 0;
    let mut pos = 0;
    let mut depth = 0;
    let mut quotes = 0;
    let mut items = 0;
    for (event, span) in Parser::new_ext(body, Options::ENABLE_TABLES).into_offset_iter() {
        let align = match event {
            Event::Start(tag) => {
                depth += 1;
                match &tag {
                    Tag::BlockQuote(_) => quotes += 1,
                    Tag::Item => items += 1,
                    _ => {}
                }
                let Tag::Table(align) = tag else { continue };
                if depth != quotes + items * 2 + 1 || !(1..=64).contains(&align.len()) {
                    continue;
                }
                Arc::<[ColumnAlignment]>::from(align)
            }
            Event::End(tag) => {
                match tag {
                    pulldown_cmark::TagEnd::BlockQuote(_) => quotes -= 1,
                    pulldown_cmark::TagEnd::Item => items -= 1,
                    _ => {}
                }
                depth -= 1;
                continue;
            }
            _ => continue,
        };
        let begin = offset + span.start;
        row += source[pos..begin].bytes().filter(|b| *b == b'\n').count();
        pos = begin;
        let first = result.len();
        let first_byte = if quotes == 0 && items == 0 {
            begin
        } else {
            source[..begin].rfind('\n').map_or(0, |i| i + 1)
        };
        let mut list_columns = 0;
        let mut list_marker = None;
        if items > 0 {
            let prefix = &source[first_byte..begin];
            // The checkbox belongs to the task. Do not let a column edit
            // turn it into ordinary cell contents or move it to another cell.
            let heading = source[first_byte..offset + span.end]
                .lines()
                .next()
                .unwrap_or_default();
            if prefix.is_empty()
                || crate::reading::checkbox(heading).is_some()
                || prefix.bytes().filter(|&b| b == b'>').count() != quotes
                || !prefix.bytes().all(|b| {
                    matches!(
                        b,
                        b' ' | b'\t' | b'>' | b'-' | b'+' | b'*' | b'0'..=b'9' | b'.' | b')'
                    )
                })
            {
                continue;
            }
            let marker = prefix.replace('>', " ");
            let marker = marker.trim();
            if !marker.is_empty() {
                list_marker = Some(marker.into());
            }
        }
        let lines = source[first_byte..offset + span.end].lines();
        let count = lines.clone().count();
        for (i, line) in lines.enumerate() {
            let line_start = line.as_ptr() as usize - source.as_ptr() as usize;
            let content = if items == 0 {
                quoted_content(line, quotes)
            } else if i == 0 {
                line.get(begin - first_byte..)
            } else {
                list_content(line, quotes)
            };
            let Some(line) = content else { break };
            let start = line.as_ptr() as usize - source.as_ptr() as usize;
            if items > 0 {
                list_columns = list_columns.max(prefix_columns(&source[line_start..start]));
            }
            if line.len() > 8192 {
                break;
            }
            let cells = cells(line, start);
            if cells.len() != align.len() || (i >= 2 && !line.contains('|')) {
                break;
            }
            result.push(MarkdownRow {
                line_start,
                quote_depth: quotes,
                list_columns: 0,
                list_marker: list_marker.take(),
                row: row + i,
                header: row,
                incomplete: false,
                source: start..start + line.len(),
                cells,
                align: align.clone(),
            });
        }
        if items > 0 {
            for line in &mut result[first..] {
                line.list_columns = list_columns;
            }
        }
        if result.len() - first < 2 {
            result.truncate(first)
        } else if result.len() - first != count {
            result[first].incomplete = true;
        }
    }
    result
}

pub fn table_spans(
    src: &str,
    spans: &mut Vec<(Range<usize>, crate::LiveStyle)>,
) -> Vec<MarkdownRow> {
    use crate::LiveStyle;
    let rows = markdown_rows(src);
    if rows.is_empty() {
        return rows;
    }
    let mut extra = Vec::new();
    for row in &rows {
        let first = spans.partition_point(|(range, _)| range.start < row.source.start);
        for (_, style) in spans[first..]
            .iter_mut()
            .take_while(|(r, _)| r.start < row.source.end)
        {
            if let LiveStyle::Link(target) = style
                && target.contains("\\|")
            {
                *target = target.replace("\\|", "|");
            }
        }
        if row.row == row.header {
            extra.push((row.source.clone(), LiveStyle::TableHeader));
        }
        let mut escape = false;
        for (i, b) in src[row.source.clone()].bytes().enumerate() {
            let at = row.source.start + i;
            if b == b'|' {
                if escape {
                    extra.push((at - 1..at, LiveStyle::Marker))
                } else {
                    extra.push((at..at + 1, LiveStyle::TableRule('│')))
                }
            } else if row.divider() && b == b'-' {
                extra.push((at..at + 1, LiveStyle::TableRule('─')));
            }
            escape = b == b'\\' && !escape;
        }
    }
    spans.extend(extra);
    spans.sort_by_key(|(r, _)| r.start);
    rows
}

pub fn cell_content(src: &str, r: Range<usize>) -> Option<Range<usize>> {
    let raw = src.get(r.clone())?;
    if raw.trim().is_empty() {
        let mid = r.start + raw.len().min(1);
        let at = if src.is_char_boundary(mid) {
            mid
        } else {
            r.start
        };
        return Some(at..at);
    }
    Some(r.end - raw.trim_start().len()..r.start + raw.trim_end().len())
}

pub fn adjacent_cell(
    src: &str,
    rows: &[MarkdownRow],
    selection: Range<usize>,
    back: bool,
) -> Option<Range<usize>> {
    cell_content(src, adjacent_cell_range(rows, selection, back)?)
}

/// Raw cell offsets for editors that only materialize the destination slice.
pub fn adjacent_cell_range(
    rows: &[MarkdownRow],
    selection: Range<usize>,
    back: bool,
) -> Option<Range<usize>> {
    let i = rows.partition_point(|r| r.source.end < selection.start);
    let row = rows.get(i)?;
    if row.divider() || selection.start < row.source.start || selection.end > row.source.end {
        return None;
    }
    let j = row
        .cells
        .iter()
        .position(|c| selection.start >= c.start && selection.end <= c.end)?;
    let target = if back && j > 0 {
        row.cells[j - 1].clone()
    } else if !back && j + 1 < row.cells.len() {
        row.cells[j + 1].clone()
    } else {
        let next = if back {
            rows[..i].iter().rev().find(|r| !r.divider())
        } else {
            rows[i + 1..].iter().find(|r| !r.divider())
        }?;
        if next.header != row.header {
            return None;
        }
        if back {
            next.cells.last()?.clone()
        } else {
            next.cells.first()?.clone()
        }
    };
    Some(target)
}

/// Raw source and destination cells for vertical navigation. The editor
/// checks trimmed source bounds without materializing the full document.
pub fn vertical_cell_ranges(
    rows: &[MarkdownRow],
    selection: Range<usize>,
    up: bool,
) -> Option<(Range<usize>, Range<usize>)> {
    let i = rows.partition_point(|r| r.source.end < selection.start);
    let row = rows.get(i)?;
    if selection.start > selection.end || row.divider() || !row.complete() {
        return None;
    }
    let column = row
        .cells
        .iter()
        .position(|c| c.start <= selection.start && selection.end <= c.end)?;
    let first = rows.partition_point(|r| r.header < row.header);
    if !rows.get(first)?.complete() {
        return None;
    }
    let next = if up {
        rows[first..i].iter().rev().find(|r| !r.divider())?
    } else {
        rows[i + 1..].iter().find(|r| !r.divider())?
    };
    if next.header != row.header || !next.complete() {
        return None;
    }
    Some((row.cells[column].clone(), next.cells.get(column)?.clone()))
}

pub(crate) fn render(
    src: &str,
    row: MarkdownRow,
    depth: usize,
    mut tokens: Vec<(Range<usize>, String, Inline)>,
) -> ReadingLine {
    let mut line = ReadingLine {
        source_row: row.row as u32,
        depth,
        ..Default::default()
    };
    let mut cells = Vec::new();
    tokens.sort_by_key(|t| t.0.start);
    let mut tokens = tokens.into_iter().peekable();
    for cell in &row.cells {
        if !cells.is_empty() {
            line.text.push_str(" │ ")
        }
        let r = cell_content(src, cell.clone()).unwrap();
        let mut actions = vec![];
        while let Some((span, label, mut action)) = tokens.next_if(|t| t.0.start < r.end) {
            if span.start < r.start || span.end > r.end {
                continue;
            }
            if let Inline::Link { target, .. } = &mut action {
                *target = target.replace("\\|", "|")
            }
            actions.push((span, label.replace("\\|", "|"), action));
        }
        let raw = &src[r.clone()];
        let out = markup::Markup::parse(raw, r.start).render_cell(raw, r.start, actions);
        let base = line.text.len();
        line.text.push_str(&out.text);
        let shift = |r: Range<usize>| base + r.start..base + r.end;
        line.source_map
            .extend(out.source_map.into_iter().map(|(r, at)| (shift(r), at)));
        line.spans
            .extend(out.spans.into_iter().map(|(r, a)| (shift(r), a)));
        line.formats
            .extend(out.formats.into_iter().map(|(r, f)| (shift(r), f)));
        cells.push(base..line.text.len());
    }
    line.table = Some(ReadingRow {
        raw: Arc::from(&src[row.source.clone()]),
        original: row,
        cells,
    });
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    const SRC: &str = "---\nx: y\n---\nЖ 🌱\n\n| Имя | Счёт | Где |\n| :--- | ---: | :---: |\n| **ёж** | 42 | [[Цель\\|сюда]] |\n| а\\|б |  | [там](B.md) |\n\n~~~\n| Нет |\n| --- |\n~~~";
    #[test]
    fn vertical_table_navigation_keeps_column_and_skips_divider() {
        let rows = markdown_rows(SRC);
        let step = |at, up| {
            let (_, target) = vertical_cell_ranges(&rows, at, up)?;
            cell_content(SRC, target)
        };
        let header = cell_content(SRC, rows[0].cells[1].clone()).unwrap();
        let body = step(header.clone(), false).unwrap();
        assert_eq!(&SRC[body.clone()], "42");
        assert_eq!(step(body.clone(), true), Some(header.clone()));
        let empty = step(body.clone(), false).unwrap();
        assert!(empty.is_empty());
        assert_eq!(step(empty.clone(), true), Some(body));
        assert!(step(header, true).is_none());
        assert!(step(empty, false).is_none());
        assert!(step(rows[1].cells[0].clone(), false).is_none());
    }

    #[test]
    fn vertical_table_navigation_never_crosses_tables_or_columns() {
        let src = "| a | b |\r\n|---|---|\r\n| x | y |\r\n\r\n| c | d |\r\n|---|---|\r\n| z | w |";
        let rows = markdown_rows(src);
        assert!(vertical_cell_ranges(&rows, rows[2].cells[0].clone(), false).is_none());
        assert!(vertical_cell_ranges(&rows, rows[3].cells[1].clone(), true).is_none());
        let span = rows[0].cells[0].start..rows[0].cells[1].end;
        assert!(vertical_cell_ranges(&rows, span, false).is_none());
    }

    #[test]
    fn markdown_table_cells_keep_offsets_alignment_and_empty_fields() {
        let rows = markdown_rows(SRC);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].row, 5);
        assert_eq!(
            &*rows[0].align,
            &[
                ColumnAlignment::Left,
                ColumnAlignment::Right,
                ColumnAlignment::Center
            ]
        );
        let at = SRC.find("Где").unwrap();
        let next = adjacent_cell(SRC, &rows, at..at, false).unwrap();
        assert_eq!(&SRC[next.clone()], "**ёж**");
        assert_eq!(&SRC[adjacent_cell(SRC, &rows, next, true).unwrap()], "Где");
        let p = SRC.find("а\\|б").unwrap();
        let blank = adjacent_cell(SRC, &rows, p..p, false).unwrap();
        assert!(blank.is_empty());
        assert_eq!(
            &SRC[adjacent_cell(SRC, &rows, blank, false).unwrap()],
            "[там](B.md)"
        );
        assert!(markdown_rows("a|b\n--|--\nx|y|z").iter().all(|r| r.row < 2));
        let quoted = "> | a | b |\n> | - | - |";
        let rows = markdown_rows(quoted);
        assert_eq!(rows.len(), 2);
        assert_eq!(&quoted[rows[0].cells[0].clone()], " a ");
        assert_eq!(rows[1].quote_depth, 1);
        assert_eq!(&quoted[rows[1].line_start..rows[1].source.start], "> ");
    }
    #[test]
    fn markdown_table_limits_and_code_escape() {
        assert!(markdown_rows(&format!("| a | b |\n| {} | - |", "-".repeat(8192))).is_empty());
        assert!(markdown_rows(&format!("{}\n{}", "a|".repeat(65), "---|".repeat(65))).is_empty());
        let src = r"текст \| и `код\|пример`";
        let output = markup::Markup::parse(src, 0).render_cell(src, 0, vec![]);
        assert_eq!(output.text, "текст | и код|пример");
    }
    #[test]
    fn markdown_table_image_sizes_and_formula_keep_source_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let raw = r"| Фото | Значок | Формула |
| :--- | :----: | ------: |
| ![[Круг.svg\|24]] | ![Подпись\|32x20](Круг.svg) | $x^2$ |";
        std::fs::write(dir.path().join("A.md"), raw).unwrap();
        std::fs::write(dir.path().join("Круг.svg"), "<svg/>").unwrap();
        let v = crate::Vault::open(dir.path()).unwrap();
        let page = v.reading("A.md").unwrap();
        let row = page.iter().find(|r| r.source_row == 2).unwrap();
        let table = row.table.as_ref().unwrap();
        assert_eq!(table.cells.len(), 3);
        assert_eq!(row.spans.len(), 3, "{}", row.text);
        for (i, (r, span)) in row.spans.iter().enumerate() {
            assert_eq!(r, &table.cells[i]);
            match span {
                Inline::Picture(p) => {
                    assert_eq!(p.path, "Круг.svg");
                    assert_eq!(p.size, Some([(24, None), (32, Some(20))][i]));
                }
                Inline::Formula(f) => assert_eq!((i, f.source.as_ref()), (2, "x^2")),
                _ => panic!("unexpected cell"),
            }
        }
        let mut spans = crate::live_spans(raw);
        let rows = table_spans(raw, &mut spans);
        let embeds = crate::live_embeds(raw, &spans);
        assert_eq!(embeds.len(), 2);
        for (_, r) in embeds {
            assert!(rows[2].contains_span(&r));
            assert_eq!(
                v.picture_at("A.md", &raw[r.clone()], &r, Some(&rows[2]))
                    .unwrap()
                    .unwrap()
                    .path,
                "Круг.svg"
            );
        }
        assert!(!rows[2].contains_span(&rows[2].source));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("A.md")).unwrap(),
            raw
        );
    }
    #[test]
    fn markdown_table_reading_preserves_format_and_wiki_alias() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("A.md"), SRC).unwrap();
        let v = crate::Vault::open(dir.path()).unwrap();
        let rows = v.reading("A.md").unwrap();
        let grid = rows
            .iter()
            .filter(|l| l.table.is_some())
            .collect::<Vec<_>>();
        assert_eq!(grid.len(), 3);
        assert_eq!(grid[1].source_row, 7);
        assert_eq!(grid[1].text, "ёж │ 42 │ сюда");
        assert_eq!(grid[1].formats, [(0.."ёж".len(), crate::Format::Strong)]);
        let (r, link) = &grid[1].spans[0];
        assert_eq!(&grid[1].text[r.clone()], "сюда");
        assert!(matches!(link,Inline::Link{target,..} if target=="Цель|сюда"));
        assert_eq!(grid[2].text, "а|б │  │ там");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("A.md")).unwrap(),
            SRC
        );
    }
}
