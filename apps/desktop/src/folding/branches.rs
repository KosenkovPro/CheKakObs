use super::*;
use gpui_component::input::FoldRange;
use std::collections::BTreeMap;

pub(crate) type Changes = BTreeMap<usize, (bool, bool)>;

// Match set_folded_branch: only fully contained candidates inherit a rule.
// Newer branches mask older ones ending at or before their own end. Keeping
// the remaining ends strictly decreasing also handles crossing syntax ranges.
pub(crate) fn resolve(
    candidates: &[FoldRange],
    changes: &Changes,
    closed: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let mut branches: Vec<(usize, bool)> = Vec::new();
    let mut result = Vec::new();
    for range in candidates {
        let start = range.start_line;
        let end = range.end_line;
        while branches.last().is_some_and(|&(limit, _)| limit <= start) {
            branches.pop();
        }
        let value = if let Some(&(value, nested)) = changes.get(&start) {
            if nested {
                while branches.last().is_some_and(|&(limit, _)| limit <= end) {
                    branches.pop();
                }
                branches.push((end, value));
            }
            value
        } else {
            let at = branches.partition_point(|&(limit, _)| limit >= end);
            if at == 0 {
                closed(start)
            } else {
                branches[at - 1].1
            }
        };
        if value {
            result.push(start);
        }
    }
    result
}

fn cursor_changes(candidates: &[FoldRange], mut cursors: Vec<usize>, closed: bool) -> Changes {
    cursors.sort_unstable();
    cursors.dedup();
    let mut changes = Changes::new();
    let mut stack: Vec<&FoldRange> = Vec::new();
    let mut remaining = candidates.iter().peekable();
    for row in cursors {
        while let Some(range) = remaining.next_if(|r| r.start_line <= row) {
            stack.push(range);
        }
        while stack.last().is_some_and(|r| r.end_line <= row) {
            stack.pop();
        }
        if let Some(range) = stack.last() {
            changes.insert(range.start_line, (closed, true));
        }
    }
    changes
}

pub(crate) fn targets(
    editor: &EditorState,
    sections: Option<&[vault::SectionFold]>,
    closed: bool,
) -> Changes {
    let cursors = editor
        .selections()
        .into_iter()
        .filter_map(|(range, reversed)| {
            let caret = if reversed { range.start } else { range.end };
            let row = editor.text().byte_to_line_idx(caret, LineType::LF);
            if let Some(sections) = sections {
                let i = sections.partition_point(|h| h.body_row <= row);
                if let Some(h) = sections.get(i).filter(|h| h.row <= row) {
                    return (h.body_row < h.end).then_some(h.header_row);
                }
            }
            Some(row)
        })
        .collect();
    cursor_changes(editor.fold_candidates(), cursors, closed)
}

pub(super) fn at_cursors(
    editor: &mut EditorState,
    sections: Option<&[vault::SectionFold]>,
    closed: bool,
    cx: &mut Context<EditorState>,
) -> bool {
    let changes = targets(editor, sections, closed);
    let candidates = editor.fold_candidates();
    if changes.is_empty() {
        return false;
    }
    let selected = resolve(candidates, &changes, |row| {
        editor.display_map().is_folded_at(row)
    });
    editor.update_known_folds(selected, cx);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_exceptions_crossings_and_equal_ends() {
        let ranges = [
            (0, 20),
            (1, 8),
            (2, 6),
            (3, 6),
            (4, 10),
            (5, 7),
            (8, 15),
            (9, 15),
            (20, 25),
        ]
        .map(|(start, end)| FoldRange::new(start, end));
        let changes = Changes::from([
            (8, (false, true)),
            (2, (true, false)),
            (1, (false, true)),
            (0, (true, true)),
        ]);
        assert_eq!(
            resolve(&ranges, &changes, |row| row == 20),
            vec![0, 2, 4, 20]
        );
        let changes = cursor_changes(&ranges, vec![17, 3, 3, 21, 30], false);
        assert_eq!(changes.keys().copied().collect::<Vec<_>>(), vec![0, 3, 20]);
        assert!(resolve(&ranges, &changes, |_| true).is_empty());
    }
}
