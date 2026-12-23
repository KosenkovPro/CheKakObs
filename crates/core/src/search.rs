use super::*;
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Results {
    pub error: Option<&'static str>,
    pub files: usize,
    pub paths: Vec<String>,
    pub explanation: String,
    pub total: usize,
    pub groups: Vec<Group>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub path: String,
    pub count: usize,
    pub lines: Vec<Hit>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub(super) span: std::ops::Range<usize>,
    pub(super) revision: blake3::Hash,
    pub canvas: Option<CanvasMatch>,
    pub row: u32,
    pub before: String,
    pub matched: String,
    pub after: String,
}
impl Hit {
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
mod panel;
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
        if order.is_some() && !embedded {
            results.explanation = expr.describe()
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
            let Some(found) = expr.evaluate(path, body, 0, page) else {
                continue;
            };
            let count = found.count.max(1);
            let mut lines = found.lines(body, extended);
            if metadata_only {
                lines.clear()
            }
            if let Some(revision) = doc.canvas_revision {
                for hit in &mut lines {
                    hit.canvas = doc.target(hit.row).cloned();
                    hit.revision = revision;
                }
            }
            if order.is_some() && !embedded {
                paths.push(path.to_owned())
            }
            results.total += count;
            results.files += 1;
            if page {
                results.groups.push(Group {
                    path: path.to_owned(),
                    count,
                    lines,
                });
                if matches!(results.groups.len(), 1 | 20 | 100 | 200) {
                    progress(&results)
                }
            }
        }
        results.paths = paths;
        results
    }
}
