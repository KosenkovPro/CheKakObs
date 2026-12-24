//! Structural information from the same Markdown pass as inline styling.
//! Keep text and token offsets intact for excerpts and non-GPUI clients.
use crate::ReadingLine;
use pulldown_cmark::{Event, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default)]
pub struct ReadingLayout {
    pub quotes: usize,
    pub list_depth: usize,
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

enum Kind {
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
    lists: Vec<Option<u64>>,
    entries: Vec<Entry>,
}

impl Structure {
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
            Event::Rule => Kind::Rule,
            _ => return,
        };
        self.entries.push(Entry { span, kind });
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
            let mut style = ReadingLayout::default();
            while let Some(entry) = entries.next_if(|e| e.span.start < end) {
                if entry.span.end <= start {
                    continue;
                }
                let here = entry.span.start >= start;
                match entry.kind {
                    Kind::Quote => quotes.push(entry.span.end),
                    Kind::Rule => style.rule = here,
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
