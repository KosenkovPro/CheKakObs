use super::{FormatEdit, LineAction, Range, Result};

/// Each distinct block is independent. A single replacement retains the
/// untouched gaps and gives the editor just one undo step.
pub(super) fn apply(
    src: &str,
    starts: &[usize],
    blocks: &[(usize, usize, usize, bool)],
    selections: &[(Range<usize>, bool)],
    action: LineAction,
) -> Result<FormatEdit> {
    use LineAction::*;
    let begin = starts[blocks[0].0];
    let mut cursor = begin;
    let mut text = String::new();
    let mut mapped = Vec::with_capacity(blocks.len());
    for &(first, last, index, reversed) in blocks {
        if first == last {
            return Err("Выделите несколько строк для преобразования".into());
        }
        text.push_str(&src[cursor..starts[first]]);
        let lo = begin + text.len();
        let mut rows = Vec::with_capacity(last - first + 1);
        let mut separators = Vec::with_capacity(last - first);
        for row in first..=last {
            let after = starts.get(row + 1).copied().unwrap_or(src.len());
            let raw = &src[starts[row]..after];
            let line = raw
                .strip_suffix("\r\n")
                .or_else(|| raw.strip_suffix('\n'))
                .unwrap_or(raw);
            rows.push(line);
            cursor = starts[row] + line.len();
            if row != last {
                separators.push(&src[cursor..after]);
            }
        }
        let mut caret = None;
        if action == JoinLines {
            // Preserve the outer indentation and trailing Markdown hard break.
            let mut gap = false;
            for (i, row) in rows.iter().enumerate() {
                let mut part = *row;
                if i != 0 {
                    part = part.trim_start_matches([' ', '\t']);
                }
                if i + 1 != rows.len() {
                    part = part.trim_end_matches([' ', '\t']);
                }
                if gap && !part.is_empty() {
                    text.push(' ');
                }
                text.push_str(part);
                gap |= !part.is_empty();
                if i == 0 && selections[index].0.is_empty() {
                    caret = Some(begin + text.len());
                }
            }
        } else {
            match action {
                ReverseLines => rows.reverse(),
                SortLinesAsc => rows.sort_by_cached_key(|line| line.to_lowercase()),
                SortLinesDesc => {
                    rows.sort_by_cached_key(|line| std::cmp::Reverse(line.to_lowercase()))
                }
                UniqueLines => {
                    let mut seen = std::collections::HashSet::new();
                    rows.retain(|line| seen.insert(*line));
                }
                _ => unreachable!(),
            }
            for (i, line) in rows.into_iter().enumerate() {
                if i != 0 {
                    text.push_str(separators[i - 1]);
                }
                text.push_str(line);
            }
        }
        let selection = match caret {
            Some(at) => (at..at, false),
            None => (lo..begin + text.len(), reversed),
        };
        mapped.push((index, selection));
    }
    mapped.sort_unstable_by_key(|(index, _)| *index);
    let edit = FormatEdit {
        range: begin..cursor,
        text,
        selections: mapped.into_iter().map(|(_, selection)| selection).collect(),
    };
    if !edit.body_only(src) {
        return Err("Преобразование строк затрагивает свойства заметки".into());
    }
    Ok(edit)
}
