use super::fields::{Property, PropertyCache};
use super::{
    Hit,
    parser::{Expr, Scope},
};
use crate::{outline, reading, tags};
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

    pub fn lines(&self, text: &str, extended: bool, revision: Option<blake3::Hash>) -> Vec<Hit> {
        if self.marks.is_empty() {
            return vec![];
        }
        let revision = revision.unwrap_or_else(|| blake3::hash(text.as_bytes()));
        let mut cursor = 0;
        let mut row = 0u32;
        self.marks
            .iter()
            .map(|r| {
                // Merged terms can overlap. Count only up to the start of each hit.
                if r.start < cursor {
                    cursor = 0;
                    row = 0;
                }
                row += text[cursor..r.start].matches('\n').count() as u32;
                cursor = r.start;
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
                    row,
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

fn wiki_matches(target: &str, raw: &str, case: bool) -> bool {
    use crate::references::{address, logical, path_part};
    let same = |a: &str, b: &str| a == b || (!case && a.to_lowercase() == b.to_lowercase());
    let wanted = address(target);
    let actual = if wanted.contains('#') {
        address(raw)
    } else {
        path_part(raw)
    };
    same(wanted, actual)
        && target.split_once('|').is_none_or(|(_, label)| {
            raw.split_once('|')
                .is_some_and(|(_, s)| same(label, &logical(s)))
        })
}

use super::temporal::compare;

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
                literal: Some(lit),
                case,
                ..
            } if tag => val.is_some_and(|v| {
                let term = lit.trim_start_matches('#');
                if *case {
                    tags::matches(v, term)
                } else {
                    tags::matches(&v.to_lowercase(), &term.to_lowercase())
                }
            }),
            Self::Pattern { re, .. } => val.is_some_and(|v| re.is_match(v)),
            Self::Wiki {
                target,
                embed,
                case,
            } => val.is_some_and(|v| {
                let v = v.trim();
                if *embed && !v.starts_with('!') {
                    return false;
                }
                let v = v.strip_prefix('!').unwrap_or(v);
                v.strip_prefix("[[")
                    .and_then(|s| s.strip_suffix("]]"))
                    .is_some_and(|raw| {
                        !raw.contains(['[', ']', '\r', '\n']) && wiki_matches(target, raw, *case)
                    })
            }),
            Self::Null => val.is_none(),
            Self::Calendar(op, bound, _) => val.is_some_and(|v| bound.accepts(op, v)),
            Self::Compare(op, n) => val
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .is_some_and(|v| compare(op, v, *n)),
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

    pub(crate) fn graph_needs_tags(&self) -> bool {
        match self {
            Self::In(Scope::Tag, _) => true,
            Self::Not(child) => child.graph_needs_tags(),
            Self::All(items) | Self::Any(items) => items.iter().any(Self::graph_needs_tags),
            _ => false,
        }
    }

    // A missing tag index is unknown, even for a negative predicate.
    pub(crate) fn graph_match(&self, path: &str, tags: Option<&[&str]>) -> Option<bool> {
        match self {
            Self::In(Scope::Tag, e) => Some(
                tags?
                    .iter()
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
    pub fn collect_hits(&self, path: &str, text: &str, base: usize, page: usize) -> Option<Found> {
        self.collect_fields(path, text, base, page, &[], &mut PropertyCache::default())
    }

    fn field_scoped(&self) -> bool {
        matches!(
            self,
            Self::Wiki { .. }
                | Self::Field(..)
                | Self::In(
                    Scope::Line | Scope::Section | Scope::Block | Scope::Tag | Scope::Task(_),
                    _
                )
        )
    }

    pub(super) fn needs_fields(&self) -> bool {
        match self {
            Self::Any(items) | Self::All(items) => items.iter().any(Self::needs_fields),
            Self::Not(child) | Self::In(Scope::Content, child) => child.needs_fields(),
            _ => self.field_scoped(),
        }
    }

    pub(super) fn collect_document(
        &self,
        path: &str,
        doc: &super::SearchDocument,
        body: &str,
        page: usize,
    ) -> Option<Found> {
        if doc.canvas_revision.is_some() && self.needs_fields() {
            self.collect_fields(
                path,
                body,
                0,
                page,
                &doc.normalized_fields(),
                &mut PropertyCache::default(),
            )
        } else {
            self.collect_hits(path, body, 0, page)
        }
    }

    fn property_hits<'a>(
        &'a self,
        value: Option<&'a Self>,
        fields: &'a [Property],
    ) -> impl Iterator<Item = &'a Range<usize>> {
        // The parent already contains all its scalar values. Include virtual
        // paths only on explicit dotted queries so broad searches never double count.
        let paths = matches!(self, Self::Pattern { literal: Some(q), .. } if q.contains('.'));
        fields
            .iter()
            .filter(move |field| {
                (!field.path_alias || paths) && self.scalar(Some(&field.key), false)
            })
            .flat_map(move |field| {
                let mut last = None;
                let items = if value.is_some() {
                    field.values.as_slice()
                } else {
                    &[]
                };
                let values = items.iter().filter_map(move |(text, span)| {
                    if last == Some(span) || !value?.scalar(text.as_deref(), false) {
                        return None;
                    }
                    last = Some(span);
                    Some(span)
                });
                value
                    .is_none()
                    .then_some(&field.anchor)
                    .into_iter()
                    .chain(values)
            })
    }

    // Graph groups, backlink filters and negative clauses only need a yes/no
    // answer. Never truncate the ordinary search path that reports hit counts.
    pub(super) fn matches_filter(
        &self,
        path: &str,
        text: &str,
        base: usize,
        fields: &[Range<usize>],
        properties: &mut PropertyCache,
    ) -> bool {
        if !fields.is_empty() && self.field_scoped() {
            return fields.iter().any(|r| {
                text.get(r.clone()).is_some_and(|part| {
                    self.matches_filter(path, part, base + r.start, &[], properties)
                })
            });
        }
        let child = |item: &Self| item.matches_filter(path, text, base, fields, properties);
        match self {
            Self::All(items) => items.iter().all(child),
            Self::Any(items) => items.iter().any(child),
            Self::Not(item) => !item.matches_filter(path, text, base, fields, properties),
            Self::In(Scope::Content, item) => {
                item.matches_filter(path, text, base, fields, properties)
            }
            Self::Pattern { re, .. } => re.is_match(text),
            Self::Field(key, value) => properties
                .fields(text, base)
                .is_some_and(|rows| key.property_hits(value.as_deref(), rows).next().is_some()),
            _ => self
                .collect_fields(path, text, base, 0, fields, properties)
                .is_some(),
        }
    }

    fn collect_fields(
        &self,
        path: &str,
        text: &str,
        base: usize,
        page: usize,
        fields: &[Range<usize>],
        properties: &mut PropertyCache,
    ) -> Option<Found> {
        let mut out = Found::default();
        // Keep document-level AND, OR, negation, file predicates and plain
        // text queries global. Markdown syntax ends at each Canvas boundary.
        if !fields.is_empty() && self.field_scoped() {
            let mut matched = false;
            for r in fields {
                let remaining = page.saturating_sub(out.marks.len());
                if let Some(found) = self.collect_fields(
                    path,
                    text.get(r.clone())?,
                    base + r.start,
                    remaining,
                    &[],
                    properties,
                ) {
                    matched = true;
                    out.add(found, page);
                }
            }
            return matched.then_some(out);
        }
        match self {
            Self::All(items) => {
                for item in items {
                    out.add(
                        item.collect_fields(path, text, base, page, fields, properties)?,
                        page,
                    )
                }
                return Some(out);
            }
            Self::Any(items) => {
                let mut hit = false;
                for item in items {
                    if let Some(result) =
                        item.collect_fields(path, text, base, page, fields, properties)
                    {
                        out.add(result, page);
                        hit = true;
                    }
                }
                return hit.then_some(out);
            }
            Self::Not(item) => {
                return (!item.matches_filter(path, text, base, fields, properties)).then_some(out);
            }
            Self::Wiki {
                target,
                embed,
                case,
            } => {
                if !text.contains("[[") {
                    return None;
                }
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
                    if !wiki_matches(target, raw, *case) {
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
                Scope::Content => {
                    return e.collect_fields(path, text, base, page, fields, properties);
                }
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
                for span in key.property_hits(value.as_deref(), properties.fields(text, base)?) {
                    out.mark(base + span.start..base + span.end, page);
                }
            }
            Self::Exists => return Some(out),
            Self::Null | Self::Compare(..) | Self::Calendar(..) => return None,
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
