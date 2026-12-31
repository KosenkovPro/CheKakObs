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
    /// Local indices only. Never expand a review to excerpts on another page.
    pub fn repeated(&self, seed: usize) -> Option<Vec<usize>> {
        let first = self.hits.get(seed)?;
        if !first.can_link() {
            return None;
        }
        let mut indices = Vec::new();
        let mut end = 0;
        for (index, hit) in self.hits.iter().enumerate() {
            if hit.can_link() && hit.spelling() == first.spelling() {
                let span = hit.source_span();
                if span.start < end {
                    return None;
                }
                end = span.end;
                indices.push(index);
            }
        }
        (indices.len() > 1).then_some(indices)
    }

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
// Only plain hits need their full spelling for a replacement. Repeated aliases
// share one allocation across the report, including different source files.
type LongNames = std::collections::HashSet<std::sync::Arc<str>>;

fn capture(text: &str, names: Option<&mut LongNames>) -> (String, Option<std::sync::Arc<str>>) {
    let end = text.char_indices().nth(512).map_or(text.len(), |(i, _)| i);
    let full = names.filter(|_| end < text.len()).map(|pool| {
        if let Some(value) = pool.get(text) {
            return value.clone();
        }
        let value = std::sync::Arc::<str>::from(text);
        pool.insert(value.clone());
        value
    });
    (text[..end].into(), full)
}

#[derive(Default)]
struct Tables {
    spans: Vec<Range<usize>>,
    rows: Vec<crate::MarkdownRow>,
}

impl Tables {
    fn parse(text: &str) -> Self {
        if !text.contains('|') {
            return Self::default();
        }
        let body = properties::body(text);
        let offset = text.len() - body.len();
        let spans: Vec<_> = Parser::new_ext(body, pulldown_cmark::Options::ENABLE_TABLES)
            .into_offset_iter()
            .filter_map(|(event, span)| {
                matches!(event, Event::Start(Tag::Table(_)))
                    .then_some(offset + span.start..offset + span.end)
            })
            .collect();
        let rows = if spans.is_empty() {
            vec![]
        } else {
            crate::markdown_rows(text)
        };
        Self { spans, rows }
    }

    // Some(false) is prose. Unsupported tables must not fall through to prose.
    fn cell(&self, range: &Range<usize>) -> Option<bool> {
        let i = self.spans.partition_point(|r| r.end <= range.start);
        if !self.spans.get(i).is_some_and(|r| r.start < range.end) {
            return Some(false);
        }
        let row = self
            .rows
            .get(self.rows.partition_point(|r| r.source.end < range.start))?;
        (row.complete() && row.contains_span(range)).then_some(true)
    }
}

#[derive(Debug, Clone)]
pub struct Mention {
    spelling: Option<std::sync::Arc<str>>,
    cell: Option<bool>,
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
    fn spelling(&self) -> &str {
        self.spelling.as_deref().unwrap_or(&self.text)
    }

    pub fn clipped(&self) -> bool {
        self.text.len() != self.span.len()
    }

    pub fn in_table(&self) -> bool {
        self.cell == Some(true)
    }

    pub fn can_draft_card(&self) -> bool {
        matches!(&self.canvas, Some((CanvasMatch::Node(_), ..)))
            && self.cell.is_some()
            && self.spelling().len() == self.span.len()
            && !self.spelling().contains(['|', '[', ']', '\n', '\r'])
    }

    fn markup(&self, text: String) -> String {
        if self.in_table() {
            crate::table_edit::escape_pipes(&text)
        } else {
            text
        }
    }

    fn check_cell(&self, source: &str, range: &Range<usize>, value: &str) -> Result<()> {
        if self.in_table() {
            let patch = crate::table_edit::paste_live_cells(
                source,
                &[(range.clone(), false)],
                crate::table_edit::CellPaste::Plain(value),
            )?
            .ok_or("Недоступная ячейка таблицы")?;
            if patch.range != *range || patch.text != value {
                return Err("Ссылка может изменить соседнюю ячейку".into());
            }
        }
        Ok(())
    }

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
    names.extend(properties::mention_aliases(&n.text).unwrap_or_default());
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
    names: Option<&mut LongNames>,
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
    source.hits = excerpts(n, revision, page, names, expanded);
    *budget -= source.hits.len();
    source
}

// Ranges are ordered by source position. Several targets can share a span.
fn excerpts<'a>(
    n: &Note,
    revision: blake3::Hash,
    ranges: impl Iterator<Item = (Range<usize>, &'a str, &'a str)>,
    mut names: Option<&mut LongNames>,
    expanded: bool,
) -> Vec<Mention> {
    let mut row = 0;
    let mut pos = 0;
    let body_start = n.text.len() - properties::body(&n.text).len();
    let tables = names.is_some().then(|| Tables::parse(&n.text));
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
        let cell = tables.as_ref().and_then(|t| t.cell(&range));
        let safe = cell.is_some()
            && !text.contains(['|', '[', ']', '\n'])
            && !path.contains(['|', '[', ']', '#', '\n']);
        let (text, spelling) = capture(text, names.as_deref_mut());
        hits.push(Mention {
            spelling,
            cell,
            canvas: None,
            span: range.clone(),
            revision,
            row,
            before: before.into(),
            text,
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
    #[expect(
        clippy::too_many_arguments,
        reason = "Canvas reference collection takes the document, match context and shared result budget"
    )]
    fn canvas_hits(
        &mut self,
        doc: &search::SearchDocument,
        anchor: &(u32, CanvasMatch, Range<usize>),
        number: usize,
        ranges: Vec<Range<usize>>,
        mut names: Option<&mut LongNames>,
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
        let tables =
            (names.is_some() && limit > 0 && skip < ranges.len()).then(|| Tables::parse(text));
        for r in ranges.into_iter().skip(skip).take(limit) {
            row += text[last..r.start].bytes().filter(|&b| b == b'\n').count() as u32;
            last = r.start;
            let left = &text[..r.start];
            let at = left.char_indices().rev().nth(width).map_or(0, |(i, _)| i);
            let right = text[r.end..].chars().take(width).collect::<String>();
            let (excerpt, spelling) = capture(&text[r.clone()], names.as_deref_mut());
            self.hits.push(Mention {
                spelling,
                cell: tables.as_ref().and_then(|t| t.cell(&r)),
                canvas: Some((card.clone(), number, row - *first + 1)),
                span: block.start + r.start..block.start + r.end,
                revision: doc.canvas_revision.expect("canvas projection"),
                row,
                before: left[at..].rsplit(delimiter).next().unwrap().into(),
                text: excerpt,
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
        let mut long_names = LongNames::new();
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
                if !filter.note(from, &n.text) {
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
                        None,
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
                            Some(&mut long_names),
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
                if !filter.canvas(from, &doc) {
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
                                std::iter::once(0..span.len()).collect(),
                                None,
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
                                None,
                                options.expanded,
                                &mut budget,
                            );
                            if include_plain {
                                plain.canvas_hits(
                                    &doc,
                                    anchor,
                                    number,
                                    plain_ranges(text, &re, blocked),
                                    Some(&mut long_names),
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
                if !filter.note(from, "") {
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
    // Hold the exact reviewed destination through source publication. The
    // cooperating-writer claim alone cannot stop an external Windows editor.
    pub(crate) fn pin_mention_target(
        &self,
        path: &str,
        rev: &str,
    ) -> Result<(crate::NoteLock, std::fs::File)> {
        let target = self.checked(path)?;
        let claim = crate::NoteLock::acquire(&target)?;
        let file = crate::access::pinned_copy(&target)?;
        claim.verify_file(&file)?;
        let mut digest = self.revision_hasher(path);
        digest.update_reader(&file).map_err(err)?;
        if digest.finalize().to_hex().as_str() != rev {
            return Err("Конфликт · обновите упоминания".into());
        }
        Ok((claim, file))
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
            || n.text.get(edit.range.clone()) != Some(hit.spelling())
        {
            return Err("Исходный текст изменился".into());
        }
        self.mention_markup(hit, format)
    }

    /// Format the captured spelling for a hover preview without opening a note.
    pub fn canvas_mention_markup(
        &self,
        source: &str,
        target: &str,
        hit: &Mention,
        format: LinkFormat,
    ) -> Result<String> {
        if !self.is_board(source) || !self.contains_note(target) || !hit.can_draft_card() {
            return Err("Недоступная замена в карточке".into());
        }
        self.new_link(source, target, "", Some(hit.spelling()), format)
            .map(|value| hit.markup(value))
    }

    /// Build a text draft only. The regular Canvas editor owns review and saving.
    pub fn canvas_mention_draft(
        &self,
        source: &str,
        target: &str,
        rev: &str,
        hit: &Mention,
        format: LinkFormat,
        replacement: &str,
    ) -> Result<(board::Board, board::CardDraft, String, Range<usize>)> {
        let stale = "Обновите упоминания на холсте";
        let note = self.read(target)?;
        if note.rev != rev
            || self.canvas_mention_markup(source, target, hit, format)? != replacement
        {
            return Err(stale.into());
        }
        let navigation = hit.navigation();
        let (board, range) = self.board_for_hit_with_range(source, &navigation)?;
        let range = range.ok_or(stale)?;
        let ("text", text) = navigation
            .canvas
            .as_ref()
            .and_then(|c| c.editable_field(&board))
            .ok_or(stale)?
        else {
            return Err(stale.into());
        };
        let blocked = crate::defined_links::occurrences(text)
            .map(|(r, ..)| r)
            .collect();
        if text.get(range.clone()) != Some(hit.spelling())
            || !plain_ranges(text, &names(&note)?, blocked).contains(&range)
        {
            return Err(stale.into());
        }
        hit.check_cell(text, &range, replacement)?;
        let mut draft = text.to_owned();
        draft.replace_range(range.clone(), replacement);
        let inserted = range.start..range.start + replacement.len();
        let (_, _, raw) = crate::defined_links::occurrences(&draft)
            .find(|(r, _, raw)| {
                *r == inserted && self.resolve(source, raw).as_deref() == Some(target)
            })
            .ok_or("Не удалось проверить новую ссылку на холсте")?;
        let Some(CanvasMatch::Node(id)) = navigation.canvas else {
            return Err(stale.into());
        };
        let mut card = board.card_draft(source, &id).ok_or(stale)?;
        card.bind_mention(target, rev, crate::references::address(raw));
        let start = range.start - text[..range.start].matches("\r\n").count();
        Ok((
            board,
            card,
            draft.replace("\r\n", "\n"),
            start..start + replacement.len(),
        ))
    }

    pub fn mention_markup(&self, hit: &Mention, format: LinkFormat) -> Result<String> {
        let edit = hit.edit.as_ref().ok_or("Недоступная замена")?;
        self.new_link(&edit.source, &edit.target, "", Some(hit.spelling()), format)
            .map(|value| hit.markup(value))
    }
    pub fn link_mention_with(&self, hit: &Mention, format: LinkFormat) -> Result<Note> {
        self.link_mentions_with(std::slice::from_ref(hit), format)
    }

    /// Apply one reviewed group in a single source revision and history entry.
    pub fn link_mentions_with(&self, hits: &[Mention], format: LinkFormat) -> Result<Note> {
        let first = hits.first().ok_or("Нет упоминаний")?;
        let e = first.edit.as_ref().ok_or("Недоступная замена")?;
        let mut n = self.read(&e.source)?;
        let (claim, _target_file) = self.pin_mention_target(&e.target, &e.target_rev)?;
        if n.rev != e.rev {
            return Err("Конфликт · обновите упоминания".into());
        }
        let mut ranges = Vec::with_capacity(hits.len());
        let mut replacements = [None, None];
        let mut expected = std::collections::BTreeSet::new();
        let mut output = String::new();
        let mut previous = 0;
        let mut budget = 16 * 1024 * 1024usize;
        for hit in hits {
            let item = hit.edit.as_ref().ok_or("Недоступная замена")?;
            if item.source != e.source
                || item.rev != e.rev
                || item.target != e.target
                || item.target_rev != e.target_rev
                || item.range.start < previous
                || hit.spelling() != first.spelling()
                || n.text.get(item.range.clone()) != Some(hit.spelling())
            {
                return Err("Состав группы упоминаний изменился".into());
            }
            let slot = &mut replacements[hit.in_table() as usize];
            if slot.is_none() {
                *slot = Some(self.mention_preview(&n, hit, format)?);
            }
            let value: &str = slot.as_deref().unwrap();
            budget = budget
                .checked_sub(value.len())
                .ok_or("Ссылки превышают 16 МиБ")?;
            output.push_str(&n.text[previous..item.range.start]);
            let start = output.len();
            output.push_str(value);
            expected.insert((start, output.len()));
            ranges.push((item.range.clone(), false));
            previous = item.range.end;
        }
        output.push_str(&n.text[previous..]);
        if hits.len() == 1 {
            first.check_cell(
                &n.text,
                &e.range,
                replacements[first.in_table() as usize].as_deref().unwrap(),
            )?;
        } else if replacements[1].is_some() {
            let values = hits
                .iter()
                .map(|h| replacements[h.in_table() as usize].as_deref().unwrap())
                .collect::<Vec<_>>();
            let patch = crate::table_edit::paste_live_cells(
                &n.text,
                &ranges,
                crate::table_edit::CellPaste::Fragments(&values),
            )?
            .ok_or("Обновите таблицу")?;
            let mut checked = n.text.clone();
            checked.replace_range(patch.range, &patch.text);
            if checked != output {
                return Err("Проверьте границы ячеек".into());
            }
        }
        n.text = output;
        let mut addresses = std::collections::BTreeSet::new();
        for (r, _, raw) in crate::defined_links::occurrences(&n.text) {
            if expected.remove(&(r.start, r.end)) {
                addresses.insert(crate::references::address(raw).to_owned());
            }
        }
        if !expected.is_empty() {
            return Err("Не удалось проверить новые ссылки".into());
        }
        n.rev = self.save_checked(&n.path, &e.rev, |_| {
            let fresh = self.rescan(&[])?;
            let current = fresh.as_ref().unwrap_or(self);
            claim.verify(&current.checked(&e.target)?)?;
            if current.changed(&e.target, &e.target_rev)
                || addresses.iter().any(|address| {
                    current.resolve(&n.path, address).as_ref() != Some(&e.target)
                        || current.attachment_target(&n.path, address).is_some()
                })
            {
                return Err("Конфликт · цель изменена".into());
            }
            n.encoded(&n.text)
        })?;
        n.links = links(&n.text);
        Ok(n)
    }
}
