use std::ops::Range;

/// Collapse line breaks and runs of whitespace without changing Markdown punctuation.
pub fn flat_text(text: &str) -> String {
    let mut result = String::new();
    for word in text.split_whitespace() {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(word);
    }
    result
}

pub fn block_query(text: &str) -> String {
    flat_text(text).to_lowercase().replace('ё', "е")
}

/// Map the first literal hit back to source bytes, including lowercase expansions.
/// Input is already flattened. Keep indices in the original spelling, not the folded copy.
pub fn block_hit(text: &str, needle: &str) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let lower = text.to_lowercase().replace('ё', "е");
    let start = lower.find(needle)?;
    let end = start + needle.len();
    let mut folded = lower.char_indices();
    let mut first = None;
    for (pos, ch) in text.char_indices() {
        for _ in ch.to_lowercase() {
            let (at, c) = folded.next()?;
            if at == start {
                first = Some(pos);
            }
            if at + c.len_utf8() == end {
                return Some(first?..pos + ch.len_utf8());
            }
        }
    }
    None
}

/// Return only matching previews. The range is relative to the displayed UTF-8 string.
pub fn block_excerpt(
    flat: &str,
    needle: &str,
    limit: usize,
) -> Option<(String, Option<Range<usize>>)> {
    let hit = if needle.is_empty() {
        None
    } else {
        Some(block_hit(flat, needle)?)
    };
    let start = hit
        .as_ref()
        .and_then(|r| flat[..r.start].char_indices().rev().nth(11))
        .map_or(0, |(i, _)| i);
    let end = flat[start..]
        .char_indices()
        .nth(limit)
        .map_or(flat.len(), |(i, _)| start + i);
    let mut shown = if start > 0 {
        String::from("…")
    } else {
        String::new()
    };
    let shift = shown.len();
    shown.push_str(&flat[start..end]);
    if end < flat.len() {
        shown.push('…');
    }
    let mark = hit
        .filter(|r| r.start < end)
        .map(|r| r.start - start + shift..r.end.min(end) - start + shift);
    Some((shown, mark))
}
