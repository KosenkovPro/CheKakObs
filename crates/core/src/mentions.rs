//! Backlink contexts and explicit conversion of one plain-text occurrence.
use super::*;
mod outgoing;
pub use outgoing::Suggestions;
use pulldown_cmark::{Event, Parser, Tag};
use regex::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Default, Debug)]
pub struct Report {
    pub linked: Vec<Source>,
    pub plain: Vec<Source>,
    pub skipped: usize,
}
#[derive(Debug)]
pub struct Source {
    pub path: String,
    pub count: usize,
    pub hits: Vec<Mention>,
    pub offset: usize,
    revision: Option<blake3::Hash>,
}

pub const PAGE_SIZE: usize = 64;

/// Binds a continuation to one source projection, including the case where
/// the report's shared excerpt budget ran out before this file.
pub struct PageRequest {
    path: String,
    revision: blake3::Hash,
    count: usize,
    plain: bool,
    offset: usize,
}

impl Source {
    pub fn same_source(&self, other: &Self) -> bool {
        self.path == other.path
            && self.count == other.count
            && self.revision.is_some()
            && self.revision == other.revision
    }

    pub fn navigable(&self) -> bool {
        self.revision.is_some()
    }

    pub fn page(&self, plain: bool, offset: usize) -> Option<PageRequest> {
        if offset >= self.count {
            return None;
        }
        Some(PageRequest {
            path: self.path.clone(),
            revision: self.revision?,
            count: self.count,
            plain,
            offset,
        })
    }
}
#[derive(Debug, Clone)]
pub struct Mention {
    canvas: Option<(CanvasMatch, usize, u32)>,
    span: Range<usize>,
    revision: blake3::Hash,
    pub row: u32,
    pub before: String,
    pub text: String,
    pub after: String,
    edit: Option<Edit>,
}
#[derive(Debug, Clone)]
struct Edit {
    source: String,
    rev: String,
    target: String,
    target_rev: String,
    range: Range<usize>,
}
impl Mention {
    /// Resolve clicks against the exact normalized text used for the report.
    pub fn navigation(&self) -> crate::SearchHit {
        crate::SearchHit {
            line_offset: 0,
            span: self.span.clone(),
            revision: self.revision,
            row: self.row,
            canvas_raw_span: self.canvas.as_ref().map(|_| self.span.clone()),
            canvas: self.canvas.as_ref().map(|(target, ..)| target.clone()),
            before: self.before.clone(),
            matched: self.text.clone(),
            after: self.after.clone(),
        }
    }

    pub fn card_position(&self) -> Option<(usize, u32)> {
        self.canvas.as_ref().map(|(_, number, row)| (*number, *row))
    }

    /// Disk revision for one editable occurrence (not the projection hash).
    pub fn source_revision(&self) -> Option<&str> {
        self.edit.as_ref().map(|edit| edit.rev.as_str())
    }

    pub fn source_span(&self) -> Range<usize> {
        self.span.clone()
    }

    pub fn can_link(&self) -> bool {
        self.edit.is_some()
    }
}
#[derive(Default)]
pub struct Options {
    pub order: SearchOrder,
    pub filter: String,
    pub excluded: String,
    pub expanded: bool,
}
fn names(n: &Note) -> Result<Regex> {
    let filename = n.path.rsplit('/').next().unwrap();
    let mut names = vec![
        filename
            .rsplit_once('.')
            .map_or(filename, |(stem, _)| stem)
            .to_owned(),
    ];
    names.extend(properties::aliases(&n.text));
    names.retain(|name| !name.is_empty() && !name.contains(['\n', '\r']));
    names.sort_by_key(|s| std::cmp::Reverse(s.len()));
    if names.is_empty() || names.iter().map(String::len).sum::<usize>() > 65536 {
        return Err("Проверьте имя заметки и список псевдонимов".into());
    }
    RegexBuilder::new(
        &names
            .iter()
            .map(|s| regex::escape(s))
            .collect::<Vec<_>>()
            .join("|"),
    )
    .case_insensitive(true)
    .size_limit(4 << 20)
    .build()
    .map_err(err)
}
fn plain_ranges(text: &str, re: &Regex, blocked: Vec<Range<usize>>) -> Vec<Range<usize>> {
    if !re.is_match(properties::body(text)) {
        return Vec::new();
    }
    PlainText::new(text, blocked).matches(re, usize::MAX)
}

// Parse a source once, even when many filenames and aliases match it.
struct PlainText<'a> {
    text: &'a str,
    spans: Vec<Range<usize>>,
    blocked: Vec<Range<usize>>,
}
impl<'a> PlainText<'a> {
    fn new(text: &'a str, mut blocked: Vec<Range<usize>>) -> Self {
        static SPECIAL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"(?is)<!--.*?(?:-->|\z)|%%.*?(?:%%|\z)|(?:https?://|mailto:|www\.)[^\s<>]+|#[\w/-]+",
        )
        .unwrap()
        });
        let body = properties::body(text);
        if body.len() == text.len() && text.starts_with("---\n") {
            return Self {
                text,
                spans: Vec::new(),
                blocked,
            };
        }
        let offset = text.len() - body.len();
        blocked.extend(
            SPECIAL
                .find_iter(body)
                .map(|m| offset + m.start()..offset + m.end()),
        );
        let mut spans = Vec::new();
        for (event, r) in Parser::new(body).into_offset_iter() {
            let r = offset + r.start..offset + r.end;
            match event {
                Event::Start(
                    Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. } | Tag::HtmlBlock,
                ) => blocked.push(r),
                Event::Text(s) if text[r.clone()] == *s => spans.push(r),
                _ => {}
            }
        }
        blocked.sort_by_key(|r| r.start);
        Self {
            text,
            spans,
            blocked,
        }
    }

    fn matches(&self, re: &Regex, limit: usize) -> Vec<Range<usize>> {
        static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w$").unwrap());
        let text = self.text;
        let mut blocked = self.blocked.iter().peekable();
        let mut end = 0;
        let mut out = Vec::new();
        let word = |c: char| WORD.is_match(c.encode_utf8(&mut [0; 4]));
        for span in &self.spans {
            for m in re.find_iter(&text[span.clone()]) {
                let r = span.start + m.start()..span.start + m.end();
                while let Some(b) = blocked.next_if(|b| b.start < r.end) {
                    end = end.max(b.end)
                }
                if r.start < end {
                    continue;
                }
                let left = text[..r.start].chars().next_back();
                let right = text[r.end..].chars().next();
                if left.is_some_and(|c| {
                    matches!(c, '[' | '!' | '\\')
                        || word(c) && m.as_str().chars().next().is_some_and(word)
                }) || right.is_some_and(|c| {
                    c == ']' || word(c) && m.as_str().chars().next_back().is_some_and(word)
                }) {
                    continue;
                }
                out.push(r);
                if out.len() == limit {
                    return out;
                }
            }
        }
        out
    }
}
fn source(
    n: &Note,
    target: &Note,
    ranges: Vec<Range<usize>>,
    plain: bool,
    expanded: bool,
    offset: usize,
    budget: &mut usize,
) -> Source {
    let revision = blake3::hash(n.text.as_bytes());
    let mut source = Source {
        path: n.path.clone(),
        count: ranges.len(),
        offset,
        revision: Some(revision),
        hits: Vec::new(),
    };
    let page = ranges
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE.min(*budget))
        .map(|r| (r, target.path.as_str(), target.rev.as_str()));
    source.hits = excerpts(n, revision, page, plain, expanded);
    *budget -= source.hits.len();
    source
}

// Ranges are ordered by source position. Several targets can share a span.
fn excerpts<'a>(
    n: &Note,
    revision: blake3::Hash,
    ranges: impl Iterator<Item = (Range<usize>, &'a str, &'a str)>,
    plain: bool,
    expanded: bool,
) -> Vec<Mention> {
    let mut row = 0;
    let mut pos = 0;
    let body_start = n.text.len() - properties::body(&n.text).len();
    let mut tables = Vec::new();
    if plain && n.text.contains('|') {
        for (event, span) in Parser::new_ext(
            &n.text[body_start..],
            pulldown_cmark::Options::ENABLE_TABLES,
        )
        .into_offset_iter()
        {
            if matches!(event, Event::Start(Tag::Table(_))) {
                tables.push(body_start + span.start..body_start + span.end)
            }
        }
    }
    let mut hits = Vec::new();
    for (range, path, target_rev) in ranges {
        row += n.text[pos..range.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count() as u32;
        pos = range.start;
        let before = &n.text[if pos >= body_start { body_start } else { 0 }..pos];
        let after = &n.text[range.end..];
        let width = if expanded { 1024 } else { 72 };
        let delimiter = if expanded { "\n\n" } else { "\n" };
        let start = before.char_indices().rev().nth(width).map_or(0, |(i, _)| i);
        let before = before[start..].rsplit(delimiter).next().unwrap();
        let after = after.chars().take(width).collect::<String>();
        let text = &n.text[range.clone()];
        let safe = plain
            && !tables.iter().any(|span| span.contains(&pos))
            && text.len() <= 512
            && !text.contains(['|', '[', ']', '\n'])
            && !path.contains(['|', '[', ']', '#', '\n']);
        hits.push(Mention {
            canvas: None,
            span: range.clone(),
            revision,
            row,
            before: before.into(),
            text: text.chars().take(512).collect(),
            after: after.split(delimiter).next().unwrap().into(),
            edit: safe.then(|| Edit {
                source: n.path.clone(),
                rev: n.rev.clone(),
                target: path.to_owned(),
                target_rev: target_rev.to_owned(),
                range,
            }),
        });
    }
    hits
}
impl Source {
    fn canvas_hits(
        &mut self,
        doc: &search::SearchDocument,
        anchor: &(u32, CanvasMatch, Range<usize>),
        number: usize,
        ranges: Vec<Range<usize>>,
        expanded: bool,
        budget: &mut usize,
    ) {
        let (first, card, block) = anchor;
        let text = &doc.text[block.clone()];
        self.revision = doc.canvas_revision;
        let skip = self.offset.saturating_sub(self.count);
        self.count += ranges.len();
        let limit = (PAGE_SIZE.saturating_sub(self.hits.len())).min(*budget);
        let width = if expanded { 1024 } else { 72 };
        let delimiter = if expanded { "\n\n" } else { "\n" };
        let mut row = *first;
        let mut last = 0;
        for r in ranges.into_iter().skip(skip).take(limit) {
            row += text[last..r.start].bytes().filter(|&b| b == b'\n').count() as u32;
            last = r.start;
            let left = &text[..r.start];
            let at = left.char_indices().rev().nth(width).map_or(0, |(i, _)| i);
            let right = text[r.end..].chars().take(width).collect::<String>();
            self.hits.push(Mention {
                canvas: Some((card.clone(), number, row - *first + 1)),
                span: block.start + r.start..block.start + r.end,
                revision: doc.canvas_revision.expect("canvas projection"),
                row,
                before: left[at..].rsplit(delimiter).next().unwrap().into(),
                text: text[r].chars().take(512).collect(),
                after: right.split(delimiter).next().unwrap().into(),
                edit: None,
            });
            *budget -= 1;
        }
    }
}
impl Vault {
    pub fn mentions(
        &self,
        path: &str,
        options: &Options,
        cancel: impl Fn() -> bool,
    ) -> Result<Report> {
        self.scan_mentions(path, options, None, cancel)
    }

    pub fn mention_page(
        &self,
        path: &str,
        options: &Options,
        request: PageRequest,
        cancel: impl Fn() -> bool,
    ) -> Result<Source> {
        let report = self.scan_mentions(path, options, Some(&request), cancel)?;
        let groups = if request.plain {
            report.plain
        } else {
            report.linked
        };
        groups
            .into_iter()
            .find(|source| {
                source.path == request.path
                    && source.revision == Some(request.revision)
                    && source.count == request.count
                    && !source.hits.is_empty()
            })
            .ok_or_else(|| "Источник изменился · обновите упоминания".into())
    }

    fn scan_mentions(
        &self,
        path: &str,
        options: &Options,
        request: Option<&PageRequest>,
        cancel: impl Fn() -> bool,
    ) -> Result<Report> {
        if cancel() {
            return Err("Поиск упоминаний отменён".into());
        }
        let target = self.read(path)?;
        let re = names(&target)?;
        let excluded = Exclusions::parse(&options.excluded)?;
        let filter = search::file_filter(&options.filter)?;
        let mut report = Report::default();
        let index = self.path_index();
        let mut budget = 5000;
        let offset = request.map_or(0, |p| p.offset);
        let include_links = request.is_none_or(|p| !p.plain);
        let include_plain = request.is_none_or(|p| p.plain);
        let ordered = match request {
            Some(p) if self.paths.contains(&p.path) || self.is_board(&p.path) => {
                vec![p.path.as_str()]
            }
            Some(_) => return Err("Источник недоступен".into()),
            None => {
                options
                    .order
                    .sorted(self, self.paths.iter().chain(self.canvases.iter()), &cancel)
            }
        };
        for from in ordered {
            if cancel() {
                return Err("Поиск упоминаний отменён".into());
            }
            if from == path {
                continue;
            }
            if !self.is_board(from) {
                let Ok(n) = self.read(from) else {
                    report.skipped += 1;
                    continue;
                };
                if !filter(from, &n.text) {
                    continue;
                }
                let mut linked = Vec::new();
                let mut blocked = Vec::new();
                for (r, _, raw) in crate::defined_links::occurrences(&n.text) {
                    if include_links && index.links_to(from, raw, path, false) {
                        linked.push(r.clone())
                    }
                    blocked.push(r)
                }
                if !linked.is_empty() {
                    report.linked.push(source(
                        &n,
                        &target,
                        linked,
                        false,
                        options.expanded,
                        offset,
                        &mut budget,
                    ))
                }
                if include_plain && !excluded.matches(from) {
                    let plain = plain_ranges(&n.text, &re, blocked);
                    if !plain.is_empty() {
                        report.plain.push(source(
                            &n,
                            &target,
                            plain,
                            true,
                            options.expanded,
                            offset,
                            &mut budget,
                        ))
                    }
                }
                continue;
            }
            let Ok(bytes) = self.board_bytes(from) else {
                report.skipped += 1;
                continue;
            };
            let mut linked = Source {
                path: from.to_owned(),
                count: 0,
                offset,
                revision: None,
                hits: vec![],
            };
            let mut plain = Source {
                path: from.to_owned(),
                count: 0,
                offset,
                revision: None,
                hits: vec![],
            };
            if let Ok(board) = self.decode_board(from, &bytes) {
                let doc = self.canvas_document(from, &board, true);
                if !filter(from, &doc.text) {
                    continue;
                }
                let include_plain = include_plain && !excluded.matches(from);
                for anchor in &doc.anchors {
                    if cancel() {
                        return Err("Поиск упоминаний отменён".into());
                    }
                    let (_, CanvasMatch::Node(id), span) = anchor else {
                        continue;
                    };
                    let index_in_board = board.index[id];
                    let number = index_in_board + 1;
                    let kind = &board.nodes[index_in_board].kind;
                    match kind {
                        board::Kind::File { file, .. }
                            if include_links && index.links_to(from, file, path, true) =>
                        {
                            linked.canvas_hits(
                                &doc,
                                anchor,
                                number,
                                vec![0..span.len()],
                                options.expanded,
                                &mut budget,
                            );
                        }
                        board::Kind::Text { text } => {
                            let mut marked = Vec::new();
                            let mut blocked = Vec::new();
                            for (r, _, target) in crate::defined_links::occurrences(text) {
                                if include_links && index.links_to(from, target, path, false) {
                                    marked.push(r.clone())
                                }
                                blocked.push(r)
                            }
                            linked.canvas_hits(
                                &doc,
                                anchor,
                                number,
                                marked,
                                options.expanded,
                                &mut budget,
                            );
                            if include_plain {
                                plain.canvas_hits(
                                    &doc,
                                    anchor,
                                    number,
                                    plain_ranges(text, &re, blocked),
                                    options.expanded,
                                    &mut budget,
                                );
                            }
                        }
                        _ => {}
                    }
                }
            } else {
                // Older or unsupported canvases can still contain file references.
                // Never assign a navigable node without a validated board.
                let Ok(json) = serde_json::from_slice::<serde_json::Value>(
                    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
                ) else {
                    report.skipped += 1;
                    continue;
                };
                if !filter(from, "") {
                    continue;
                }
                for node in json["nodes"].as_array().into_iter().flatten() {
                    match node["type"].as_str() {
                        Some("file")
                            if node["file"]
                                .as_str()
                                .is_some_and(|s| index.links_to(from, s, path, true)) =>
                        {
                            linked.count += 1
                        }
                        Some("text") => {
                            if let Some(text) = node["text"].as_str() {
                                linked.count += crate::defined_links::occurrences(text)
                                    .filter(|(_, _, s)| index.links_to(from, s, path, false))
                                    .count()
                            }
                        }
                        _ => {}
                    }
                }
            }
            if linked.count > 0 {
                report.linked.push(linked)
            }
            if plain.count > 0 {
                report.plain.push(plain)
            }
        }
        if cancel() {
            return Err("Поиск упоминаний отменён".into());
        }
        // A shared budget can end in the middle of a page. Fetch that page
        // from its first occurrence on demand so the boundaries stay stable.
        if request.is_none() && budget == 0 {
            for group in report.linked.iter_mut().chain(&mut report.plain) {
                if group.hits.len() < PAGE_SIZE.min(group.count) {
                    group.hits.clear();
                }
            }
        }
        if self.changed(path, &target.rev) {
            return Err("Целевая заметка изменилась".into());
        }
        Ok(report)
    }
    pub fn link_mention(&self, hit: &Mention) -> Result<Note> {
        self.link_mention_with(hit, LinkFormat::default())
    }
    /// Build exactly the same markup for review and commit. The commit still
    /// rereads both disk revisions and verifies resolution after substitution.
    pub fn mention_preview(&self, n: &Note, hit: &Mention, format: LinkFormat) -> Result<String> {
        let edit = hit.edit.as_ref().ok_or("Недоступная замена")?;
        if edit.source != n.path
            || edit.rev != n.rev
            || n.text.get(edit.range.clone()) != Some(hit.text.as_str())
        {
            return Err("Исходный текст изменился".into());
        }
        self.mention_markup(hit, format)
    }

    /// Format the captured spelling for a hover preview without opening a note.
    pub fn mention_markup(&self, hit: &Mention, format: LinkFormat) -> Result<String> {
        let edit = hit.edit.as_ref().ok_or("Недоступная замена")?;
        self.new_link(&edit.source, &edit.target, "", Some(&hit.text), format)
    }
    pub fn link_mention_with(&self, hit: &Mention, format: LinkFormat) -> Result<Note> {
        let e = hit.edit.as_ref().ok_or("Недоступная замена")?;
        let mut n = self.read(&e.source)?;
        if n.rev != e.rev || self.changed(&e.target, &e.target_rev) {
            return Err("Конфликт · обновите упоминания".into());
        }
        let wiki = self.mention_preview(&n, hit, format)?;
        n.text.replace_range(e.range.clone(), &wiki);
        if !graph::inline_links(&n.text).any(|(r, _, raw)| {
            r.start == e.range.start
                && r.len() == wiki.len()
                && self.resolve(&n.path, raw).as_deref() == Some(&e.target)
        }) {
            return Err("Не удалось проверить новую ссылку".into());
        }
        n.rev = self.save_checked(&n.path, &e.rev, |_| {
            if self.changed(&e.target, &e.target_rev) {
                return Err("Конфликт · цель изменена".into());
            }
            n.encoded(&n.text)
        })?;
        n.links = links(&n.text);
        Ok(n)
    }
}
