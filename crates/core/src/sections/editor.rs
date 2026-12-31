use crate::{FormatEdit, Heading, Result, lines, outline};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionAction {
    Previous,
    Next,
    Parent,
    PreviousSibling,
    NextSibling,
    Select,
    SelectBody,
    Promote,
    Demote,
    MoveUp,
    MoveDown,
}

impl SectionAction {
    pub fn changes_text(self) -> bool {
        matches!(
            self,
            Self::Promote | Self::Demote | Self::MoveUp | Self::MoveDown
        )
    }
}

// GPUI merges adjacent selections. Accept a merged range only when it
// covers complete siblings of the same level under the same parent.
pub(super) fn mark_sections(
    headings: &[Heading],
    offset: &impl Fn(usize) -> usize,
    i: usize,
    range: &Range<usize>,
    chosen: &mut [bool],
) -> Result<()> {
    chosen[i] = true;
    let h = &headings[i];
    let mut end = h.end;
    if range.end <= offset(end) {
        return Ok(());
    }
    if range.start != offset(h.row) {
        return Err("Выделите соседние разделы целиком".into());
    }
    while offset(end) < range.end {
        let j = headings.partition_point(|p| p.row < end);
        let next = headings
            .get(j)
            .ok_or("Выделение выходит за границы разделов")?;
        if next.depth != h.depth || next.level != h.level {
            return Err("Выберите разделы одного уровня".into());
        }
        chosen[j] = true;
        end = next.end;
    }
    if range.end != offset(end) {
        return Err("Выделите соседние разделы целиком".into());
    }
    Ok(())
}

pub fn edit_section(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: SectionAction,
) -> Result<FormatEdit> {
    edit_section_with_order(src, selections, action).map(|(edit, _)| edit)
}

/// Rotations are in application order, with children before their ancestors.
/// Navigation and level changes preserve all outline indices.
pub fn edit_section_with_order(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: SectionAction,
) -> Result<(FormatEdit, Vec<super::SectionOrder>)> {
    use SectionAction::*;
    if selections.is_empty() {
        return Err("Не найден курсор".into());
    }
    let headings = outline(src);
    let mut starts = vec![0];
    starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
    let offset = |row: usize| starts.get(row).copied().unwrap_or(src.len());
    if matches!(action, MoveUp | MoveDown) {
        return super::reorder::reorder(src, selections, &headings, offset, action == MoveUp);
    }
    // Build backwards targets once. Scanning every preceding sibling for
    // every cursor can otherwise be quadratic on a long flat outline.
    let mut backwards = Vec::new();
    if matches!(action, Parent | PreviousSibling) {
        let mut stack: Vec<&Heading> = Vec::new();
        for h in &headings {
            while stack.last().is_some_and(|p| match action {
                Parent => p.level >= h.level,
                _ => p.depth > h.depth,
            }) {
                stack.pop();
            }
            backwards.push(
                stack
                    .last()
                    .copied()
                    .filter(|p| action == Parent || (p.depth == h.depth && p.level == h.level)),
            );
            if action == PreviousSibling && stack.last().is_some_and(|p| p.depth == h.depth) {
                stack.pop();
            }
            stack.push(h);
        }
    }
    let mut destinations = Vec::new();
    let mut roots = vec![false; headings.len()];
    let mut anchors = Vec::new();
    for (range, _) in selections {
        src.get(range.clone())
            .ok_or("Положение курсора изменилось")?;
        let row = starts.partition_point(|&start| start <= range.start) - 1;
        let after = headings.partition_point(|h| h.row <= row);
        let go = |h: Option<&Heading>| -> Result<Range<usize>> {
            let start = offset(h.ok_or("В этом направлении нет заголовка")?.row);
            Ok(start..start)
        };
        if action == Next {
            destinations.push(go(headings.get(after))?);
            continue;
        }
        let i = after.checked_sub(1).ok_or("Перед курсором нет заголовка")?;
        let h = &headings[i];
        let section = offset(h.row)..offset(h.end);
        let dest = match action {
            Previous => go(if row == h.row {
                i.checked_sub(1).map(|j| &headings[j])
            } else {
                Some(h)
            })?,
            Parent | PreviousSibling => go(backwards[i])?,
            NextSibling => go(headings
                .get(headings.partition_point(|p| p.row < h.end))
                .filter(|p| p.depth == h.depth && p.level == h.level))?,
            Select | SelectBody => {
                // A previous multi-selection may have been coalesced by GPUI.
                // Follow exact subtree boundaries, never copy a partial neighbour.
                let mut current = h;
                loop {
                    let end = offset(current.end);
                    let start = if action == Select {
                        offset(current.row)
                    } else {
                        offset(current.underline.unwrap_or(current.row) + 1)
                    };
                    if start >= end {
                        return Err("В разделе нет текста после заголовка".into());
                    }
                    destinations.push(start..end);
                    if range.end <= end {
                        if current.row != h.row && range.end != end {
                            return Err("Выделите соседние разделы целиком".into());
                        }
                        break;
                    }
                    if range.start != section.start {
                        return Err("Выделите соседние разделы целиком".into());
                    }
                    current = headings
                        .get(headings.partition_point(|p| p.row < current.end))
                        .filter(|next| next.row == current.end && next.end > current.end)
                        .ok_or("Выделение выходит за границы разделов")?;
                }
                continue;
            }
            Promote | Demote => {
                mark_sections(&headings, &offset, i, range, &mut roots)?;
                anchors.push((range.start == section.start && !range.is_empty()).then_some(h.row));
                continue;
            }
            Next | MoveUp | MoveDown => unreachable!(),
        };
        destinations.push(dest);
    }
    if !action.changes_text() {
        // Keep the primary cursor first, even when a parent absorbs its subtree.
        let primary = destinations[0].start;
        destinations.sort_unstable_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
        let mut merged: Vec<Range<usize>> = Vec::new();
        for r in destinations {
            if merged
                .last()
                .is_some_and(|p| p.start == r.start || p.end > r.start)
            {
                continue;
            }
            merged.push(r);
        }
        let index = merged.partition_point(|r| r.start <= primary) - 1;
        merged[..=index].rotate_right(1);
        return Ok((
            FormatEdit {
                range: 0..0,
                text: String::new(),
                selections: merged
                    .into_iter()
                    .map(|r| {
                        let rev = !r.is_empty();
                        (r, rev)
                    })
                    .collect(),
            },
            Vec::new(),
        ));
    }
    // A selected ancestor and descendant must shift each title only once.
    let mut until = 0;
    for (heading, selected) in headings.iter().zip(&mut roots) {
        if *selected {
            until = until.max(heading.end);
        }
        *selected = heading.row < until;
    }
    let mut changes = Vec::new();
    let level = |old: usize| if action == Promote { old - 1 } else { old + 1 };
    for (heading, _) in headings
        .iter()
        .zip(&roots)
        .filter(|(_, selected)| **selected)
    {
        let next = level(heading.level);
        if !(1..=6).contains(&next) {
            return Err("Уровни заголовков раздела должны оставаться в пределах 1–6".into());
        }
        if heading.underline.is_some() {
            lines::setext_changes(src, &starts, heading, next, &mut changes)?;
            continue;
        }
        let start = offset(heading.row);
        let raw = &src[start..offset(heading.row + 1)];
        let trimmed = raw.trim_start_matches(' ');
        let at = start + raw.len() - trimmed.len();
        if trimmed.bytes().take_while(|&b| b == b'#').count() != heading.level {
            return Err("Не удалось однозначно определить маркер заголовка".into());
        }
        changes.push((at..at + heading.level, "#".repeat(next)));
    }
    let mut edit = lines::apply_prefixes(src, selections, changes, false)?;
    if !edit.body_only(src) {
        return Err("Изменение затрагивает свойства заметки".into());
    }
    let mut updated = src.to_owned();
    updated.replace_range(edit.range.clone(), &edit.text);
    let check = outline(&updated);
    if check.len() != headings.len()
        || headings
            .iter()
            .zip(&check)
            .enumerate()
            .any(|(j, (old, new))| {
                let expected = if roots[j] {
                    level(old.level)
                } else {
                    old.level
                };
                new.row != old.row
                    || new.level != expected
                    || new.underline != old.underline.filter(|_| expected <= 2)
                    || new.source_title != old.source_title
                    || new.title != old.title
            })
    {
        return Err("После изменения нарушается разметка заголовков".into());
    }
    // Undo prefix affinity for ranges anchored at a title. Earlier sections
    // may have changed byte lengths, but row numbers were verified above.
    if anchors.iter().any(Option::is_some) {
        let mut rows = vec![0];
        rows.extend(updated.match_indices('\n').map(|(i, _)| i + 1));
        for ((range, _), anchor) in edit.selections.iter_mut().zip(anchors) {
            if let Some(row) = anchor {
                range.start = rows[row];
            }
        }
    }
    Ok((edit, Vec::new()))
}
