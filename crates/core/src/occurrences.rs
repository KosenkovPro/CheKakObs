use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

type Selection = (Range<usize>, bool);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Occurrence {
    Next,
    Previous,
    Skip,
    All,
    Primary,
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
    const LIMIT: usize = 4096;
    let Some((primary, backwards)) = selections.first() else {
        return Err("Установите курсор в заметке".into());
    };
    if selections.iter().any(|(r, _)| src.get(r.clone()).is_none()) {
        return Err("Выделение изменилось".into());
    }
    if action == Primary {
        return Ok(vec![selections[0].clone()]);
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
    if ranges.len() >= LIMIT && action != Skip {
        return Err("Достигнут предел в 4096 выделений".into());
    }
    // Search only free gaps. Filtering non-overlapping matches after a
    // global scan can hide a valid "aa" after an occupied "aa" in "aaaaa".
    let previous = action == Previous;
    let pivot = occupied.partition_point(|r| r.start < active.start);
    let gaps = occupied.len() + 1;
    let found = (0..gaps).find_map(|step| {
        let i = if previous {
            (pivot + gaps - step) % gaps
        } else {
            (pivot + 1 + step) % gaps
        };
        let start = if i == 0 {
            0
        } else {
            let at = occupied[i - 1].end;
            at + src[at..].chars().next()?.len_utf8()
        };
        let end = if i == occupied.len() {
            src.len()
        } else {
            let at = occupied[i].start;
            at - src[..at].chars().next_back()?.len_utf8()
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
    if action != Skip {
        ranges.push(ranges[0].clone());
    }
    ranges[0] = (start..start + needle.len(), *backwards);
    ranges[1..].sort_unstable_by_key(|(r, _)| r.start);
    Ok(ranges)
}
