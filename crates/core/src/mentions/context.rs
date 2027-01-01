use super::*;

// Keep only the next block in memory. Report pages visit occurrences in
// source order, including repeated aliases that start at the same offset.
pub(crate) fn paragraphs(text: &str) -> impl FnMut(&Range<usize>) -> Option<Range<usize>> + '_ {
    let body = properties::body(text);
    let offset = text.len() - body.len();
    let mut blocks = Parser::new_ext(body, pulldown_cmark::Options::ENABLE_TABLES)
        .into_offset_iter()
        .filter_map(move |(event, span)| {
            let Event::Start(tag) = event else {
                return None;
            };
            matches!(
                tag,
                Tag::Paragraph
                    | Tag::Heading { .. }
                    | Tag::Item
                    | Tag::TableCell
                    | Tag::CodeBlock(_)
                    | Tag::HtmlBlock
            )
            .then_some((
                offset + span.start..offset + span.end,
                matches!(tag, Tag::Item),
            ))
        })
        .peekable();
    let mut current = 0..0;
    move |hit| {
        while current.end <= hit.start {
            let (mut span, item) = blocks.next()?;
            // Tight lists lack a paragraph event. A parent item's text ends
            // before its first child, including a nested list or code block.
            if item && let Some((next, _)) = blocks.peek() {
                span.end = span.end.min(next.start);
            }
            current = span;
        }
        (current.start <= hit.start && hit.end <= current.end).then(|| current.clone())
    }
}

pub(super) fn contexts(
    text: &str,
    expanded: bool,
) -> impl FnMut(&Range<usize>) -> (String, String, bool) + '_ {
    let body = text.len() - properties::body(text).len();
    let mut blocks = expanded.then(|| paragraphs(text));
    move |hit| {
        if let Some(span) = blocks.as_mut().and_then(|next| next(hit)) {
            // Bound retained context per occurrence even for a single huge
            // paragraph. The checked fullParagraph action has no excerpt cap.
            let left = &text[span.start..hit.start];
            let right = &text[hit.end..span.end];
            let start = left.ceil_char_boundary(left.len().saturating_sub(4096));
            let end = right.floor_char_boundary(4096.min(right.len()));
            return (
                left[start..].into(),
                right[..end].into(),
                start > 0 || end < right.len(),
            );
        }
        let left = &text[if hit.start >= body { body } else { 0 }..hit.start];
        let right = &text[hit.end..];
        let start = left.char_indices().rev().nth(71).map_or(0, |(i, _)| i);
        let end = right.char_indices().nth(72).map_or(right.len(), |(i, _)| i);
        let before = left[start..]
            .rsplit(['\r', '\n'])
            .next()
            .unwrap_or_default();
        let after = right[..end].split(['\r', '\n']).next().unwrap_or_default();
        (before.into(), after.into(), expanded)
    }
}
