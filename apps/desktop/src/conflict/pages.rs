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

pub(super) struct Anchor {
    pub(super) page: usize,
    pub(super) fragment: usize,
    child: usize,
}

/// One stop per block, even when a long line or a deletion spans several pages.
pub(super) fn block_anchors(
    diff: &Comparison,
    pages: &[Start],
    cancelled: impl Fn() -> bool,
) -> Option<Vec<Anchor>> {
    let mut anchors = Vec::new();
    for page in 0..pages.len() {
        if cancelled() {
            return None;
        }
        let mut last = None;
        let mut headers = 0;
        for (fragment, (line, _, _)) in fragments(diff, pages, page).enumerate() {
            if let Some(i) = line.block
                && last != Some(i)
            {
                if i == anchors.len() {
                    anchors.push(Anchor {
                        page,
                        fragment,
                        child: fragment + headers,
                    });
                }
                headers += 1;
                last = Some(i);
            }
        }
    }
    Some(anchors)
}

impl Snapshot {
    /// A continuation page repeats the header of a split block as its first child.
    pub(super) fn block_position(&self, page: usize, index: usize) -> Option<(usize, usize)> {
        let mut headers = 0;
        let mut last = None;
        for (offset, (line, _, _)) in fragments(&self.diff, &self.pages, page).enumerate() {
            if let Some(i) = line.block
                && last != Some(i)
            {
                if i == index {
                    return Some((offset, offset + headers));
                }
                last = Some(i);
                headers += 1;
            }
        }
        None
    }
}

impl Review {
    pub(super) fn jump_block(&mut self, forward: bool, pending_only: bool) {
        if self.preview.is_some() || self.preparing || self.picker.is_some() {
            return;
        }
        let Some(data) = &self.data else { return };
        let anchors = &data.anchors;
        let n = anchors.len();
        if n == 0 {
            return;
        }
        let start = match self.selected_block {
            Some(i) if forward => i + 1,
            Some(i) => i,
            None if forward => anchors.partition_point(|a| a.page < self.page),
            None => anchors.partition_point(|a| a.page <= self.page),
        };
        let Some(index) = (0..n)
            .map(|step| {
                if forward {
                    (start + step) % n
                } else {
                    (start + n - 1 - step) % n
                }
            })
            .find(|&i| !pending_only || data.diff.pending(i))
        else {
            return;
        };
        let anchor = &anchors[index];
        self.page = anchor.page;
        self.selected_block = Some(index);
        self.comparison_scroll = ScrollHandle::new();
        self.comparison_scroll.scroll_to_top_of_item(anchor.child);
    }
}
