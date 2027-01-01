//! Structural information from the same Markdown pass as inline styling.
//! Keep text and token offsets intact for excerpts and non-GPUI clients.
use crate::ReadingLine;
use pulldown_cmark::{Event, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default)]
pub struct ReadingLayout {
    pub quotes: usize,
    /// Number of source blanks sharing a single gap between prose paragraphs.
    pub paragraph_gap_rows: u32,
    /// First title line and first body line in the original note (zero-based).
    pub heading_rows: Option<(u32, u32)>,
    /// Last source row of a joined paragraph, inclusive.
    pub last_source_row: Option<u32>,
    /// Synthetic continuation notice at the reading limit, not a document row.
    pub truncated: bool,
    pub soft_break: bool,
    /// Inline code continues on the next source row. True inserts a space,
    /// false denotes padding removed by the Markdown parser.
    pub code_break: Option<bool>,
    /// An inline link caption continues past this source row.
    pub link_break: bool,
    pub list_depth: usize,
    /// Original visual column of a plain indentation tree member, including leaves.
    pub indent_columns: Option<usize>,
    pub plain_guides: u64,
    pub marker: Option<ListMarker>,
    pub prefix_bytes: usize,
    pub rule: bool,
    /// Exclusive index in the rendered page, including embedded child notes.
    pub fold_end: Option<usize>,
    pub folded: bool,
    /// Number within the owning note instance, independent of any return row.
    pub footnote_start: Option<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListMarker {
    Bullet,
    Number(u64),
}

fn close(rows: &mut [ReadingLine], start: usize, mut end: usize) {
    let line = &rows[start];
    if line.code.is_some()
        || line.table.is_some()
        || line.callout.is_some()
        || line.canvas.is_some()
        || line.pdf.is_some()
        || line.picture.is_some()
        || line.base.is_some()
        || line.layout.rule
    {
        return;
    }
    while end > start + 1 {
        let r = &rows[end - 1];
        if !r.text.trim().is_empty()
            || r.code.is_some()
            || r.table.is_some()
            || r.task.is_some()
            || r.canvas.is_some()
            || r.pdf.is_some()
            || r.picture.is_some()
            || r.base.is_some()
            || r.callout.is_some()
            || r.layout.rule
            || r.layout.marker.is_some()
        {
            break;
        }
        end -= 1;
    }
    if end > start + 1 {
        rows[start].layout.fold_end = Some(end);
    }
}

// Each embedded note has its own heading hierarchy.
pub(crate) fn sections(rows: &mut [ReadingLine], first: usize, depth: usize) {
    let mut stack: Vec<usize> = Vec::new();
    for i in first..rows.len() {
        if rows[i].depth != depth
            || !rows[i].heading
            || rows[i].layout.list_depth > 0
            || rows[i].parent_callout.is_some()
        {
            continue;
        }
        while stack
            .last()
            .is_some_and(|&j| rows[j].heading_level >= rows[i].heading_level)
        {
            close(rows, stack.pop().unwrap(), i);
        }
        stack.push(i);
    }
    let end = rows.len();
    for j in stack {
        close(rows, j, end);
    }
}

/// Match against source rows before paragraph joining. Child notes may
/// interleave with these lines, so only index rows at the current depth.
pub(crate) fn plain_indents(
    rows: &mut [ReadingLine],
    first: usize,
    depth: usize,
    indents: &[crate::IndentRow],
) {
    if indents.is_empty() {
        return;
    }
    let indices = (first..rows.len())
        .filter(|&i| rows[i].depth == depth)
        .collect::<Vec<_>>();
    for (pos, &i) in indices.iter().enumerate() {
        let row = rows[i].source_row as usize;
        let Ok(at) = indents.binary_search_by_key(&row, |r| r.row) else {
            continue;
        };
        let item = indents[at];
        let line = &mut rows[i];
        if !line.paragraph_text()
            || line.layout.list_depth != 0
            || line.layout.quotes != 0
            || line.task.is_some()
            || line.layout.fold_end.is_some()
        {
            continue;
        }
        let prefix = line.text.len() - line.text.trim_start_matches([' ', '\t']).len();
        if line.spans.iter().any(|(r, _)| r.start < prefix)
            || line.formats.iter().any(|(r, _)| r.start < prefix)
        {
            continue;
        }
        line.layout.indent_columns = Some(item.columns);
        line.layout.plain_guides = item.guides;
        line.layout.prefix_bytes = prefix;
        if item.end > row + 1 {
            let count =
                indices[pos + 1..].partition_point(|&j| (rows[j].source_row as usize) < item.end);
            if count > 0 {
                close(rows, i, indices[pos + count] + 1);
            }
        }
    }
}

enum Kind {
    Soft,
    CodeBreak(bool),
    Quote,
    Item(ListMarker),
    Rule,
}
struct Entry {
    span: Range<usize>,
    kind: Kind,
}

#[derive(Default)]
pub(crate) struct Structure {
    strict: bool,
    lists: Vec<Option<u64>>,
    entries: Vec<Entry>,
}

impl Structure {
    pub(crate) fn strict_line_breaks(&self) -> bool {
        self.strict
    }

    pub(crate) fn new(strict: bool) -> Self {
        Self {
            strict,
            ..Self::default()
        }
    }
    pub(crate) fn code_break(&mut self, at: usize, space: bool) {
        self.entries.push(Entry {
            span: at..at + 1,
            kind: Kind::CodeBreak(space),
        });
    }
    pub(crate) fn observe(&mut self, event: &Event<'_>, span: Range<usize>) {
        let kind = match event {
            Event::Start(Tag::List(start)) => {
                self.lists.push(*start);
                return;
            }
            Event::End(TagEnd::List(_)) => {
                self.lists.pop();
                return;
            }
            Event::Start(Tag::Item) => {
                let marker = if let Some(Some(n)) = self.lists.last_mut() {
                    let marker = ListMarker::Number(*n);
                    *n = n.saturating_add(1);
                    marker
                } else {
                    ListMarker::Bullet
                };
                Kind::Item(marker)
            }
            Event::Start(Tag::BlockQuote(_)) => Kind::Quote,
            Event::SoftBreak if self.strict => Kind::Soft,
            Event::Rule => Kind::Rule,
            _ => return,
        };
        self.entries.push(Entry { span, kind });
    }

    /// Consume item spans in physical row order. Skipped code, front matter
    /// and table rows never require a second Markdown pass for card layout.
    pub(crate) fn card_lists(
        self,
    ) -> impl FnMut(Range<usize>) -> (usize, Option<(ListMarker, usize)>) {
        let mut entries = self.entries.into_iter().peekable();
        let mut ends = Vec::new();
        move |line| {
            while ends.last().is_some_and(|end| *end <= line.start) {
                ends.pop();
            }
            let mut marker = None;
            while let Some(entry) = entries.next_if(|e| e.span.start < line.end) {
                if entry.span.end > line.start
                    && let Kind::Item(kind) = entry.kind
                {
                    ends.push(entry.span.end);
                    if entry.span.start >= line.start {
                        marker = Some((kind, entry.span.end));
                    }
                }
            }
            (ends.len(), marker)
        }
    }

    pub(crate) fn apply(self, text: &str, rows: &mut [ReadingLine], first: usize, depth: usize) {
        if self.entries.is_empty() {
            return;
        }
        let mut entries = self.entries.into_iter().peekable();
        let mut lines = text.split_inclusive('\n').enumerate().peekable();
        let mut items: Vec<(usize, Option<usize>)> = Vec::new();
        let mut quotes = Vec::new();
        for index in first..rows.len() {
            let line = &rows[index];
            if line.depth != depth {
                continue;
            }
            let row = line.source_row as usize;
            while lines.peek().is_some_and(|(n, _)| *n < row) {
                lines.next();
            }
            let Some(&(n, raw)) = lines.peek() else { break };
            if n != row {
                continue;
            } // Footnotes are appended after the body.
            let start = raw.as_ptr() as usize - text.as_ptr() as usize;
            let end = start + raw.len();
            while items.last().is_some_and(|(until, _)| *until <= start) {
                if let Some((_, Some(parent))) = items.pop()
                    && index > parent + 1
                {
                    close(rows, parent, index);
                }
            }
            while quotes.last().is_some_and(|until| *until <= start) {
                quotes.pop();
            }
            let mut style = ReadingLayout {
                paragraph_gap_rows: rows[index].layout.paragraph_gap_rows,
                heading_rows: rows[index].layout.heading_rows,
                link_break: rows[index].layout.link_break,
                truncated: rows[index].layout.truncated,
                ..Default::default()
            };
            while let Some(entry) = entries.next_if(|e| e.span.start < end) {
                if entry.span.end <= start {
                    continue;
                }
                let here = entry.span.start >= start;
                match entry.kind {
                    Kind::Quote => quotes.push(entry.span.end),
                    Kind::Rule => style.rule = here,
                    Kind::Soft => style.soft_break = here,
                    Kind::CodeBreak(space) => style.code_break = here.then_some(space),
                    Kind::Item(marker) => {
                        if here {
                            style.marker = Some(marker)
                        }
                        items.push((entry.span.end, here.then_some(index)));
                    }
                }
            }
            style.quotes = quotes.len();
            style.list_depth = items.len();
            let line = &mut rows[index];
            if line.code.is_none()
                && line.table.is_none()
                && line.callout.is_none()
                && line.task.is_none()
                && !line.heading
                && !style.rule
                && line.picture.is_none()
                && line.base.is_none()
                && line.canvas.is_none()
                && line.pdf.is_none()
            {
                style.prefix_bytes = style.prefix(&line.text);
                if line.spans.iter().any(|(r, _)| r.start < style.prefix_bytes)
                    || line
                        .formats
                        .iter()
                        .any(|(r, _)| r.start < style.prefix_bytes)
                {
                    style.prefix_bytes = 0;
                }
            }
            line.layout = style;
        }
        let end = rows.len();
        for (_, parent) in items {
            if let Some(parent) = parent
                && end > parent + 1
            {
                close(rows, parent, end)
            }
        }
    }
}

// Keep a row for every source blank so navigation, folding and selections
// retain their indices. Never span separate embeds or hidden source lines.
pub(crate) fn paragraph_gaps(rows: &mut [ReadingLine], depth: usize) {
    let prose = |line: &ReadingLine| {
        line.depth == depth
            && line.paragraph_text()
            && line.task.is_none()
            && line.parent_callout.is_none()
            && line.layout.quotes == 0
            && line.layout.list_depth == 0
            && line.layout.indent_columns.is_none()
    };
    let blank = |line: &ReadingLine| line.depth == depth && line.layout.paragraph_gap_rows != 0;
    let mut i = 0;
    while i < rows.len() {
        if !blank(&rows[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < rows.len() && blank(&rows[i]) {
            i += 1;
        }
        let between = start > 0
            && i < rows.len()
            && !rows[start - 1].text.trim().is_empty()
            && !rows[i].text.trim().is_empty()
            && rows[start - 1..=i].iter().all(prose)
            && rows[start - 1..=i]
                .windows(2)
                .all(|pair| pair[0].source_row.checked_add(1) == Some(pair[1].source_row));
        let count = if between { (i - start) as u32 } else { 0 };
        for row in &mut rows[start..i] {
            row.layout.paragraph_gap_rows = count;
        }
    }
}

impl ReadingLayout {
    fn prefix(&self, text: &str) -> usize {
        if self.quotes == 0 && self.list_depth == 0 {
            return 0;
        }
        let mut tail = text.trim_start_matches([' ', '\t']);
        let mut quotes = self.quotes;
        let mut marker = self.marker;
        loop {
            if quotes > 0
                && let Some(rest) = tail.strip_prefix('>')
            {
                quotes -= 1;
                tail = rest.trim_start_matches([' ', '\t']);
                continue;
            }
            let Some(kind) = marker.take() else { break };
            let rest = match kind {
                ListMarker::Bullet => tail.strip_prefix(['-', '+', '*']),
                ListMarker::Number(_) => tail
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .strip_prefix(['.', ')']),
            };
            let Some(rest) = rest.filter(|r| r.is_empty() || r.starts_with([' ', '\t'])) else {
                break;
            };
            tail = rest.trim_start_matches([' ', '\t']);
        }
        text.len() - tail.len()
    }
}

impl ReadingLine {
    pub fn covers_row(&self, row: u32) -> bool {
        self.source_row <= row && row <= self.layout.last_source_row.unwrap_or(self.source_row)
    }

    fn paragraph_text(&self) -> bool {
        !self.heading
            && !self.layout.truncated
            && !self.layout.rule
            && self.layout.footnote_start.is_none()
            && self.table.is_none()
            && self.code.is_none()
            && self.base.is_none()
            && self.callout.is_none()
            && self.canvas.is_none()
            && self.pdf.is_none()
            && self.media.is_none()
            && self.picture.is_none()
            && !self.embed_warning
    }

    fn continues(&self, previous: &Self) -> bool {
        (previous.layout.code_break.is_some()
            || (previous.layout.soft_break && !previous.text.is_empty() && !self.text.is_empty()))
            && self.paragraph_text()
            && previous.paragraph_text()
            && self.task.is_none()
            && self.layout.marker.is_none()
            && self.layout.indent_columns.is_none()
            && previous.layout.indent_columns.is_none()
            && previous
                .layout
                .last_source_row
                .unwrap_or(previous.source_row)
                .checked_add(1)
                == Some(self.source_row)
            && previous.depth == self.depth
            && matches!((&previous.origin,&self.origin), (Some(a),Some(b)) if std::sync::Arc::ptr_eq(a,b))
            && previous.parent_callout == self.parent_callout
            && previous.layout.list_depth == self.layout.list_depth
            && previous.layout.quotes == self.layout.quotes
            && self.layout.fold_end.is_none()
    }
}

/// Join only after every embed has stamped its own origin and the source-based
/// task, footnote and fold indexes have been built. Never rewrite a source note.
pub(crate) fn paragraphs(
    lines: Vec<ReadingLine>,
    mut on_join: impl FnMut(usize, usize, u32),
) -> Vec<ReadingLine> {
    let mut result: Vec<ReadingLine> = Vec::with_capacity(lines.len());
    let mut indices = Vec::with_capacity(lines.len() + 1);
    for line in lines {
        let next = result.len();
        if let Some(prev) = result.last_mut()
            && line.continues(prev)
        {
            let prefix = line.layout.prefix_bytes;
            let body = &line.text[prefix..];
            let code = prev.layout.code_break;
            let skip = if code.is_some() {
                prefix
            } else {
                line.spans
                    .iter()
                    .map(|(r, _)| r.start)
                    .chain(line.formats.iter().map(|(r, _)| r.start))
                    .min()
                    .unwrap_or(line.text.len())
                    .min(line.text.len() - body.trim_start_matches([' ', '\t']).len())
            };
            if skip < line.text.len() || code.is_some() {
                let previous_end = prev.text.len();
                if let Some(space) = code {
                    if space {
                        let at = prev.text.len();
                        prev.text.push(' ');
                        prev.formats.push((at..at + 1, crate::Format::Code));
                    }
                } else if !prev.text.ends_with([' ', '\t']) {
                    prev.text.push(' ');
                }
                let base = prev.text.len();
                on_join(next - 1, base, line.source_row);
                let shift = |r: Range<usize>| (r.start - skip + base)..(r.end - skip + base);
                prev.text.push_str(&line.text[skip..]);
                prev.source_map
                    .extend(line.source_map.into_iter().filter_map(|(r, at)| {
                        if r.end <= skip {
                            return None;
                        }
                        let start = r.start.max(skip);
                        Some((shift(start..r.end), at + (start - r.start)))
                    }));
                let mut next_spans = line.spans.into_iter().peekable();
                // Only join an interrupted caption. Two independent links
                // with identical addresses must keep separate actions.
                if prev.layout.link_break
                    && let Some((left, crate::Inline::Link { from, target })) =
                        prev.spans.last_mut()
                    && let Some((
                        right,
                        crate::Inline::Link {
                            from: other,
                            target: dest,
                        },
                    )) = next_spans.peek()
                    && left.end == previous_end
                    && right.start == skip
                    && from == other
                    && target == dest
                {
                    left.end = base + (right.end - skip);
                    next_spans.next();
                }
                prev.spans.extend(next_spans.map(|(r, a)| (shift(r), a)));
                prev.layout.link_break = line.layout.link_break;
                prev.formats
                    .extend(line.formats.into_iter().map(|(r, f)| (shift(r), f)));
                prev.layout.last_source_row = Some(line.source_row);
                prev.layout.soft_break = line.layout.soft_break;
                prev.layout.code_break = line.layout.code_break;
                indices.push(result.len() - 1);
                continue;
            }
        }
        indices.push(result.len());
        result.push(line);
    }
    indices.push(result.len());
    for (i, line) in result.iter_mut().enumerate() {
        line.parent_callout = line.parent_callout.map(|p| indices[p]);
        line.layout.fold_end = line
            .layout
            .fold_end
            .map(|end| indices[end])
            .filter(|end| *end > i + 1);
    }
    result
}
