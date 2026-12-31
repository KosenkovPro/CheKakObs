use super::*;
use std::ops::Range;

/// The visible fields are kept separate. The legacy flat label is still
/// supplied to the generic picker, but is never parsed back into a file name.
pub(crate) struct QuickLabel {
    pub title: String,
    pub details: String,
    title_marks: Vec<Range<usize>>,
    detail_marks: Vec<Range<usize>>,
}

impl QuickLabel {
    pub fn new(
        path: &str,
        hit: Option<&vault::quick::Hit>,
        recent: bool,
        lang: vault::UiLanguage,
    ) -> Self {
        let alias = hit.and_then(|h| h.alias.as_deref());
        let matched = hit.and_then(|h| h.matched.as_ref());
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let base = path.len() - name.len();
        let mut title_marks = vec![];
        let mut detail_marks = vec![];
        let mut details = String::new();
        if hit.is_some_and(|h| h.excluded) {
            details.push_str(lang.text("Исключено из поиска", "Excluded from search"));
        }
        if let Some(alias) = alias {
            if !details.is_empty() {
                details.push_str("  ·  ");
            }
            details.push_str(lang.text("Псевдоним · ", "Alias · "));
            let at = details.len();
            details.push_str(alias);
            if let Some(m) = matched.filter(|m| m.field == "alias") {
                detail_marks.extend(m.spans.iter().map(|r| at + r.start..at + r.end));
            }
        }
        if recent {
            if !details.is_empty() {
                details.push_str("  ·  ");
            }
            details.push_str(lang.text("Недавнее", "Recent"));
        }
        if vault::quick::switcher_type(path) == "file" {
            if !details.is_empty() {
                details.push_str("  ·  ");
            }
            details.push_str(lang.text("Показать расположение", "Show in file manager"));
        }
        if !dir.is_empty() && !details.is_empty() {
            details.push_str("  ·  ");
        }
        let at = details.len();
        details.push_str(dir);
        let mut show_separator = false;
        if let Some(m) = matched.filter(|m| m.field != "alias") {
            for span in &m.spans {
                if span.start < base {
                    let end = span.end.min(base);
                    show_separator |= end == base;
                    detail_marks.push(at + span.start..at + end);
                }
                if span.end > base {
                    title_marks.push(span.start.saturating_sub(base)..span.end - base);
                }
            }
        }
        if show_separator {
            details.push('/');
        }
        let stem = name.strip_suffix(".md").unwrap_or(name);
        let title = if title_marks.last().is_some_and(|r| r.end > stem.len()) {
            name
        } else {
            stem
        };
        Self {
            title: title.into(),
            details,
            title_marks,
            detail_marks,
        }
    }

    pub fn label(&self) -> String {
        format!("{}   {}", self.title, self.details)
    }

    pub fn hint(hit: &vault::quick::Hit, lang: vault::UiLanguage) -> String {
        let mut hint = match hit.alias.as_deref() {
            Some(alias) => format!("{alias}\n{}", hit.path),
            None => hit.path.clone(),
        };
        if hit.excluded {
            hint.push_str(lang.text(
                "\nИсключено из поиска и графа. В быстром переходе показывается ниже.",
                "\nExcluded from search and graph. Ranked lower in Quick switcher.",
            ));
        }
        hint
    }

    pub fn styled(&self, light: bool) -> (StyledText, StyledText) {
        Self::paint_fields(
            &self.title,
            &self.details,
            &self.title_marks,
            &self.detail_marks,
            light,
        )
    }

    pub(crate) fn paint_fields(
        title: &str,
        details: &str,
        title_marks: &[Range<usize>],
        detail_marks: &[Range<usize>],
        light: bool,
    ) -> (StyledText, StyledText) {
        let paint = |text: &str, spans: &[Range<usize>]| {
            // Keep the first matched characters in view when the first part
            // of a long path or alias would otherwise fill the entire column.
            let start = spans
                .first()
                .and_then(|r| {
                    let prefix = &text[..r.start];
                    if prefix.chars().nth(19).is_none() || text.chars().nth(31).is_none() {
                        return None;
                    }
                    prefix.char_indices().rev().nth(7).map(|(i, _)| i)
                })
                .unwrap_or(0);
            let (shown, shift) = if start > 0 {
                (format!("…{}", &text[start..]), "…".len())
            } else {
                (text.to_owned(), 0)
            };
            StyledText::new(shown).with_highlights(spans.iter().map(|range| {
                let span = range.start - start + shift..range.end - start + shift;
                (
                    span,
                    HighlightStyle {
                        background_color: Some(rgb(if light { 0xffdf8a } else { 0x81591e }).into()),
                        color: Some(rgb(if light { 0x352300 } else { 0xfff6dc }).into()),
                        ..Default::default()
                    },
                )
            }))
        };
        (paint(title, title_marks), paint(details, detail_marks))
    }
}

pub(crate) fn literal_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return vec![];
    }
    let lower = text.to_lowercase();
    if !lower.contains(query) {
        return vec![];
    }
    mapped_ranges(text, &lower, query)
}

pub(crate) fn match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return vec![];
    }
    let lower = text.to_lowercase().replace('ё', "е");
    mapped_ranges(text, &lower, query)
}

// Convert the winning contiguous or greedy subsequence match back to UTF-8
// boundaries in the original label, including expanding lowercase mappings.
fn mapped_ranges(text: &str, lower: &str, query: &str) -> Vec<Range<usize>> {
    let literal = lower.find(query).map(|start| start..start + query.len());
    let mut wanted = query.chars().filter(|c| !c.is_whitespace()).peekable();
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut chars = lower.char_indices();
    for (i, c) in text.char_indices() {
        let mut matched = false;
        for _ in c.to_lowercase() {
            let Some((at, ch)) = chars.next() else {
                return vec![];
            };
            if let Some(span) = &literal {
                matched |= span.contains(&at);
            } else if wanted.peek() == Some(&ch) {
                wanted.next();
                matched = true;
            }
        }
        if matched {
            if let Some(last) = spans.last_mut()
                && last.end == i
            {
                last.end = i + c.len_utf8();
            } else {
                spans.push(i..i + c.len_utf8());
            }
        }
    }
    if literal.is_none() && wanted.peek().is_some() {
        spans.clear();
    }
    spans
}
