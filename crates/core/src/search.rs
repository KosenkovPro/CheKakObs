use super::*;
pub(crate) mod context;
mod operators;
mod relevance;

fn search_body(raw: &str) -> std::borrow::Cow<'_, str> {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if text.contains("\r\n") {
        text.replace("\r\n", "\n").into()
    } else {
        text.into()
    }
}
pub use operators::SearchOperator;
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Results {
    pub error: Option<&'static str>,
    query_error: Option<(blake3::Hash, std::ops::Range<usize>)>,
    pub files: usize,
    pub paths: Vec<String>,
    pub explanation: String,
    pub explanation_en: String,
    pub path_digest: Option<[u8; 32]>,
    pub total: usize,
    pub groups: Vec<Group>,
}
impl Results {
    /// Translate the parser span back into the untrimmed field only for the same query.
    pub fn error_range(&self, input: &str) -> Option<std::ops::Range<usize>> {
        let (digest, span) = self.query_error.as_ref()?;
        if blake3::hash(input.trim().as_bytes()) != *digest {
            return None;
        }
        let offset = input.len() - input.trim_start().len();
        Some(offset + span.start..offset + span.end)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub path: String,
    /// Non-overlapping UTF-8 byte ranges in the full vault-relative path.
    /// They are never offsets into an editor buffer.
    pub path_matches: Vec<std::ops::Range<usize>>,
    pub line_offset: usize,
    pub more_lines: bool,
    pub count: usize,
    pub lines: Vec<Hit>,
}
impl Group {
    /// Bind UI actions to the loaded excerpt page even when a refresh kept
    /// the path, result count and page offset unchanged.
    pub fn excerpt_stamp(&self) -> String {
        let mut stamp = blake3::Hasher::new();
        for hit in &self.lines {
            stamp.update(hit.revision.as_bytes());
            stamp.update(&hit.row.to_le_bytes());
            stamp.update(&hit.span.start.to_le_bytes());
            stamp.update(&hit.span.end.to_le_bytes());
            for part in [&hit.before, &hit.matched, &hit.after] {
                stamp.update(&part.len().to_le_bytes());
                stamp.update(part.as_bytes());
            }
        }
        stamp.finalize().to_hex().to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub(crate) line_offset: usize,
    pub(super) span: std::ops::Range<usize>,
    pub(super) revision: blake3::Hash,
    pub canvas: Option<CanvasMatch>,
    // Keep normalized offsets for saved search positions. Editing needs the
    // original byte range in the concatenated, decoded Canvas fields.
    pub(crate) canvas_raw_span: Option<std::ops::Range<usize>>,
    pub row: u32,
    pub before: String,
    pub matched: String,
    pub after: String,
}
impl Hit {
    /// Bytes in the normalized searchable text, before display clipping.
    pub fn match_bytes(&self) -> usize {
        self.span.len()
    }

    pub fn on_page(&self, offset: usize) -> bool {
        self.line_offset == offset
    }

    /// Compare positions within one document, independent of excerpt length.
    pub fn same_location(&self, other: &Self) -> bool {
        self.revision == other.revision
            && self.span == other.span
            && self.row == other.row
            && self.canvas == other.canvas
    }
    /// Coordinates refer to the full editor buffer (LF, no file BOM), never the excerpt.
    pub fn selection_in(&self, buffer: &str) -> Option<std::ops::Range<usize>> {
        (self.canvas.is_none()
            && buffer.get(self.span.clone()).is_some()
            && blake3::hash(buffer.as_bytes()) == self.revision)
            .then(|| self.span.clone())
    }
}
mod document;
pub use document::CanvasMatch;
pub(super) use document::SearchDocument;
mod eval;
mod fields;
mod selection;
pub use selection::selected_query;
mod clipboard;
pub use clipboard::SearchCopy;
mod panel;
mod position;
pub use position::SearchPosition;
pub(crate) struct FileFilter(Option<parser::Expr>);

pub(crate) fn file_filter(q: &str) -> crate::Result<FileFilter> {
    let query = if q.trim().is_empty() {
        None
    } else {
        Some(parser::Expr::parse(q.trim(), false).map_err(str::to_owned)?)
    };
    Ok(FileFilter(query))
}

impl FileFilter {
    pub(crate) fn note(&self, path: &str, text: &str) -> bool {
        self.0.as_ref().is_none_or(|expr| {
            expr.matches_filter(path, text, 0, &[], &mut fields::PropertyCache::default())
        })
    }

    pub(crate) fn canvas(&self, path: &str, doc: &SearchDocument) -> bool {
        self.0.as_ref().is_none_or(|expr| {
            let fields = if expr.needs_fields() {
                doc.normalized_fields()
            } else {
                Vec::new()
            };
            expr.matches_filter(
                path,
                &search_body(&doc.text),
                0,
                &fields,
                &mut fields::PropertyCache::default(),
            )
        })
    }
}

mod candidates;
mod parser;
pub(super) use candidates::CandidateExpr;
mod temporal;
pub(crate) fn affected_by_rename(
    query: &str,
    case: bool,
    names: &[&str],
    target: &str,
) -> crate::Result<bool> {
    let expr = parser::Expr::parse(query.trim(), case).map_err(str::to_owned)?;
    Ok(expr.affected_by_rename(names, target))
}
/// One normalized document shared by the graph filter and all its color rules.
pub(crate) struct GraphText {
    properties: fields::PropertyCache,
    body: String,
    fields: Vec<std::ops::Range<usize>>,
}
impl From<SearchDocument> for GraphText {
    fn from(doc: SearchDocument) -> Self {
        let fields = doc.normalized_fields();
        let body = if doc.text.starts_with('\u{feff}') || doc.text.contains("\r\n") {
            search_body(&doc.text).into_owned()
        } else {
            doc.text
        };
        Self {
            body,
            fields,
            properties: Default::default(),
        }
    }
}

pub(crate) struct GraphExpr(parser::Expr);
impl GraphExpr {
    pub fn parse(query: &str) -> std::result::Result<Self, (&'static str, std::ops::Range<usize>)> {
        let offset = query.len() - query.trim_start().len();
        parser::Expr::parse_located(query.trim(), false)
            .map(Self)
            .map_err(|(message, span)| (message, offset + span.start..offset + span.end))
    }
    pub fn needs_tags(&self) -> bool {
        self.0.graph_needs_tags()
    }
    pub fn indexed(&self, path: &str, tags: Option<&[&str]>) -> Option<bool> {
        self.0.graph_match(path, tags)
    }
    pub fn matches(&self, path: &str, text: &mut GraphText) -> bool {
        self.0
            .matches_filter(path, &text.body, 0, &text.fields, &mut text.properties)
    }
}
pub use panel::{SearchOrder, SearchPreferences, SearchRequest};
impl Vault {
    pub fn find(
        &self,
        query: &str,
        offset: usize,
        case: bool,
        cancel: impl Fn() -> bool,
    ) -> Results {
        self.find_with(
            SearchRequest::new(query, offset, case),
            cancel,
            |_| {},
            |path, only_path, _, _| self.search_document(path, only_path),
        )
    }
    pub(super) fn find_with(
        &self,
        request: SearchRequest<'_>,
        cancel: impl Fn() -> bool,
        mut progress: impl FnMut(&Results),
        mut read: impl FnMut(
            &str,
            bool,
            CandidateExpr<'_>,
            Option<&mut crate::index::Scan>,
        ) -> Option<SearchDocument>,
    ) -> Results {
        let mut results = Results::default();
        let SearchRequest {
            query,
            offset,
            case,
            order,
            extended,
            embedded,
            excluded,
            position,
            viewport,
        } = request;
        let limit = if embedded {
            SearchRequest::BLOCK_SIZE
        } else {
            200
        };
        let q = query.trim();
        if q.is_empty() {
            return results;
        }
        let expr = match parser::Expr::parse_located(q, case) {
            Ok(e) => e,
            Err((error, span)) => {
                results.query_error = Some((blake3::hash(q.as_bytes()), span));
                results.error = Some(error);
                return results;
            }
        };
        let Ok(exclusions) = crate::Exclusions::parse(excluded) else {
            results.error = Some("Проверьте исключения в настройках файлов");
            return results;
        };
        let only_path = expr.path_only();
        let literal = expr.necessary();
        let mut ranked =
            (order == Some(SearchOrder::Relevance)).then(|| relevance::Ranked::new(literal));
        let page_start = |path: &str, metadata_only: bool| {
            if embedded || metadata_only {
                return 0;
            }
            position
                .filter(|p| p.path() == path && p.has_hit())
                .or_else(|| viewport.map(|v| &v.position))
                .map_or(0, |p| p.line_offset(path))
        };
        let mut paths = Vec::new();
        // Embedded results keep a fingerprint instead of retaining every matched
        // filename. A later export can verify membership and sort order.
        let mut path_digest = order.map(|_| blake3::Hasher::new());
        if order.is_some() && !embedded {
            results.explanation = expr.describe(crate::UiLanguage::Ru);
            results.explanation_en = expr.describe(crate::UiLanguage::En);
        }
        let all_files = expr.includes_files();
        let entries = || {
            self.paths
                .iter()
                .chain(&self.canvases)
                .chain(all_files.then_some(&self.assets).into_iter().flatten())
                .chain(all_files.then_some(&self.other_files).into_iter().flatten())
        };
        let mut scan = crate::index::Scan::default();
        let sorted = order.map(|by| by.sorted_with_scan(self, entries(), &cancel, &mut scan));
        let iter: Box<dyn Iterator<Item = &str> + '_> = match &sorted {
            Some(list) => Box::new(list.iter().copied()),
            None => Box::new(entries().map(String::as_str)),
        };
        for path in iter {
            if cancel() {
                break;
            }
            if exclusions.matches(path) || expr.possible(path) == Some(false) {
                continue;
            }
            let metadata_only = !self.paths.contains(path) && !self.is_board(path);
            if metadata_only && expr.possible(path) != Some(true) {
                continue;
            }
            let Some(doc) = read(
                path,
                only_path || metadata_only,
                CandidateExpr(&expr),
                Some(&mut scan),
            ) else {
                continue;
            };
            let normalized = search_body(&doc.text);
            let body = normalized.as_ref();
            let page = if ranked.is_some() {
                offset == 0
            } else {
                (offset..offset.saturating_add(limit)).contains(&results.files)
            };
            let line_offset = if page {
                page_start(path, metadata_only)
            } else {
                0
            };
            let excerpts = if page {
                line_offset + Group::SIZE + 1
            } else {
                usize::from(ranked.is_some())
            };
            let Some(found) = expr.collect_document(path, &doc, body, excerpts) else {
                continue;
            };
            let count = found.count.max(1);
            if let Some(rank) = &mut ranked {
                results.total += count;
                results.files += 1;
                // Keep only an excerpt page in memory. Beyond page one store
                // fingerprints and re-read just the final page's documents.
                let revision = (offset != 0).then(|| {
                    doc.canvas_revision
                        .unwrap_or_else(|| blake3::hash(body.as_bytes()))
                });
                if let Some(key) = rank.add(path, &found, revision, limit) {
                    rank.retain(
                        key,
                        Group::from_matches(
                            path,
                            &doc,
                            body,
                            found,
                            extended,
                            line_offset,
                            metadata_only,
                            revision,
                        ),
                    );
                }
                if offset == 0 && matches!(results.files, 1 | 20 | 100 | 200) {
                    results.groups = rank.preview();
                    progress(&results);
                    results.groups.clear();
                }
                continue;
            }
            if let Some(hash) = &mut path_digest {
                hash.update(&(path.len() as u64).to_le_bytes());
                hash.update(path.as_bytes());
            }
            if order.is_some() && !embedded {
                paths.push(path.to_owned())
            }
            results.total += count;
            results.files += 1;
            if page {
                results.groups.push(Group::from_matches(
                    path,
                    &doc,
                    body,
                    found,
                    extended,
                    line_offset,
                    metadata_only,
                    None,
                ));
                if matches!(results.groups.len(), 1 | 20 | 100 | 200) {
                    progress(&results)
                }
            }
        }
        if let Some(rank) = ranked {
            let (first, ordered) = rank.finish();
            results.groups = first;
            for (index, (path, revision)) in ordered.enumerate() {
                if cancel() {
                    return Results::default();
                }
                if let Some(hash) = &mut path_digest {
                    hash.update(&(path.len() as u64).to_le_bytes());
                    hash.update(path.as_bytes());
                }
                if !embedded {
                    paths.push(path.to_owned());
                }
                if let Some(revision) = revision
                    && (offset..offset.saturating_add(limit)).contains(&index)
                {
                    let metadata = !self.paths.contains(path) && !self.is_board(path);
                    let stale = || Results {
                        error: Some("Результаты изменились. Повторите поиск"),
                        ..Default::default()
                    };
                    // Verify the ranked page against a fresh read. Its bytes may
                    // no longer correspond to the first pass's metadata.
                    let Some(doc) = read(path, only_path || metadata, CandidateExpr(&expr), None)
                    else {
                        return stale();
                    };
                    let body = search_body(&doc.text);
                    if doc
                        .canvas_revision
                        .unwrap_or_else(|| blake3::hash(body.as_bytes()))
                        != revision
                    {
                        return stale();
                    }
                    let start = page_start(path, metadata);
                    let Some(found) =
                        expr.collect_document(path, &doc, &body, start + Group::SIZE + 1)
                    else {
                        return stale();
                    };
                    results.groups.push(Group::from_matches(
                        path,
                        &doc,
                        &body,
                        found,
                        extended,
                        start,
                        metadata,
                        Some(revision),
                    ));
                }
            }
        }
        results.path_digest = path_digest.map(|h| *h.finalize().as_bytes());
        results.paths = paths;
        results
    }
}

/// Console clients consume one document at a time without GUI page limits.
pub struct NoteQuery(parser::Expr);

/// A single CLI result keeps the canvas projection and its anchors together.
pub struct DocumentMatches {
    pub count: usize,
    rows: Vec<usize>,
    doc: SearchDocument,
}

impl DocumentMatches {
    pub fn lines(&self) -> impl Iterator<Item = (usize, &str, Option<&CanvasMatch>)> {
        let mut lines = self.doc.text.split('\n');
        let mut previous = 0;
        self.rows.iter().map(move |&row| {
            let text = lines
                .nth(row - previous - 1)
                .expect("row from this projection");
            previous = row;
            (row, text, self.doc.target((row - 1) as u32))
        })
    }
}

impl NoteQuery {
    pub(crate) fn includes_files(&self) -> bool {
        self.0.includes_files()
    }

    pub(crate) fn accepts_metadata(&self, path: &str) -> bool {
        self.includes_files() && self.0.possible(path) == Some(true)
    }

    pub(crate) fn path_only(&self) -> bool {
        self.0.path_only()
    }

    pub(crate) fn document_matches(
        &self,
        path: &str,
        mut doc: SearchDocument,
        context: bool,
    ) -> Result<Option<DocumentMatches>> {
        let text = if doc.canvas_revision.is_some() {
            search_body(&doc.text)
        } else {
            std::borrow::Cow::Borrowed(doc.text.as_str())
        };
        let Some((count, rows)) = self.projected_matches(path, &doc, &text, context)? else {
            return Ok(None);
        };
        if let std::borrow::Cow::Owned(normalized) = text {
            doc.text = normalized;
        }
        Ok(Some(DocumentMatches { count, rows, doc }))
    }

    pub fn parse(query: &str, case: bool) -> Result<Self> {
        if query.trim().is_empty() {
            return Err("Нужен непустой запрос".into());
        }
        parser::Expr::parse(query.trim(), case)
            .map(Self)
            .map_err(String::from)
    }

    pub fn possible(&self, path: &str) -> bool {
        self.0.possible(path) != Some(false)
    }

    /// Return the match count and distinct starting lines (one-based).
    pub fn matches(
        &self,
        path: &str,
        text: &str,
        context: bool,
    ) -> Result<Option<(usize, Vec<usize>)>> {
        self.projected_matches(path, &SearchDocument::default(), text, context)
    }

    fn projected_matches(
        &self,
        path: &str,
        doc: &SearchDocument,
        text: &str,
        context: bool,
    ) -> Result<Option<(usize, Vec<usize>)>> {
        const LIMIT: usize = 262144;
        let Some(found) =
            self.0
                .collect_document(path, doc, text, if context { LIMIT + 1 } else { 0 })
        else {
            return Ok(None);
        };
        if found.marks.len() > LIMIT {
            return Err(format!(
                "Слишком много совпадений для вывода строк в {path}"
            ));
        }
        let mut rows = Vec::new();
        let (mut cursor, mut line) = (0, 1);
        let mut spans = found.marks;
        spans.sort_unstable_by_key(|s| s.start);
        for span in spans {
            line += text.as_bytes()[cursor..span.start]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            cursor = span.start;
            if rows.last() != Some(&line) {
                rows.push(line);
            }
        }
        Ok(Some((found.count.max(1), rows)))
    }
}

impl Group {
    const SIZE: usize = 8;

    #[expect(
        clippy::too_many_arguments,
        reason = "Search pagination, filters and source context are independent inputs to this query"
    )]
    fn from_matches(
        path: &str,
        doc: &SearchDocument,
        body: &str,
        mut found: eval::Found,
        extended: bool,
        offset: usize,
        metadata_only: bool,
        verified: Option<blake3::Hash>,
    ) -> Self {
        // Count path predicates separately from navigable body excerpts.
        // Look ahead one actual span instead of inferring pages from count.
        if metadata_only {
            found.marks.clear();
        }
        let last = found.marks.len().saturating_sub(1) / Self::SIZE * Self::SIZE;
        let offset = offset.min(last);
        let more_lines = found.marks.len() > offset + Self::SIZE;
        found.marks.truncate(offset + Self::SIZE);
        found.marks.drain(..offset.min(found.marks.len()));
        let mut lines = found.lines(body, extended, doc.canvas_revision.or(verified));
        for hit in &mut lines {
            hit.line_offset = offset;
        }
        if doc.canvas_revision.is_some() && !lines.is_empty() {
            // Map the excerpt page in one pass, even for overlapping ranges.
            let mut offsets: Vec<_> = lines
                .iter()
                .flat_map(|h| [h.span.start, h.span.end])
                .collect();
            offsets.sort_unstable();
            offsets.dedup();
            let mut shift = if doc.text.starts_with('\u{feff}') {
                3
            } else {
                0
            };
            let mut crlf = doc.text.match_indices("\r\n").peekable();
            let mut raw = std::collections::BTreeMap::new();
            for offset in offsets {
                while crlf.peek().is_some_and(|(at, _)| *at < offset + shift) {
                    crlf.next();
                    shift += 1;
                }
                raw.insert(offset, offset + shift);
            }
            for hit in &mut lines {
                hit.canvas = doc.target(hit.row).cloned();
                hit.canvas_raw_span = Some(raw[&hit.span.start]..raw[&hit.span.end]);
            }
        }
        Self {
            path: path.to_owned(),
            path_matches: found.path_matches,
            count: found.count.max(1),
            lines,
            line_offset: offset,
            more_lines,
        }
    }

    /// Re-evaluate only this indexed document. Never combine excerpts
    /// from different revisions or follow a replaced Canvas target.
    pub fn turn_page(
        &self,
        vault: &Vault,
        query: &str,
        case: bool,
        extended: bool,
        forward: bool,
    ) -> Result<Self> {
        let stale = "Совпадения изменились. Обновите поиск";
        let offset = if forward && self.more_lines {
            self.line_offset.checked_add(Self::SIZE)
        } else if !forward {
            self.line_offset.checked_sub(Self::SIZE)
        } else {
            None
        }
        .ok_or(stale)?;
        self.excerpt_page(vault, query, case, extended, offset)
    }

    /// Re-read one excerpt page from a previously returned group. The caller
    /// binds the requested offset to the query and the first page's stamp.
    pub fn excerpt_page(
        &self,
        vault: &Vault,
        query: &str,
        case: bool,
        extended: bool,
        offset: usize,
    ) -> Result<Self> {
        let stale = "Совпадения изменились. Обновите поиск";
        let old = self.lines.first().ok_or(stale)?;
        if !offset.is_multiple_of(Self::SIZE) || offset >= self.count {
            return Err(stale.into());
        }
        let limit = offset.checked_add(Self::SIZE + 1).ok_or(stale)?;
        let expr = parser::Expr::parse(query.trim(), case).map_err(str::to_owned)?;
        let doc = vault.search_document(&self.path, false).ok_or(stale)?;
        let raw = doc.text.strip_prefix('\u{feff}').unwrap_or(&doc.text);
        let normalized;
        let body = if raw.contains("\r\n") {
            normalized = raw.replace("\r\n", "\n");
            &normalized
        } else {
            raw
        };
        if doc
            .canvas_revision
            .unwrap_or_else(|| blake3::hash(body.as_bytes()))
            != old.revision
        {
            return Err(stale.into());
        }
        let found = expr
            .collect_document(&self.path, &doc, body, limit)
            .ok_or(stale)?;
        let next = Self::from_matches(
            &self.path,
            &doc,
            body,
            found,
            extended,
            offset,
            false,
            Some(old.revision),
        );
        if next.lines.is_empty()
            || next.line_offset != offset
            || next.count != self.count
            || next.path_matches != self.path_matches
        {
            return Err(stale.into());
        }
        Ok(next)
    }
}
