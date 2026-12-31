//! Project a balanced Markdown selection for display only. In particular,
//! never use these ranges as replacement or source navigation coordinates.
use super::ReadingLine;
use std::ops::Range;

struct Fragment {
    text: String,
    runs: Vec<(Range<usize>, usize)>,
}

impl Fragment {
    fn parse(raw: &str, base: usize) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        let (source, comments) = crate::delimiters::project(raw);
        let defined = crate::defined_links::Defined::parse(&source);
        let visible = crate::references::mask_code(&source);
        let links = crate::web_links::clickable(&source, &visible, &defined);
        let out = crate::markup::visible_inline(raw, 0, &comments, links.as_slice(), false);
        if out.text == raw && out.source_map.is_empty() {
            return Some(Self {
                text: out.text,
                runs: vec![(0..raw.len(), base)],
            });
        }
        let mut next = 0;
        let mut runs = out.source_map;
        for (shown, offset) in &mut runs {
            if shown.start != next
                || shown.start >= shown.end
                || raw.get(*offset..offset.checked_add(shown.len())?)?
                    != out.text.get(shown.clone())?
            {
                return None;
            }
            next = shown.end;
            *offset = base.checked_add(*offset)?;
        }
        (next != 0 && next == out.text.len()).then_some(Self {
            text: out.text,
            runs,
        })
    }
}

impl ReadingLine {
    /// Require every displayed byte to point to the exact same source byte
    /// in both the standalone fragment and the current page. This rules out
    /// repeated captions, partially hidden markup and lookalike code blocks.
    pub fn project_markdown(
        lines: &[Self],
        base: usize,
        raw: &str,
    ) -> Option<Vec<(usize, Range<usize>)>> {
        if raw.len() > 64 * 1024 || raw.contains('\r') {
            return None;
        }
        let end = base.checked_add(raw.len())?;
        let mut fragments = Vec::new();
        let mut offset = base;
        for part in raw.split('\n') {
            if fragments.len() == 128 {
                return None;
            }
            fragments.push(Fragment::parse(part, offset)?);
            offset = offset.checked_add(part.len())?.checked_add(1)?;
        }
        let mut result = Vec::with_capacity(fragments.len());
        let mut run = 0;
        let mut first = None;
        for (row, line) in lines.iter().enumerate() {
            if line.depth != 0 || line.origin.is_none() {
                continue;
            }
            for (shown, start) in &line.source_map {
                let left = (*start).max(base);
                let right = start.checked_add(shown.len())?.min(end);
                if left >= right {
                    continue;
                }
                let fragment = fragments.get(result.len())?;
                let (mapped, at) = fragment.runs.get(run)?;
                let byte = shown.start.checked_add(left - start)?;
                let (index, from) = *first.get_or_insert((row, byte));
                if row != index
                    || left != *at
                    || right - left != mapped.len()
                    || byte != from.checked_add(mapped.start)?
                {
                    return None;
                }
                run += 1;
                if run == fragment.runs.len() {
                    let span = from..from.checked_add(fragment.text.len())?;
                    if line.text.get(span.clone())? != fragment.text {
                        return None;
                    }
                    result.push((row, span));
                    run = 0;
                    first = None;
                }
            }
        }
        (result.len() == fragments.len()).then_some(result)
    }
}
