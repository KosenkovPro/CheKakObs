use super::*;
use std::ops::Range;
use vault::bases::Row;

fn fold(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

mod rows;
pub(super) use rows::{Field, Issue, RowQuery, column_prefix};

#[derive(Default)]
pub(super) struct Query {
    words: Vec<String>,
    shared: std::sync::Arc<[String]>,
}

impl Query {
    pub(super) fn new(text: &str) -> Self {
        let mut words: Vec<_> = fold(text).split_whitespace().map(str::to_owned).collect();
        words.sort_unstable();
        words.dedup();
        Self {
            words,
            ..Default::default()
        }
    }

    pub(super) fn views(&self, doc: &Document) -> Vec<usize> {
        self.view_names(doc.views.iter().map(String::as_str))
    }

    pub(super) fn view_names<'a>(&self, names: impl Iterator<Item = &'a str>) -> Vec<usize> {
        names
            .enumerate()
            .filter_map(|(i, name)| {
                if self.words.is_empty() {
                    return Some(i);
                }
                let name = fold(name);
                self.words
                    .iter()
                    .all(|word| name.contains(word))
                    .then_some(i)
            })
            .collect()
    }

    // Keep the first occurrence of each term. Lowercasing can expand a
    // character (e.g. İ), so folded offsets cannot index the source directly.
    pub(super) fn spans(&self, text: &str) -> Vec<Range<usize>> {
        self.ranges(text, false)
    }

    pub(super) fn occurrences(&self, text: &str) -> Vec<Range<usize>> {
        self.ranges(text, true)
    }

    fn ranges(&self, text: &str, repeated: bool) -> Vec<Range<usize>> {
        if (self.words.is_empty() && self.shared.is_empty()) || text.is_empty() {
            return vec![];
        }
        let folded = fold(text);
        // Merge ordered streams as we go. Overlapping terms do not require a
        // separate allocation for every occurrence of every query word.
        use std::{cmp::Reverse, collections::BinaryHeap};
        let terms = self
            .words
            .iter()
            .chain(self.shared.iter())
            .filter(|s| !s.is_empty());
        let mut streams = terms
            .map(|word| folded.match_indices(word.as_str()))
            .collect::<Vec<_>>();
        let mut pending = BinaryHeap::new();
        for (i, stream) in streams.iter_mut().enumerate() {
            if let Some((at, word)) = stream.next() {
                pending.push(Reverse((at, at + word.len(), i)));
            }
        }
        let mut merged: Vec<Range<usize>> = Vec::new();
        while let Some(Reverse((start, end, i))) = pending.pop() {
            if repeated && let Some((at, word)) = streams[i].next() {
                pending.push(Reverse((at, at + word.len(), i)));
            }
            if let Some(last) = merged.last_mut()
                && start < last.end
            {
                last.end = last.end.max(end);
            } else {
                merged.push(start..end);
            }
        }
        if merged.is_empty() || text.is_ascii() {
            return merged;
        }
        let mut original: Vec<Range<usize>> = Vec::new();
        let mut at = 0;
        let mut index = 0;
        for (byte, c) in text.char_indices() {
            let end = at + c.to_lowercase().map(char::len_utf8).sum::<usize>();
            while let Some(hit) = merged.get(index) {
                if hit.start >= end {
                    break;
                }
                let next = byte + c.len_utf8();
                if let Some(last) = original.last_mut()
                    && (hit.start < at || last.end > byte)
                {
                    last.end = next;
                } else {
                    original.push(byte..next);
                }
                if hit.end > end {
                    break;
                }
                index += 1;
            }
            if index == merged.len() {
                break;
            }
            at = end;
        }
        original
    }

    pub(super) fn matches_field(&self, value: &str) -> bool {
        if (self.words.is_empty() && self.shared.is_empty()) || value.is_empty() {
            return false;
        }
        let text = fold(value);
        self.words
            .iter()
            .chain(self.shared.iter())
            .any(|term| text.contains(term))
    }

    pub(super) fn label(&self, text: &str, color: Rgba) -> StyledText {
        Self::marked_label(text, color, self.spans(text), 0)
    }

    pub(super) fn marked_label(
        text: &str,
        color: Rgba,
        spans: Vec<Range<usize>>,
        active: usize,
    ) -> StyledText {
        let focus = spans.get(active).map_or(0, |r| r.start);
        let left = text[..focus]
            .char_indices()
            .rev()
            .take(20)
            .last()
            .map_or(0, |(i, _)| i);
        let prefix = if left > 0 { "…" } else { "" };
        let right = text[left..]
            .char_indices()
            .nth(180)
            .map_or(text.len(), |(i, _)| left + i);
        let mut shown = format!(
            "{prefix}{}",
            text[left..right].replace(['\r', '\n', '\t'], " ")
        );
        if right < text.len() {
            shown.push('…')
        }
        StyledText::new(shown).with_highlights(
            spans
                .into_iter()
                .enumerate()
                .skip_while(|(_, r)| r.end <= left)
                .take_while(|(_, r)| r.start < right)
                .map(|(i, r)| {
                    let start = r.start.max(left) - left + prefix.len();
                    let end = r.end.min(right) - left + prefix.len();
                    (
                        start..end,
                        HighlightStyle {
                            background_color: Some(
                                if i == active {
                                    color
                                } else {
                                    color.opacity(0.55)
                                }
                                .into(),
                            ),
                            ..Default::default()
                        },
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Query;

    #[test]
    fn search_offsets_refer_to_original_text() {
        let source = "✨ İ Ёлка и ёлка";
        let hits = Query::new("елка i ёл ЕЛКА").spans(source);
        let parts: Vec<_> = hits.into_iter().map(|r| &source[r]).collect();
        assert_eq!(parts, ["İ", "Ёлка"]);
        assert_eq!(Query::new("i \u{307}").spans("İ"), vec![0..2]);
        assert_eq!(Query::new("b c").spans("abc"), vec![1..2, 2..3]);
        assert_eq!(Query::new("bc ab").spans("abc"), vec![0..3]);
        assert!(Query::new("  ").spans(source).is_empty());
    }
}
