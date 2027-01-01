use super::*;
use std::ops::Range;

// The parser emits ranges in display order. Text widgets may contain just
// one cell or the part of a paragraph between two embedded objects.
fn ranges(
    formats: &[(Range<usize>, vault::Format)],
    span: Range<usize>,
) -> impl Iterator<Item = Range<usize>> + '_ {
    let first = formats.partition_point(|(range, _)| range.end <= span.start);
    formats[first..]
        .iter()
        .take_while(move |(range, _)| range.start < span.end)
        .filter_map(move |(range, kind)| {
            if *kind != vault::Format::Code {
                return None;
            }
            let start = range.start.max(span.start);
            let end = range.end.min(span.end);
            (start < end).then(|| start - span.start..end - span.start)
        })
}

pub(super) fn styled(
    text: StyledText,
    formats: &[(Range<usize>, vault::Format)],
    span: Range<usize>,
) -> StyledText {
    let mut code = ranges(formats, span).peekable();
    if code.peek().is_none() {
        return text;
    }
    let family = crate::fonts::mono();
    text.with_font_family_overrides(code.map(|range| (range, family.into())))
}

// Table measurement and Live Preview cards shape explicit runs. Their
// highlight boundaries already include each code span, even inside links.
pub(crate) fn apply(runs: &mut [TextRun], formats: &[(Range<usize>, vault::Format)], len: usize) {
    let mut code = ranges(formats, 0..len).peekable();
    let mut start = 0;
    for run in runs {
        while code.peek().is_some_and(|range| range.end <= start) {
            code.next();
        }
        let Some(range) = code.peek() else { break };
        let end = start + run.len;
        if range.start <= start && end <= range.end {
            run.font.family = crate::fonts::mono().into();
            run.font.fallbacks = Some(crate::fonts::Family::Code.fallbacks());
        }
        start = end;
    }
}
