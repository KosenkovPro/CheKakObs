use super::*;
use std::ops::Range;
use vault::bases::Row;

fn fold(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

pub(super) struct Query(Vec<String>);

impl Query {
    pub(super) fn new(text: &str) -> Self {
        let mut words: Vec<_> = fold(text).split_whitespace().map(str::to_owned).collect();
        words.sort_unstable();
        words.dedup();
        Self(words)
    }

    pub(super) fn views(&self, doc: &Document) -> Vec<usize> {
        doc.views
            .iter()
            .enumerate()
            .filter_map(|(i, name)| {
                if self.0.is_empty() {
                    return Some(i);
                }
                let name = fold(name);
                self.0.iter().all(|word| name.contains(word)).then_some(i)
            })
            .collect()
    }

    pub(super) fn rows(&self, doc: &Document) -> Vec<usize> {
        let Ok(table) = &doc.table else {
            return Vec::new();
        };
        if self.0.is_empty() {
            return (0..table.rows.len()).collect();
        }
        table
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let mut fields = fold(&row.path);
                for text in row.group.iter().chain(&row.cells) {
                    fields.push('\n');
                    fields.push_str(&fold(text));
                }
                self.0.iter().all(|word| fields.contains(word)).then_some(i)
            })
            .collect()
    }

    // Keep the first occurrence of each term. Lowercasing can expand a
    // character (e.g. İ), so folded offsets cannot index the source directly.
    pub(super) fn spans(&self, text: &str) -> Vec<Range<usize>> {
        if self.0.is_empty() || text.is_empty() {
            return vec![];
        }
        let folded = fold(text);
        let mut hits: Vec<_> = self
            .0
            .iter()
            .filter_map(|word| {
                let start = folded.find(word)?;
                Some(start..start + word.len())
            })
            .collect();
        hits.sort_unstable_by_key(|r| r.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for hit in hits {
            if let Some(last) = merged.last_mut()
                && hit.start < last.end
            {
                last.end = last.end.max(hit.end);
            } else {
                merged.push(hit);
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
        if self.0.is_empty() || value.is_empty() {
            return false;
        }
        let text = fold(value);
        self.0.iter().any(|term| text.contains(term))
    }

    pub(super) fn row_hits(&self, row: &Row) -> Vec<serde_json::Value> {
        if self.0.is_empty() {
            return vec![];
        }
        let fields = std::iter::once(("path", None, &row.path))
            .chain(row.group.iter().map(|g| ("group", None, g)))
            .chain(
                row.cells
                    .iter()
                    .enumerate()
                    .map(|(i, c)| ("cell", Some(i), c)),
            );
        fields
            .flat_map(|(field, column, text)| {
                self.spans(text).into_iter().map(move |r| {
                    serde_json::json!({"field":field,"column":column,"start":r.start,"end":r.end})
                })
            })
            .take(65)
            .collect()
    }

    pub(super) fn label(&self, text: &str, color: Rgba) -> StyledText {
        let spans = self.spans(text);
        let focus = spans.first().map_or(0, |r| r.start);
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
            &text[left..right].replace(['\r', '\n', '\t'], " ")
        );
        if right < text.len() {
            shown.push('…')
        }
        StyledText::new(shown).with_highlights(
            spans.into_iter().take_while(|r| r.start < right).map(|r| {
                let start = r.start - left + prefix.len();
                let end = r.end.min(right) - left + prefix.len();
                (
                    start..end,
                    HighlightStyle {
                        background_color: Some(color.into()),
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
