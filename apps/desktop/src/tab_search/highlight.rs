use super::*;
use std::ops::Range;

type Score = (u8, usize, usize);
#[derive(Clone, Copy)]
pub(super) enum Source {
    Title,
    Path,
    Details,
    Combined,
}

#[derive(Default)]
pub(super) struct Marks {
    title: Vec<Range<usize>>,
    details: Vec<Range<usize>>,
}

impl Marks {
    pub(super) fn describe(&self) -> serde_json::Value {
        let pairs =
            |ranges: &[Range<usize>]| ranges.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>();
        serde_json::json!({"titleRanges":pairs(&self.title),"detailRanges":pairs(&self.details)})
    }
}

fn fold(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

use crate::picker::match_ranges as ranges;

impl Hit {
    pub(super) fn score(&self, filter: &TabQuery, label: &str) -> Option<(Score, Source)> {
        if !filter.matches(self) {
            return None;
        }
        let q = filter.text();
        if q.is_empty() {
            return Some(((0, 0, 0), Source::Title));
        }
        // File names can contain consecutive spaces. They have no shortcut suffix.
        [
            (Source::Title, Some(self.title.as_str())),
            (Source::Details, Some(self.details.as_str())),
            (Source::Path, self.document_path()),
            (Source::Combined, Some(label)),
        ]
        .into_iter()
        .filter_map(|(source, text)| {
            let lower = fold(text?);
            hotkeys::score_normalized(&lower, &lower, q).map(|score| (score, source))
        })
        .min_by_key(|(score, _)| *score)
    }

    pub(super) fn mark_match(&mut self, source: Source, label: &str, query: &str) {
        let mut marks = Marks::default();
        match source {
            Source::Title => marks.title = ranges(&self.title, query),
            Source::Details => marks.details = ranges(&self.details, query),
            Source::Combined => {
                let base = self.title.len() + " · ".len();
                for r in ranges(label, query) {
                    if r.start < self.title.len() {
                        marks.title.push(r.start..r.end.min(self.title.len()));
                    }
                    if r.end > base {
                        marks
                            .details
                            .push(r.start.saturating_sub(base)..r.end - base);
                    }
                }
            }
            Source::Path => {
                let Some(path) = self.document_path().map(str::to_owned) else {
                    return;
                };
                let hits = ranges(&path, query);
                let (dir, file) = path.rsplit_once('/').unwrap_or(("", &path));
                let base = path.len() - file.len();
                // For a directory-only hit, prefer the existing folder caption.
                if !dir.is_empty()
                    && hits.iter().all(|r| r.end <= dir.len())
                    && let Some(at) = self.details.rfind(&format!(" · {dir}"))
                {
                    let at = at + " · ".len();
                    marks.details = hits.into_iter().map(|r| at + r.start..at + r.end).collect();
                } else if file.starts_with(&self.title) && hits.iter().all(|r| r.start >= base) {
                    if hits.iter().any(|r| r.end > base + self.title.len()) {
                        self.title = file.to_owned()
                    }
                    marks.title = hits
                        .into_iter()
                        .map(|r| r.start - base..r.end - base)
                        .collect();
                } else {
                    // A match spans a slash. Preserve the section and badges,
                    // and display the complete path in place of its directory.
                    let at = if !dir.is_empty()
                        && let Some(i) = self.details.rfind(&format!(" · {dir}"))
                    {
                        let i = i + " · ".len();
                        self.details.replace_range(i..i + dir.len(), &path);
                        i
                    } else {
                        self.details.push_str(" · ");
                        let i = self.details.len();
                        self.details.push_str(&path);
                        i
                    };
                    marks.details = hits.into_iter().map(|r| at + r.start..at + r.end).collect();
                }
            }
        }
        self.marks = Some(Arc::new(marks));
    }

    pub(crate) fn styled(&self, light: bool) -> (StyledText, StyledText) {
        let Some(marks) = &self.marks else {
            return (
                StyledText::new(self.title.clone()),
                StyledText::new(self.details.clone()),
            );
        };
        picker::QuickLabel::paint_fields(
            &self.title,
            &self.details,
            &marks.title,
            &marks.details,
            light,
        )
    }
}
