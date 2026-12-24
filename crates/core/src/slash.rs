//! Eligibility is tested against the unmodified UTF-8 editor buffer.
pub fn slash_position(text: &str, at: usize) -> bool {
    let Some(prefix) = text.get(..at) else {
        return false;
    };
    if prefix
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace())
        || crate::templates::check_body_position(text, at).is_err()
    {
        return false;
    }
    // A probe puts an empty line inside a fence or an indented block into
    // the same code span that the actual typed character would occupy.
    let mut probe = text.to_owned();
    probe.insert(at, '/');
    let visible = crate::references::mask_code(&probe);
    if visible.as_bytes()[at] != b'/' {
        return false;
    }
    let body_start = text.len() - crate::properties::body(text).len();
    body_start <= at
        && crate::delimiters::comment_markers(&visible[..at], body_start)
            .count()
            .is_multiple_of(2)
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
