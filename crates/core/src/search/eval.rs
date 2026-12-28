use super::{
    Hit,
    parser::{Expr, Scope},
};
use crate::{outline, properties, reading, tags};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Found {
    pub count: usize,
    pub(super) path_matches: Vec<Range<usize>>,
    pub(super) marks: Vec<Range<usize>>,
}
impl Found {
    fn mark(&mut self, span: Range<usize>, page: usize) {
        self.count += 1;
        if self.marks.len() < page {
            self.marks.push(span)
        }
    }
    fn add(&mut self, other: Self, page: usize) {
        self.count += other.count;
        if !other.path_matches.is_empty() {
            self.path_matches.extend(other.path_matches);
            self.merge_path_matches();
        }
        if !other.marks.is_empty() {
            let ordered = self
                .marks
                .last()
                .is_none_or(|a| a.start < other.marks[0].start);
            self.marks.extend(other.marks);
            if !ordered {
                self.marks.sort_unstable_by_key(|r| (r.start, r.end));
                self.marks.dedup();
            }
            self.marks.truncate(page)
        }
    }
    fn merge_path_matches(&mut self) {
        self.path_matches.sort_unstable_by_key(|r| (r.start, r.end));
        self.path_matches.dedup_by(|next, prev| {
            if next.start > prev.end {
                return false;
            }
            prev.end = prev.end.max(next.end);
            true
        });
    }

    pub fn lines(&self, text: &str, extended: bool) -> Vec<Hit> {
        if self.marks.is_empty() {
            return vec![];
        }
        let revision = blake3::hash(text.as_bytes());
        self.marks
            .iter()
            .map(|r| {
                let prefix = &text[..r.start];
                let line = if extended {
                    prefix
                        .rmatch_indices('\n')
                        .nth(1)
                        .map_or(prefix, |(i, _)| &prefix[i + 1..])
                } else {
                    prefix.rsplit('\n').next().unwrap_or("")
                };
                let start = line
                    .char_indices()
                    .rev()
                    .nth(if extended { 119 } else { 13 })
                    .map_or(0, |(i, _)| i);
                let matched = &text[r.clone()];
                Hit {
                    line_offset: 0,
                    span: r.clone(),
                    revision,
                    canvas_raw_span: None,
                    canvas: None,
                    row: prefix.bytes().filter(|&b| b == b'\n').count() as u32,
                    before: line[start..].into(),
                    matched: matched
                        .split('\n')
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(80)
                        .collect(),
                    after: if matched.contains('\n') {
                        String::new()
                    } else if extended {
                        text[r.end..]
                            .split('\n')
                            .take(2)
                            .collect::<Vec<_>>()
                            .join("\n")
                            .chars()
                            .take(180)
                            .collect()
                    } else {
                        text[r.end..]
                            .split('\n')
                            .next()
                            .unwrap_or("")
                            .chars()
                            .take(48)
                            .collect()
                    },
                }
            })
            .collect()
    }
}

impl Expr {
    // Compare the predicate on the key alone. The field value is unchanged,
    // but no assumption can be made about the other clauses of the query.
    pub(super) fn affected_by_rename(&self, names: &[&str], target: &str) -> bool {
        match self {
            Self::All(items) | Self::Any(items) => {
                items.iter().any(|e| e.affected_by_rename(names, target))
            }
            Self::Not(e) => e.affected_by_rename(names, target),
            Self::In(Scope::Tag, _) => {
                let tag =
                    |key: &str| key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag");
                names.iter().any(|name| tag(name) != tag(target))
            }
            Self::In(_, e) => e.affected_by_rename(names, target),
            Self::Field(key, _) => {
                let after = key.scalar(Some(target), false);
                names
                    .iter()
                    .any(|old| key.scalar(Some(old), false) != after)
            }
            _ => false,
        }
    }

    fn scalar(&self, val: Option<&str>, tag: bool) -> bool {
        match self {
            Self::All(v) => v.iter().all(|e| e.scalar(val, tag)),
            Self::Any(v) => v.iter().any(|e| e.scalar(val, tag)),
            Self::Not(e) => !e.scalar(val, tag),
            Self::Pattern {
                literal: Some(lit), ..
            } if tag => val.is_some_and(|v| {
                tags::matches(
                    &v.to_lowercase(),
                    &lit.trim_start_matches('#').to_lowercase(),
                )
            }),
            Self::Pattern { re, .. } => val.is_some_and(|v| re.is_match(v)),
            Self::Null => val.is_none(),
            Self::Compare(op, n) => val
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .is_some_and(|v| match *op {
                    ">" => v > *n,
                    "<" => v < *n,
                    ">=" => v >= *n,
                    _ => v <= *n,
                }),
            _ => false,
        }
    }
    // Called only for a successful scalar predicate. A failed alternative
    // must not paint its partially matched clauses in another branch's result.
    fn highlight_path(&self, value: &str, base: usize, ranges: &mut Vec<Range<usize>>) {
        match self {
            Self::All(items) => {
                for item in items {
                    item.highlight_path(value, base, ranges);
                }
            }
            Self::Any(items) => {
                for item in items.iter().filter(|item| item.scalar(Some(value), false)) {
                    item.highlight_path(value, base, ranges);
                }
            }
            Self::Pattern { re, .. } => {
                ranges.extend(
                    re.find_iter(value)
                        .filter(|m| !m.is_empty())
                        .map(|m| base + m.start()..base + m.end()),
                );
            }
            // Negative conditions and comparisons supply no literal text.
            _ => {}
        }
    }

    /// Return None only when this query still needs the file contents.
    pub(crate) fn graph_needs_tags(&self) -> bool {
        match self {
            Self::In(Scope::Tag, _) => true,
            Self::Not(child) => child.graph_needs_tags(),
            Self::All(items) | Self::Any(items) => items.iter().any(Self::graph_needs_tags),
            _ => false,
        }
    }

    pub(crate) fn graph_match(&self, path: &str, tags: &[&str]) -> Option<bool> {
        match self {
            Self::In(Scope::Tag, e) => Some(
                tags.iter()
                    .any(|tag| e.scalar(Some(tag.trim_start_matches('#')), true)),
            ),
            Self::Not(e) => e.graph_match(path, tags).map(|v| !v),
            Self::All(items) | Self::Any(items) => {
                let stop = matches!(self, Self::Any(_));
                let mut known = true;
                for child in items {
                    match child.graph_match(path, tags) {
                        Some(value) if value == stop => return Some(stop),
                        None => known = false,
                        _ => {}
                    }
                }
                known.then_some(!stop)
            }
            _ => self.possible(path),
        }
    }

    // A definite negative from path predicates avoids opening the note.
    pub fn possible(&self, path: &str) -> Option<bool> {
        match self {
            Self::In(Scope::Path, e) => Some(e.scalar(Some(path), false)),
            Self::In(Scope::File, e) => Some(e.scalar(path.rsplit('/').next(), false)),
            Self::Not(e) => e.possible(path).map(|r| !r),
            Self::All(v) | Self::Any(v) => {
                let stop = matches!(self, Self::Any(_));
                let mut known = true;
                for child in v {
                    match child.possible(path) {
                        Some(value) if value == stop => return Some(stop),
                        None => known = false,
                        _ => {}
                    }
                }
                known.then_some(!stop)
            }
            _ => None,
        }
    }
    pub fn evaluate(&self, path: &str, text: &str, base: usize, page: bool) -> Option<Found> {
        self.collect_hits(path, text, base, if page { 8 } else { 0 })
    }
    pub fn collect_hits(&self, path: &str, text: &str, base: usize, page: usize) -> Option<Found> {
        let mut out = Found::default();
        match self {
            Self::All(items) => {
                for item in items {
                    out.add(item.collect_hits(path, text, base, page)?, page)
                }
                return Some(out);
            }
            Self::Any(items) => {
                let mut hit = false;
                for item in items {
                    if let Some(result) = item.collect_hits(path, text, base, page) {
                        out.add(result, page);
                        hit = true;
                    }
                }
                return hit.then_some(out);
            }
            Self::Not(item) => {
                return item
                    .collect_hits(path, text, base, 0)
                    .is_none()
                    .then_some(out);
            }
            Self::Wiki {
                target,
                embed,
                case,
            } => {
                if !text.contains("[[") {
                    return None;
                }
                let address = crate::references::address(target);
                let caption = target.split_once('|').map(|(_, label)| label);
                let same =
                    |a: &str, b: &str| a == b || (!case && a.to_lowercase() == b.to_lowercase());
                for (span, _, raw) in crate::defined_links::occurrences(text) {
                    if !text[span.clone()].starts_with("[[") {
                        continue;
                    }
                    let image = text[..span.start].strip_suffix('!').is_some_and(|s| {
                        s.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 0
                    });
                    if *embed && !image {
                        continue;
                    }
                    let actual = if address.contains('#') {
                        crate::references::address(raw)
                    } else {
                        crate::references::path_part(raw)
                    };
                    if !same(address, actual) {
                        continue;
                    }
                    if let Some(label) = caption
                        && !raw
                            .split_once('|')
                            .is_some_and(|(_, s)| same(label, &crate::references::logical(s)))
                    {
                        continue;
                    }
                    out.mark(
                        base + span.start - usize::from(image)..base + span.end,
                        page,
                    );
                }
            }
            Self::Pattern { re, .. } => {
                for m in re.find_iter(text) {
                    out.mark(base + m.start()..base + m.end(), page);
                }
            }
            Self::In(scope, e) => match scope {
                Scope::Path | Scope::File => {
                    if self.possible(path)? {
                        out.count = 1;
                        if page != 0 {
                            let name = match scope {
                                Scope::File => path.rsplit('/').next().unwrap_or(path),
                                _ => path,
                            };
                            e.highlight_path(name, path.len() - name.len(), &mut out.path_matches);
                            out.merge_path_matches();
                        }
                    }
                }
                Scope::Content => return e.collect_hits(path, text, base, page),
                Scope::Tag => {
                    for tag in tags::occurrences(text) {
                        if e.scalar(Some(&tag.name), true) {
                            out.mark(base + tag.span.start..base + tag.span.end, page);
                        }
                    }
                }
                _ => {
                    let mut part = |span: Range<usize>| {
                        if let Some(mut found) =
                            e.collect_hits(path, &text[span.clone()], base + span.start, page)
                        {
                            if found.count == 0 {
                                found.mark(base + span.start..base + span.start, page)
                            }
                            if matches!(scope, Scope::Task(_)) {
                                found.count = 1;
                                found.marks.truncate(1);
                            }
                            out.add(found, page)
                        }
                    };
                    match scope {
                        Scope::Line => {
                            let mut start = 0;
                            for line in text.split_inclusive('\n') {
                                part(start..start + line.trim_end_matches('\n').len());
                                start += line.len();
                            }
                        }
                        Scope::Task(done) => {
                            for span in task_blocks(text, *done) {
                                part(span)
                            }
                        }
                        Scope::Section => {
                            let headings = outline(text);
                            let mut rows = headings.iter().map(|h| h.row).peekable();
                            let mut start = 0;
                            let mut pos = 0;
                            for (row, line) in text.split_inclusive('\n').enumerate() {
                                if rows.peek() == Some(&row) {
                                    rows.next();
                                    if pos > start {
                                        part(start..pos)
                                    }
                                    start = pos;
                                }
                                pos += line.len();
                            }
                            if start < text.len() {
                                part(start..text.len())
                            }
                        }
                        Scope::Block => {
                            use pulldown_cmark::{Event, Parser, Tag};
                            let mut end = 0;
                            for (event, span) in Parser::new(text).into_offset_iter() {
                                if span.start >= end
                                    && matches!(
                                        event,
                                        Event::Start(
                                            Tag::Paragraph
                                                | Tag::Heading { .. }
                                                | Tag::CodeBlock(_)
                                                | Tag::Item
                                        )
                                    )
                                {
                                    end = span.end;
                                    part(span)
                                }
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            },
            Self::Field(key, value) => {
                let Ok(fields) = properties::fields(text) else {
                    for field in properties::located_fields(text)? {
                        if !key.scalar(Some(&field.name), false) {
                            continue;
                        }
                        if let Some(expr) = value {
                            let mut last = None;
                            for scalar in field.scalars {
                                if expr.scalar(scalar.text.as_deref(), false)
                                    && last.as_ref() != Some(&scalar.span)
                                {
                                    out.mark(
                                        base + scalar.span.start..base + scalar.span.end,
                                        page,
                                    );
                                    last = Some(scalar.span);
                                }
                            }
                        } else {
                            out.mark(base + field.anchor.start..base + field.anchor.end, page);
                        }
                    }
                    return (out.count != 0).then_some(out);
                };
                let mut lines = text.split_inclusive('\n');
                let mut offset = 0;
                let mut row = 0;
                for field in fields {
                    if !key.scalar(Some(&field.key), false) {
                        continue;
                    }
                    if let Some(expr) = value {
                        if !field.values.is_empty() {
                            for item in field.values {
                                if expr.scalar(Some(&item.text), false) {
                                    out.mark(base + item.span.start..base + item.span.end, page)
                                }
                            }
                            continue;
                        }
                        if field.list || !expr.scalar(None, false) {
                            continue;
                        }
                    }
                    while row < field.row {
                        offset += lines.next()?.len();
                        row += 1;
                    }
                    out.mark(base + offset..base + offset + field.key.len(), page);
                }
            }
            Self::Exists => return Some(out),
            Self::Null | Self::Compare(..) => return None,
        }
        (out.count != 0).then_some(out)
    }
}

// Keep continuation paragraphs with their checkbox, stopping before child items.
fn task_blocks(text: &str, done: Option<bool>) -> Vec<Range<usize>> {
    use pulldown_cmark::{Event, Parser, Tag};
    let marks = reading::tasks(text);
    if marks.is_empty() {
        return Vec::new();
    }
    let mut items = Parser::new(text)
        .into_offset_iter()
        .filter_map(|(event, span)| matches!(event, Event::Start(Tag::Item)).then_some(span))
        .peekable();
    let mut start = 0;
    let mut spans = Vec::new();
    for (row, line) in text.split_inclusive('\n').enumerate() {
        let next = start + line.len();
        if let Some((_, checked)) = marks.get(&row)
            && done.is_none_or(|d| *checked == d)
        {
            while items.peek().is_some_and(|s| s.start < start) {
                items.next();
            }
            let mut end = next;
            if items.peek().is_some_and(|s| s.start < next) {
                end = items.next().unwrap().end;
                if let Some(child) = items.peek().filter(|s| s.start < end) {
                    end = text[..child.start]
                        .rfind('\n')
                        .map_or(next, |n| n + 1)
                        .max(next);
                }
            }
            spans.push(start..start + text[start..end].trim_end_matches('\n').len());
        }
        start = next;
    }
    spans
}
