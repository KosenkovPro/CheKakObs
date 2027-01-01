//! One edit per delimiter pair, including all selections inside it.
use super::*;

const CROSSING: &str = "Области форматирования пересекаются";
const COMPLEX: &str = "Выделите весь фрагмент со сложной разметкой";

pub(super) fn remove(
    src: &str,
    span: &Span,
    mut targets: Vec<(usize, Range<usize>)>,
    spans: &[Span],
) -> Result<Group> {
    targets.sort_by_key(|(_, r)| r.start);
    if targets.windows(2).any(|p| p[0].1.end > p[1].1.start) {
        return Err(CROSSING.into());
    }
    let mut group = Group {
        outer: span.outer.clone(),
        text: String::new(),
        positions: Vec::with_capacity(targets.len()),
    };
    if targets
        .iter()
        .any(|(_, r)| r.is_empty() || *r == span.outer || *r == span.inner)
    {
        group.text = src[span.inner.clone()].to_owned();
        for (index, r) in targets {
            let selected = if r == span.outer {
                0..group.text.len()
            } else {
                r.start - span.inner.start..r.end - span.inner.start
            };
            group.positions.push((index, selected));
        }
        return Ok(group);
    }
    // Highlight is parsed separately from CommonMark. A crossing pair
    // cannot be split by closing and reopening a nested stack.
    if spans.iter().any(|other| {
        overlaps(&span.outer, &other.outer)
            && ((span.outer.start < other.outer.start && span.outer.end < other.outer.end)
                || (other.outer.start < span.outer.start && other.outer.end < span.outer.end))
    }) {
        return Err(COMPLEX.into());
    }
    let mut nested: Vec<_> = spans
        .iter()
        .filter(|s| span.inner.start <= s.outer.start && s.outer.end <= span.inner.end)
        .collect();
    nested.sort_by_key(|s| (s.outer.start, std::cmp::Reverse(s.outer.end)));
    let mut cursor = span.inner.start;
    for (index, target) in targets {
        // Keep adjacent nested delimiters with their first and last glyphs.
        let mut cut = target.clone();
        for child in nested.iter().rev() {
            if child.inner.start == cut.start {
                cut.start = child.outer.start;
            }
            if child.inner.end == cut.end {
                cut.end = child.outer.end;
            }
        }
        if cut.start < cursor {
            return Err(CROSSING.into());
        }
        fragment(src, span, &nested, cursor..cut.start, true, &mut group.text)?;
        let offset = fragment(src, span, &nested, cut.clone(), false, &mut group.text)?;
        let start = offset + (target.start - cut.start);
        group.positions.push((index, start..start + target.len()));
        cursor = cut.end;
    }
    fragment(
        src,
        span,
        &nested,
        cursor..span.inner.end,
        true,
        &mut group.text,
    )?;
    Ok(group)
}

// Reopen nested styles crossing the left boundary, then close those crossing
// the right boundary in reverse order. Copy complete nested spans verbatim.
fn fragment(
    src: &str,
    span: &Span,
    nested: &[&Span],
    range: Range<usize>,
    styled: bool,
    out: &mut String,
) -> Result<usize> {
    let raw = &src[range.clone()];
    let text = raw.trim();
    if text.is_empty() {
        let pos = out.len();
        out.push_str(raw);
        return Ok(pos);
    }
    let leading = raw.len() - raw.trim_start().len();
    let from = range.start + leading;
    let to = from + text.len();
    let prefix = &raw[..leading];
    let suffix = &raw[leading + text.len()..];
    if raw.contains(['\n', '\r'])
        || src[..from]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count()
            % 2
            == 1
    {
        return Err(COMPLEX.into());
    }
    if span.style != Format::Code && text.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
    {
        return Err(COMPLEX.into());
    }
    out.push_str(prefix);
    if span.style == Format::Code {
        let start = out.len();
        if styled {
            let mark = marker(Format::Code, text);
            let pad = if text.starts_with('`') || text.ends_with('`') {
                " "
            } else {
                ""
            };
            out.push_str(&mark);
            out.push_str(pad);
            out.push_str(text);
            out.push_str(pad);
            out.push_str(&mark);
        } else {
            if text.contains('`') {
                return Err(COMPLEX.into());
            }
            out.push_str(text);
        }
        out.push_str(suffix);
        return Ok(start);
    }
    let mark = &src[span.outer.start..span.inner.start];
    if styled {
        if mark.starts_with('_')
            && ((range.start > span.inner.start && prefix.is_empty())
                || (range.end < span.inner.end && suffix.is_empty()))
        {
            return Err("Для подчёркиваний выделите целые слова".into());
        }
        out.push_str(mark);
    }
    for child in nested {
        if child.outer.start < from && from < child.outer.end {
            if from <= child.inner.start || from >= child.inner.end || child.style == Format::Code {
                return Err(COMPLEX.into());
            }
            out.push_str(&src[child.outer.start..child.inner.start]);
        }
    }
    let offset = out.len();
    out.push_str(text);
    for child in nested.iter().rev() {
        if child.outer.start < to && to < child.outer.end {
            if to <= child.inner.start || to >= child.inner.end || child.style == Format::Code {
                return Err(COMPLEX.into());
            }
            out.push_str(&src[child.inner.end..child.outer.end]);
        }
    }
    if styled {
        out.push_str(mark);
    }
    out.push_str(suffix);
    Ok(offset)
}
