//! Move complete sibling subtrees in an editor buffer without touching disk.
use crate::{FormatEdit, Heading, Result, outline};
use std::ops::Range;

const NO_TARGET: &str = "В этом направлении нет соседнего раздела того же уровня";

pub(super) fn reorder(
    src: &str,
    selections: &[(Range<usize>, bool)],
    headings: &[Heading],
    offset: impl Fn(usize) -> usize,
    up: bool,
) -> Result<(FormatEdit, Vec<super::SectionOrder>)> {
    let n = headings.len();
    let mut at: Vec<_> = headings.iter().map(|h| offset(h.row)).collect();
    at.push(src.len());
    let mut chosen = vec![false; n];
    for (range, _) in selections {
        src.get(range.clone())
            .ok_or("Положение курсора изменилось")?;
        let i = at[..n]
            .partition_point(|&pos| pos <= range.start)
            .checked_sub(1)
            .ok_or("Перед курсором нет заголовка")?;
        super::editor::mark_sections(headings, &offset, i, range, &mut chosen)?;
    }
    let ends: Vec<_> = headings
        .iter()
        .map(|h| headings.partition_point(|p| p.row < h.end))
        .collect();
    let mut covered = 0;
    for (i, pick) in chosen.iter_mut().enumerate() {
        if i < covered {
            *pick = false;
        } else if *pick {
            covered = ends[i];
        }
    }
    // Each entry points at a heading with its body, and separately at the
    // newline separator following it. Rotate children before their parents.
    let mut moves = Vec::new();
    let mut order: Vec<_> = (0..n).map(|i| (i, i)).collect();
    for depth in (0..6).rev() {
        let mut prev = None;
        let mut i = 0;
        while i < n {
            if headings[i].depth != depth {
                prev = None;
                i += 1;
                continue;
            }
            if !chosen[i] {
                prev = Some(i);
                i = ends[i];
                continue;
            }
            let first = i;
            let level = headings[i].level;
            i = ends[i];
            while i < n && headings[i].depth == depth && headings[i].level == level && chosen[i] {
                i = ends[i];
            }
            let (start, split, end) = if up {
                let left = prev.ok_or(NO_TARGET)?;
                if headings[left].level != level {
                    return Err(NO_TARGET.into());
                }
                (left, first, i)
            } else {
                if i >= n || headings[i].depth != depth || headings[i].level != level {
                    return Err(NO_TARGET.into());
                }
                (first, i, ends[i])
            };
            let gap = order[split - 1].1;
            order[split - 1].1 = order[end - 1].1;
            order[end - 1].1 = gap;
            moves.push(super::SectionOrder {
                start,
                split,
                end,
                source: first,
            });
            order[start..end].rotate_left(split - start);
            prev = None;
        }
    }
    let first = order
        .iter()
        .enumerate()
        .position(|(i, &pair)| pair != (i, i))
        .ok_or(NO_TARGET)?;
    let end = order
        .iter()
        .enumerate()
        .rposition(|(i, &pair)| pair != (i, i))
        .unwrap()
        + 1;
    let range = at[first]..at[end];
    let mut updated = String::with_capacity(src.len());
    updated.push_str(&src[..at[0]]);
    let mut positions = vec![0..0; n];
    for &(body, gap) in &order {
        let start = updated.len();
        let chunk = |i: usize| &src[at[i]..at[i + 1]];
        let content = chunk(body).trim_end_matches(['\r', '\n']);
        updated.push_str(content);
        let sep = chunk(gap);
        updated.push_str(&sep[sep.trim_end_matches(['\r', '\n']).len()..]);
        positions[body] = start..updated.len();
    }
    let check = outline(&updated);
    if check.len() != n
        || check.iter().zip(&order).any(|(new, &(index, _))| {
            let old = &headings[index];
            old.level != new.level
                || old.depth != new.depth
                || old.source_title != new.source_title
                || old.title != new.title
                || old.underline.is_some() != new.underline.is_some()
        })
    {
        return Err(
            "Перенос меняет разметку заголовков. Проверьте разделители и блоки кода".into(),
        );
    }
    let remap = |pos: usize, end: bool, whole: bool| {
        let i = at[..n].partition_point(|&p| p < pos || (!end && p == pos)) - 1;
        let target = &positions[i];
        if end && pos == at[i + 1] && (whole || pos < src.len() || src.ends_with('\n')) {
            target.end
        } else {
            let mapped = (target.start + (pos - at[i])).min(target.end);
            // A cursor on a trailing blank line must not jump to the next
            // heading if the destination has fewer line breaks.
            if !end && mapped == target.end && mapped < updated.len() {
                let prefix = &updated[..mapped];
                mapped - if prefix.ends_with("\r\n") { 2 } else { 1 }
            } else {
                mapped
            }
        }
    };
    let mut mapped = Vec::new();
    for (r, rev) in selections {
        let whole = at[..n].binary_search(&r.start).is_ok();
        let next = remap(r.start, false, false)..remap(r.end, !r.is_empty(), whole);
        updated
            .get(next.clone())
            .ok_or("Не удалось сохранить выделение")?;
        mapped.push((next, *rev));
    }
    let edit = FormatEdit {
        text: updated[range.clone()].to_owned(),
        range,
        selections: mapped,
    };
    if !edit.body_only(src) {
        return Err("Изменение затрагивает свойства заметки".into());
    }
    Ok((edit, moves))
}
