mod brackets;
pub use brackets::BracketIndex;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

type Selection = (Range<usize>, bool);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Occurrence {
    Next,
    Previous,
    Skip,
    SkipPrevious,
    All,
    Primary,
    SplitLines,
    LineStarts,
    LineEnds,
    ReverseDirection,
    MatchBracket,
    ExpandBrackets,
}

const LIMIT: usize = 4096;

// Keep the fragment containing the active end primary. A trailing newline
// belongs to its preceding row and never adds a cursor on the next row.
fn line_targets(
    src: &str,
    selections: &[Selection],
    action: Occurrence,
) -> crate::Result<Vec<Selection>> {
    let mut result = Vec::new();
    let mut active = 0;
    for (i, (range, reversed)) in selections.iter().enumerate() {
        for at in [range.start, range.end] {
            if at > 0 && src[..at].ends_with('\r') && src[at..].starts_with('\n') {
                return Err("Граница выделения внутри переноса строки".into());
            }
        }
        let mut start = range.start;
        let text = &src[range.clone()];
        for part in text
            .split_inclusive('\n')
            .chain(text.is_empty().then_some(""))
        {
            if result.len() >= LIMIT {
                return Err("Больше 4096 позиций. Уменьшите выделение".into());
            }
            let content = part
                .strip_suffix("\r\n")
                .or_else(|| part.strip_suffix('\n'))
                .unwrap_or(part);
            let end = start + content.len();
            if i == 0 && !reversed {
                active = result.len();
            }
            result.push(match action {
                Occurrence::LineStarts => (start..start, false),
                Occurrence::LineEnds => (end..end, false),
                _ => (start..end, *reversed && end > start),
            });
            start += part.len();
        }
    }
    let primary = result.remove(active);
    result.sort_unstable_by_key(|(r, _)| r.start);
    if result.windows(2).any(|p| p[0].0.end >= p[1].0.start)
        || result
            .iter()
            .any(|(r, _)| r.start <= primary.0.end && r.end >= primary.0.start)
    {
        return Err("Выделения пересекаются или соприкасаются".into());
    }
    result.insert(0, primary);
    Ok(result)
}

/// Delete only the selected spans. Empty carets track earlier deletions,
/// but never cause a character or a complete line to be removed.
pub fn cut_selections(src: &str, selections: &[Selection]) -> crate::Result<crate::FormatEdit> {
    if selections.iter().all(|(r, _)| r.is_empty()) || selections.len() > LIMIT {
        return Err("Выберите текст не более чем в 4096 позициях".into());
    }
    let mut edits = Vec::with_capacity(selections.len());
    for (index, (range, _)) in selections.iter().enumerate() {
        src.get(range.clone()).ok_or("Недопустимое выделение")?;
        edits.push((range.clone(), String::new(), 0..0, index));
    }
    let edit = crate::formatting::combine(src, selections, edits)?;
    if !edit.body_only(src) {
        return Err("Вырезание затрагивает свойства заметки".into());
    }
    Ok(edit)
}

pub fn word_at(src: &str, at: usize) -> Option<Range<usize>> {
    if !src.is_char_boundary(at) {
        return None;
    }
    let line = src[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = src[at..].find('\n').map_or(src.len(), |i| at + i);
    let mut left = None;
    for (offset, word) in src[line..end].unicode_word_indices() {
        let start = line + offset;
        if start > at {
            break;
        }
        let range = start..start + word.len();
        if range.contains(&at) {
            return Some(range);
        }
        if range.end == at {
            left = Some(range);
        }
    }
    left
}

/// Byte offsets, primary first. Never return touching ranges because the
/// editor would merge them and change the effect of the next replacement.
pub fn select_occurrences(
    src: &str,
    selections: &[Selection],
    action: Occurrence,
) -> crate::Result<Vec<Selection>> {
    use Occurrence::*;
    let Some((primary, backwards)) = selections.first() else {
        return Err("Установите курсор в заметке".into());
    };
    if selections.iter().any(|(r, _)| src.get(r.clone()).is_none()) {
        return Err("Выделение изменилось".into());
    }
    if matches!(action, MatchBracket | ExpandBrackets) {
        return brackets::select(src, selections, action == MatchBracket);
    }
    if action == Primary {
        return Ok(vec![selections[0].clone()]);
    }
    if matches!(action, SplitLines | LineStarts | LineEnds) {
        return line_targets(src, selections, action);
    }
    if action == ReverseDirection {
        return Ok(selections
            .iter()
            .map(|(r, rev)| (r.clone(), !rev && !r.is_empty()))
            .collect());
    }
    let mut ranges = selections.to_vec();
    if primary.is_empty() {
        let word = word_at(src, primary.start)
            .ok_or("Выделите фрагмент или установите курсор на слово")?;
        ranges[0] = (word, false);
    }
    let active = ranges[0].0.clone();
    let needle = &src[active.clone()];
    let mut occupied: Vec<_> = ranges.iter().map(|(r, _)| r.clone()).collect();
    occupied.sort_unstable_by_key(|r| r.start);
    if occupied.windows(2).any(|p| p[0].end >= p[1].start) {
        return Err("Выделения пересекаются или соприкасаются".into());
    }
    if primary.is_empty() && action != All {
        return Ok(ranges);
    }
    if action == All {
        // Anchor both scans on the active match, even for overlapping patterns.
        let mut result = vec![ranges[0].clone()];
        for start in src[..active.start]
            .rmatch_indices(needle)
            .map(|(i, _)| i)
            .chain(
                src[active.end..]
                    .match_indices(needle)
                    .map(|(i, _)| active.end + i),
            )
        {
            if result.len() >= LIMIT {
                return Err("Больше 4096 совпадений. Уточните выделение".into());
            }
            result.push((start..start + needle.len(), *backwards));
        }
        result[1..].sort_unstable_by_key(|(r, _)| r.start);
        let mut end = None;
        for (r, _) in &result[1..] {
            if end == Some(r.start) || r.end == active.start || r.start == active.end {
                return Err("Соседние совпадения сольются. Уточните выделение".into());
            }
            end = Some(r.end);
        }
        return Ok(result);
    }
    let replace_primary = matches!(action, Skip | SkipPrevious);
    if ranges.len() >= LIMIT && !replace_primary {
        return Err("Достигнут предел в 4096 выделений".into());
    }
    // Search only free gaps. Filtering non-overlapping matches after a
    // global scan can hide a valid "aa" after an occupied "aa" in "aaaaa".
    let previous = matches!(action, Previous | SkipPrevious);
    let pivot = occupied.partition_point(|r| r.start < active.start);
    let gaps = occupied.len() + 1;
    let found = (0..gaps).find_map(|step| {
        let i = if previous {
            (pivot + gaps - step) % gaps
        } else {
            (pivot + 1 + step) % gaps
        };
        // The old primary disappears on a skip. Its neighbours may touch
        // it, but must still remain separate from every retained selection.
        let start = if i == 0 {
            0
        } else {
            let at = occupied[i - 1].end;
            if replace_primary && i == pivot + 1 {
                at
            } else {
                at + src[at..].chars().next()?.len_utf8()
            }
        };
        let end = if i == occupied.len() {
            src.len()
        } else {
            let at = occupied[i].start;
            if replace_primary && i == pivot {
                at
            } else {
                at - src[..at].chars().next_back()?.len_utf8()
            }
        };
        let gap = src.get(start..end)?;
        let offset = if previous {
            gap.rfind(needle)
        } else {
            gap.find(needle)
        }?;
        Some(start + offset)
    });
    let start = found.ok_or("Других отдельных совпадений нет")?;
    if !replace_primary {
        ranges.push(ranges[0].clone());
    }
    ranges[0] = (start..start + needle.len(), *backwards);
    ranges[1..].sort_unstable_by_key(|(r, _)| r.start);
    Ok(ranges)
}

#[cfg(test)]
mod skip_tests {
    use super::{Occurrence::*, select_occurrences};

    #[test]
    fn skipping_can_touch_the_discarded_range_but_not_retained_ranges() {
        let src = "ёжёж 👋 ёж";
        let last = src.rfind("ёж").unwrap();
        let other = (last..src.len(), false);
        let before = [(0..4, true), other.clone()];
        let after = [(4..8, true), other];
        assert_eq!(select_occurrences(src, &before, Skip).unwrap(), after);
        assert_eq!(
            select_occurrences(src, &after, SkipPrevious).unwrap(),
            before
        );
        assert_eq!(
            select_occurrences(src, &before, SkipPrevious).unwrap(),
            after
        );
        assert_eq!(select_occurrences(src, &after, Skip).unwrap(), before);
        assert!(select_occurrences(src, &before, Next).is_err());
        let blocked = [(0..1, false), (3..4, true)];
        for action in [Skip, SkipPrevious] {
            assert!(select_occurrences("x xx", &blocked, action).is_err());
        }
    }

    #[test]
    fn backward_skip_selects_word_then_wraps_without_adding_cursors() {
        let src = "cat cat cat";
        let first = select_occurrences(src, &[(1..1, false)], SkipPrevious).unwrap();
        assert_eq!(first, [(0..3, false)]);
        let last = select_occurrences(src, &first, SkipPrevious).unwrap();
        assert_eq!(last, [(8..11, false)]);
        assert_eq!(select_occurrences(src, &last, Skip).unwrap(), first);
    }
}
