use super::{LIMIT, Selection};
use crate::Result;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

// Emit innermost pairs first, in increasing order of their closing offsets.
// Keep code and math in separate stacks so a literal ")" cannot close prose.
fn scan(src: &str, from: usize, mut emit: impl FnMut(usize, usize)) -> Result<()> {
    let body = &src[from..];
    let mut plain = Vec::new();
    let mut segment = |range: Range<usize>, stack: &mut Vec<(u8, usize)>| -> Result<()> {
        let mut escaped = false;
        for (i, &b) in body.as_bytes()[range.clone()].iter().enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            let at = from + range.start + i;
            match b {
                b'\\' => escaped = true,
                b'(' | b'[' | b'{' => {
                    if stack.len() >= LIMIT {
                        return Err("Слишком глубокая вложенность скобок".into());
                    }
                    stack.push((b, at));
                }
                b')' | b']' | b'}' => match stack.pop() {
                    Some((open, start))
                        if matches!((open, b), (b'(', b')') | (b'[', b']') | (b'{', b'}')) =>
                    {
                        emit(start, at)
                    }
                    _ => stack.clear(),
                },
                _ => {}
            }
        }
        Ok(())
    };
    if !body.contains(['`', '$', '\t']) && !body.contains("~~~") && !body.contains("    ") {
        return segment(0..body.len(), &mut plain);
    }
    let mut cursor = 0;
    for (event, span) in Parser::new_ext(body, Options::ENABLE_MATH).into_offset_iter() {
        if span.start < cursor
            || !matches!(
                event,
                Event::Code(_)
                    | Event::InlineMath(_)
                    | Event::DisplayMath(_)
                    | Event::Start(Tag::CodeBlock(_))
            )
        {
            continue;
        }
        segment(cursor..span.start, &mut plain)?;
        cursor = span.end;
        segment(span, &mut Vec::new())?;
    }
    segment(cursor..body.len(), &mut plain)
}

/// Optional, bounded index for passive highlighting. Explicit commands
/// continue to scan on demand when a large note exceeds the display budget.
pub struct BracketIndex(Vec<(u32, u32)>);

impl BracketIndex {
    pub fn build(src: &str) -> Option<Self> {
        const MAX_ENDPOINTS: usize = 131_072;
        if src.len() > 2 * 1024 * 1024 {
            return None;
        }
        let from = crate::note_body_start(src)?;
        let mut endpoints = Vec::new();
        if src[from..].contains(['(', '[', '{']) {
            scan(src, from, |open, close| {
                if endpoints.len() <= MAX_ENDPOINTS {
                    endpoints.push((open as u32, close as u32));
                    endpoints.push((close as u32, open as u32));
                }
            })
            .ok()?;
        }
        if endpoints.len() > MAX_ENDPOINTS {
            return None;
        }
        endpoints.sort_unstable_by_key(|&(pos, _)| pos);
        Some(Self(endpoints))
    }

    /// Complete pairs containing the cursor (including either delimiter),
    /// starting with the innermost. Offsets refer to the indexed source.
    pub fn enclosing(&self, cursor: usize) -> impl Iterator<Item = Range<usize>> + '_ {
        let end = self.0.partition_point(|&(at, _)| at as usize <= cursor);
        self.0[..end].iter().rev().filter_map(move |&(a, b)| {
            (a < b && cursor <= b as usize).then_some(a as usize..b as usize + 1)
        })
    }

    /// Find a matched delimiter on this line and return its partner.
    pub fn partner_from(&self, line: Range<usize>) -> Option<usize> {
        let i = self
            .0
            .partition_point(|&(at, _)| (at as usize) < line.start);
        let &(at, other) = self.0.get(i)?;
        ((at as usize) < line.end).then_some(other as usize)
    }

    /// Byte positions of the bracket next to the cursor and its partner.
    pub fn at(&self, cursor: usize) -> Option<(usize, usize)> {
        adjacent(cursor, |pos| {
            let key = u32::try_from(pos).ok()?;
            let i = self.0.binary_search_by_key(&key, |&(p, _)| p).ok()?;
            Some(self.0[i].1 as usize)
        })
    }
}

fn adjacent(at: usize, lookup: impl Fn(usize) -> Option<usize>) -> Option<(usize, usize)> {
    if let Some(other) = lookup(at) {
        return Some((at, other));
    }
    let left = at.checked_sub(1)?;
    Some((left, lookup(left)?))
}

fn expand(src: &str, from: usize, selections: &[Selection]) -> Result<Vec<Selection>> {
    let mut order: Vec<_> = (0..selections.len()).collect();
    order.sort_unstable_by_key(|&i| selections[i].0.end);
    let mut waiting = order.into_iter().peekable();
    let mut active = BTreeSet::new();
    let mut result = selections.to_vec();
    scan(src, from, |open, close| {
        while let Some(i) = waiting.next_if(|&i| selections[i].0.end <= close + 1) {
            active.insert((selections[i].0.start, i));
        }
        let mut done = Vec::new();
        for &(start, i) in active.range((open, 0)..) {
            let (r, _) = &selections[i];
            let outer = open..close + 1;
            // At the boundary in [label](url) prefer the following pair.
            if *r == outer
                || (start > close && matches!(src.as_bytes().get(start), Some(b'(' | b'[' | b'{')))
            {
                continue;
            }
            let inner = open + 1..close;
            result[i].0 = if start > open && r.end <= close && *r != inner {
                inner
            } else {
                outer
            };
            done.push((start, i));
        }
        for item in done {
            active.remove(&item);
        }
    })?;
    if waiting.next().is_some() || !active.is_empty() {
        return Err("Нет охватывающей пары скобок для каждого выделения".into());
    }
    Ok(result)
}

fn jump(src: &str, from: usize, selections: &[Selection]) -> Result<Vec<Selection>> {
    let mut pairs = BTreeMap::new();
    let heads: Vec<_> = selections
        .iter()
        .map(|(r, rev)| if *rev { r.start } else { r.end })
        .collect();
    for &at in &heads {
        pairs.insert(at, None);
        if at > from {
            pairs.insert(at - 1, None);
        }
    }
    scan(src, from, |open, close| {
        if let Some(target) = pairs.get_mut(&open) {
            *target = Some(close);
        }
        if let Some(target) = pairs.get_mut(&close) {
            *target = Some(open);
        }
    })?;
    heads
        .into_iter()
        .map(|at| {
            // Prefer the bracket under the caret. Land on the same side of the
            // pair (inside or outside), including the closing bracket at EOF.
            let (bracket, other) = adjacent(at, |p| pairs.get(&p).copied().flatten())
                .ok_or("Поместите каждый курсор рядом с парной скобкой")?;
            let target = other + usize::from(bracket == at);
            Ok((target..target, false))
        })
        .collect()
}

pub(super) fn select(src: &str, selections: &[Selection], jumping: bool) -> Result<Vec<Selection>> {
    let from = crate::note_body_start(src).ok_or("Проверьте границы свойств заметки")?;
    if selections.len() > LIMIT || selections.iter().any(|(r, _)| r.start < from) {
        return Err("Выберите до 4096 позиций в тексте ниже свойств".into());
    }
    let result = if jumping {
        jump(src, from, selections)?
    } else {
        expand(src, from, selections)?
    };
    let mut sorted: Vec<_> = result.iter().map(|(r, _)| r).collect();
    sorted.sort_unstable_by_key(|r| r.start);
    if sorted.windows(2).any(|p| p[0].end >= p[1].start) {
        return Err("Выделения пересекаются или соприкасаются".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use crate::{Occurrence::*, select_occurrences};

    #[test]
    fn passive_pairs_agree_with_navigation_at_every_scalar_boundary() {
        let text = "---\ntags: [skip]\n---\n😀 [[имя]] [я](url) ( \x60)\x60 {т} ) \\[";
        let index = super::BracketIndex::build(text).unwrap();
        assert_eq!(index.at(text.find('[').unwrap()), None);
        let boundary = text.find("(url)").unwrap();
        assert_eq!(index.at(boundary), Some((boundary, boundary + 4)));
        for at in text.char_indices().map(|(i, _)| i).chain([text.len()]) {
            let jump = select_occurrences(text, &[(at..at, false)], MatchBracket);
            match index.at(at) {
                Some((here, other)) => {
                    let target = other + usize::from(at == here);
                    assert_eq!(jump.unwrap(), vec![(target..target, false)]);
                }
                None => assert!(jump.is_err()),
            }
        }
        let dense = "()".repeat(65_537);
        assert!(super::BracketIndex::build(&dense).is_none());
        assert_eq!(
            select_occurrences(&dense, &[(0..0, false)], MatchBracket).unwrap(),
            vec![(2..2, false)]
        );
    }

    #[test]
    fn nested_wiki_expansion_preserves_direction_and_primary() {
        let src = "x (a) [[имя]]";
        let start = src.find("имя").unwrap();
        let end = start + "имя".len();
        let result = select_occurrences(
            src,
            &[(start..start + 2, true), (3..3, false)],
            ExpandBrackets,
        )
        .unwrap();
        assert_eq!(result, vec![(start..end, true), (3..4, false)]);
        let inner = select_occurrences(src, &result[..1], ExpandBrackets).unwrap();
        assert_eq!(inner, vec![(start - 1..end + 1, true)]);
        let outer = select_occurrences(src, &inner, ExpandBrackets).unwrap();
        assert_eq!(outer, vec![(start - 2..end + 2, true)]);
        assert!(select_occurrences(src, &outer, ExpandBrackets).is_err());
    }

    #[test]
    fn bracket_jumps_isolate_markdown_and_respect_escapes() {
        let src = "---\r\nkey: [a]\r\n---\r\n(😀 \\) ".to_owned() + "\x60) [code]\x60 $)$ )";
        let open = src.find('(').unwrap();
        let code = src.find("[code]").unwrap();
        let end = src.len();
        let result = select_occurrences(
            &src,
            &[(open..open + 1, true), (code..code, false)],
            MatchBracket,
        )
        .unwrap();
        assert_eq!(result, vec![(end..end, false), (code + 6..code + 6, false)]);
        assert_eq!(
            select_occurrences(&src, &[(end..end, false)], MatchBracket).unwrap(),
            vec![(open..open, false)]
        );
        let yaml = src.find('[').unwrap();
        assert!(select_occurrences(&src, &[(yaml..yaml, false)], MatchBracket).is_err());
        let escaped = src.find("\\)").unwrap() + 1;
        assert!(select_occurrences(&src, &[(escaped..escaped, false)], MatchBracket).is_err());
    }

    #[test]
    fn bracket_commands_reject_partial_or_merged_results() {
        assert!(
            select_occurrences("(abc)", &[(1..1, false), (3..3, false)], ExpandBrackets).is_err()
        );
        assert!(
            select_occurrences("(abc) x", &[(0..0, false), (7..7, false)], MatchBracket).is_err()
        );
        assert!(select_occurrences("([)]", &[(0..0, false)], MatchBracket).is_err());
        assert_eq!(
            select_occurrences("[a](url)", &[(3..3, false)], ExpandBrackets).unwrap(),
            vec![(3..8, false)]
        );
    }
}
