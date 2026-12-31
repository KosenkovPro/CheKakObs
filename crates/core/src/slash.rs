//! Eligibility is tested against the unmodified UTF-8 editor buffer.
pub fn slash_position(text: &str, at: usize) -> bool {
    let Some(prefix) = text.get(..at) else {
        return false;
    };
    if prefix
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace())
    {
        return false;
    }
    prose_position(std::borrow::Cow::Borrowed(text), at)
}

fn prose_position(mut text: std::borrow::Cow<'_, str>, at: usize) -> bool {
    if !text.is_char_boundary(at) || crate::templates::check_body_position(&text, at).is_err() {
        return false;
    }
    // A probe puts an empty line inside a fence or an indented block into
    // the same code span that the actual typed character would occupy.
    let body_start = text.len() - crate::properties::body(&text).len();
    text.to_mut().insert(at, '/');
    let visible = crate::references::mask_code(&text);
    if visible.as_bytes()[at] != b'/' {
        return false;
    }
    body_start <= at
        && crate::delimiters::comment_markers(&visible[..at], body_start)
            .count()
            .is_multiple_of(2)
}

/// Automatic Markdown pairing acts on prose only. A single caret needs a probe
/// even between adjacent backticks. For sorted selections use one parse and
/// reject the entire batch if any selected text intersects a literal span.
pub fn markdown_pair_positions(source: String, ranges: &[std::ops::Range<usize>]) -> bool {
    if let [r] = ranges
        && r.is_empty()
    {
        return r.start == r.end && prose_position(std::borrow::Cow::Owned(source), r.start);
    }
    let text = source.as_str();
    let Some(first) = ranges.first() else {
        return false;
    };
    if crate::templates::check_body_position(text, first.start).is_err()
        || ranges
            .iter()
            .any(|r| r.is_empty() || text.get(r.clone()).is_none())
        || ranges.windows(2).any(|p| p[0].end > p[1].start)
    {
        return false;
    }
    let visible = if text.contains("%%") {
        crate::references::mask_code(text)
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let base = text.len() - crate::properties::body(text).len();
    let mut markers = crate::delimiters::comment_markers(&visible, base).peekable();
    let mut in_comment = false;
    for r in ranges {
        while markers.peek().is_some_and(|&n| n + 2 <= r.start) {
            markers.next();
            in_comment = !in_comment;
        }
        if in_comment || markers.peek().is_some_and(|&n| n < r.end) {
            return false;
        }
    }
    // Comparing a mask to the text would miss selected spaces inside code.
    let mut spans = crate::delimiters::protected(text).into_iter().peekable();
    for r in ranges {
        while spans.peek().is_some_and(|s| s.end <= r.start) {
            spans.next();
        }
        if spans.peek().is_some_and(|s| s.start < r.end) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_starts_utf8_spaces_and_document_boundaries() {
        for src in [
            "|",
            "|abc",
            "📝\n|",
            "я |текст",
            "* |",
            "а\t|",
            "---\nx: 1\n---\n|",
            "%% закрыто %% |",
        ] {
            let at = src.find('|').unwrap();
            assert!(slash_position(&src.replace('|', ""), at), "{src}");
        }
        for src in [
            "`код |тут`",
            "https:|",
            "dir|",
            "путь/|",
            "[[a|",
            "---\nx: |\n---\n",
            "---\n|",
            "%% пока |",
            "~~~\n|\n~~~",
            "    |",
        ] {
            let at = src.find('|').unwrap();
            assert!(!slash_position(&src.replace('|', ""), at), "{src}");
        }
        assert!(!slash_position("📝", 1));
        assert!(!slash_position("", 1));
    }
}
