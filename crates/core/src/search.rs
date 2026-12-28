use super::*;
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Results {
    pub error: Option<&'static str>,
    pub files: usize,
    pub paths: Vec<String>,
    pub explanation: String,
    pub explanation_en: String,
    pub path_digest: Option<[u8;32]>,
    pub total: usize,
    pub groups: Vec<Group>,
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
mod selection;
pub use selection::selected_query;
mod clipboard;
pub use clipboard::SearchCopy;
mod panel;
mod position;
pub use position::SearchPosition;
pub(crate) fn file_filter(q: &str) -> crate::Result<impl Fn(&str, &str) -> bool> {
    let query = if q.trim().is_empty() {
        None
    } else {
        Some(parser::Expr::parse(q.trim(), false).map_err(str::to_owned)?)
    };
    Ok(move |path: &str, text: &str| {
        query
            .as_ref()
            .is_none_or(|expr| expr.evaluate(path, text, 0, false).is_some())
    })
}
mod parser;
pub(crate) fn affected_by_rename(
    query: &str,
    case: bool,
    names: &[&str],
    target: &str,
) -> crate::Result<bool> {
    let expr = parser::Expr::parse(query.trim(), case).map_err(str::to_owned)?;
    Ok(expr.affected_by_rename(names, target))
}
pub(crate) struct GraphExpr(parser::Expr);
impl GraphExpr {
    pub fn parse(query: &str) -> crate::Result<Self> {
        parser::Expr::parse(query, false)
            .map(Self)
            .map_err(str::to_owned)
    }
    pub fn needs_tags(&self) -> bool {
        self.0.graph_needs_tags()
    }
    pub fn indexed(&self, path: &str, tags: &[&str]) -> Option<bool> {
        self.0.graph_match(path, tags)
    }
    pub fn matches(&self, path: &str, text: &str) -> bool {
        self.0.evaluate(path, text, 0, false).is_some()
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
            |path, only_path, _| self.search_document(path, only_path),
        )
    }
    pub(super) fn find_with(
        &self,
        request: SearchRequest<'_>,
        cancel: impl Fn() -> bool,
        mut progress: impl FnMut(&Results),
        mut read: impl FnMut(&str, bool, Option<&str>) -> Option<SearchDocument>,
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
        let expr = match parser::Expr::parse(q, case) {
            Ok(e) => e,
            Err(error) => {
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
        let sorted = order.map(|by| by.sorted(self, entries(), &cancel));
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
            let Some(doc) = read(path, only_path || metadata_only, literal) else {
                continue;
            };
            let raw = &doc.text;
            let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
            let normalized;
            let body = if text.contains("\r\n") {
                normalized = text.replace("\r\n", "\n");
                &normalized
            } else {
                text
            };
            let page = (offset..offset.saturating_add(limit)).contains(&results.files);
            // Restore at most one excerpt page during the normal search pass.
            // A saved path is a hint only, never a request to read another file.
            let line_offset = position
                .filter(|_| page && !embedded && !metadata_only)
                .map_or(0, |p| p.line_offset(path));
            let excerpts = if page {
                line_offset + Group::SIZE + 1
            } else {
                0
            };
            let Some(found) = expr.collect_hits(path, body, 0, excerpts) else {
                continue;
            };
            let count = found.count.max(1);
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
                ));
                if matches!(results.groups.len(), 1 | 20 | 100 | 200) {
                    progress(&results)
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

impl NoteQuery {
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
        const LIMIT: usize = 262144;
        let Some(found) = self
            .0
            .collect_hits(path, text, 0, if context { LIMIT + 1 } else { 0 })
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

    fn from_matches(
        path: &str,
        doc: &SearchDocument,
        body: &str,
        mut found: eval::Found,
        extended: bool,
        offset: usize,
        metadata_only: bool,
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
        let mut lines = found.lines(body, extended);
        for hit in &mut lines {
            hit.line_offset = offset;
        }
        if let Some(revision) = doc.canvas_revision {
            // Map the excerpt page in one pass, even for overlapping ranges.
            let mut offsets: Vec<_> = lines.iter().flat_map(|h| [h.span.start, h.span.end]).collect();
            offsets.sort_unstable();
            offsets.dedup();
            let mut shift = if doc.text.starts_with('\u{feff}') { 3 } else { 0 };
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
                hit.revision = revision;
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
        let old = self.lines.first().ok_or(stale)?;
        let offset = if forward && self.more_lines {
            self.line_offset.checked_add(Self::SIZE)
        } else if !forward {
            self.line_offset.checked_sub(Self::SIZE)
        } else {
            None
        }
        .ok_or(stale)?;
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
        let found = expr.collect_hits(&self.path, body, 0, limit).ok_or(stale)?;
        let next = Self::from_matches(&self.path, &doc, body, found, extended, offset, false);
        if next.lines.is_empty()
            || next.count != self.count
            || next.path_matches != self.path_matches
        {
            return Err(stale.into());
        }
        Ok(next)
    }
}
