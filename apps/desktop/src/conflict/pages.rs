use super::*;

// Index only the first fragment of each page. The full text uses absolute
// byte offsets; comparison rows each have their own string.
#[derive(Clone, Copy, Default)]
pub(super) struct Start {
    row: usize,
    pub(super) byte: usize,
    continued: bool,
}
const PAGE_BYTES: usize = 32768;

pub(super) fn page_starts<'a>(lines: impl Iterator<Item = &'a str>, absolute: bool) -> Vec<Start> {
    index_pages(lines, absolute, || false).expect("uninterrupted page index")
}

pub(super) fn index_pages<'a>(
    lines: impl Iterator<Item = &'a str>,
    absolute: bool,
    cancelled: impl Fn() -> bool,
) -> Option<Vec<Start>> {
    let mut starts = vec![Start::default()];
    let (mut bytes, mut rows, mut base) = (0, 0, 0);
    for (row, line) in lines.enumerate() {
        let mut offset = 0;
        loop {
            let remaining = &line[offset..];
            // Keep normal lines together. Split very long lines at UTF-8 boundaries.
            if rows >= PAGE || (rows > 0 && bytes + remaining.len() > PAGE_BYTES) {
                if cancelled() {
                    return None;
                }
                starts.push(Start {
                    row,
                    byte: base + offset,
                    continued: offset != 0,
                });
                bytes = 0;
                rows = 0;
            }
            let take = remaining.floor_char_boundary(remaining.len().min(PAGE_BYTES));
            offset += take;
            rows += 1;
            bytes += take;
            if offset == line.len() {
                break;
            }
        }
        if absolute {
            base += line.len();
        }
    }
    Some(starts)
}

pub(super) fn text_page(
    mut rows: Stateful<Div>,
    text: &str,
    starts: &[Start],
    page: usize,
) -> Stateful<Div> {
    let start = starts[page];
    let end = starts.get(page + 1).map_or(text.len(), |p| p.byte);
    for (i, line) in text[start.byte..end].split_inclusive('\n').enumerate() {
        let prefix = if i == 0 && start.continued {
            "↳ "
        } else {
            ""
        };
        let suffix = if line.ends_with('\n') {
            ""
        } else if end < text.len() {
            " ↪"
        } else {
            "  ⟨нет перевода строки⟩"
        };
        let line = line.strip_suffix('\n').unwrap_or(line);
        rows = rows.child(
            div()
                .whitespace_nowrap()
                .child(format!("{:>5}  {prefix}{line}{suffix}", start.row + i + 1)),
        );
    }
    rows
}

pub(super) fn fragments<'a>(
    diff: &'a Comparison,
    pages: &[Start],
    page: usize,
) -> impl Iterator<Item = (&'a vault::comparison::Line, usize, usize)> {
    let start = pages[page];
    let end = pages.get(page + 1).copied();
    let limit = end.map_or(diff.lines.len(), |p| p.row + usize::from(p.continued));
    (start.row..limit).map(move |i| {
        let line = &diff.lines[i];
        let from = if i == start.row { start.byte } else { 0 };
        let to = end
            .filter(|p| p.row == i)
            .map_or(line.text.len(), |p| p.byte);
        (line, from, to)
    })
}
