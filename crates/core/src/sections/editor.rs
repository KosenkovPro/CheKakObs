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
    Promote,
    Demote,
}

impl SectionAction {
    pub fn changes_text(self) -> bool {
        matches!(self, Self::Promote | Self::Demote)
    }
}

fn selection(range: Range<usize>) -> FormatEdit {
    FormatEdit {
        range: 0..0,
        text: String::new(),
        // Keep the active end at the heading even for a long subtree.
        selections: vec![(range.clone(), !range.is_empty())],
    }
}

pub fn edit_section(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: SectionAction,
) -> Result<FormatEdit> {
    use SectionAction::*;
    let [(range, _)] = selections else {
        return Err("Для работы с разделом оставьте один курсор".into());
    };
    src.get(range.clone())
        .ok_or("Положение курсора изменилось")?;
    let headings = outline(src);
    let mut starts = vec![0];
    starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
    let offset = |row: usize| starts.get(row).copied().unwrap_or(src.len());
    let row = starts.partition_point(|&start| start <= range.start) - 1;
    let after = headings.partition_point(|h| h.row <= row);
    let go = |h: Option<&Heading>| {
        let start = offset(h.ok_or("В этом направлении нет заголовка")?.row);
        Ok(selection(start..start))
    };
    if action == Next {
        return go(headings.get(after));
    }
    let i = after.checked_sub(1).ok_or("Перед курсором нет заголовка")?;
    let h = &headings[i];
    let section = offset(h.row)..offset(h.end);
    match action {
        Previous => go(if row == h.row {
            i.checked_sub(1).map(|j| &headings[j])
        } else {
            Some(h)
        }),
        Parent => go(headings[..i].iter().rev().find(|p| p.level < h.level)),
        PreviousSibling => go(headings[..i]
            .iter()
            .rev()
            .find(|p| p.depth <= h.depth)
            .filter(|p| p.depth == h.depth && p.level == h.level)),
        NextSibling => go(headings[i + 1..]
            .iter()
            .find(|p| p.row >= h.end)
            .filter(|p| p.depth == h.depth && p.level == h.level)),
        Select => Ok(selection(section)),
        Promote | Demote => {
            if range.end > section.end {
                return Err("Выделение выходит за границы текущего раздела".into());
            }
            let end = headings.partition_point(|p| p.row < h.end);
            let mut changes = Vec::new();
            let level = |old: usize| if action == Promote { old - 1 } else { old + 1 };
            for heading in &headings[i..end] {
                let next = level(heading.level);
                if !(1..=6).contains(&next) {
                    return Err("Уровни заголовков раздела должны оставаться в пределах 1–6".into());
                }
                let row = heading.underline.unwrap_or(heading.row);
                let start = offset(row);
                let raw = src
                    .get(start..offset(row + 1))
                    .ok_or("Не найдена строка заголовка")?
                    .trim_end_matches(['\r', '\n']);
                let trimmed = raw.trim_start_matches(' ');
                let at = start + raw.len() - trimmed.len();
                let (marker, replacement) = if heading.underline.is_some() {
                    let marker = trimmed.trim_end_matches([' ', '\t']);
                    let expected = if heading.level == 1 { '=' } else { '-' };
                    if marker.is_empty() || !marker.chars().all(|c| c == expected) {
                        return Err("Не удалось однозначно определить подчёркивание".into());
                    }
                    if next > 2 {
                        if row != heading.row + 1 {
                            return Err("Многострочный подчёркнутый заголовок нельзя перевести на третий уровень без изменения текста".into());
                        }
                        // Keep the underline row as a blank separator so that
                        // later source rows and the final newline stay intact.
                        let title = offset(heading.row);
                        let line = &src[title..start];
                        let indent = line.len() - line.trim_start_matches(' ').len();
                        let insert = title + indent;
                        changes.push((insert..insert, "### ".to_owned()));
                        let remove_from = if start + raw.len() == src.len() {
                            // Without a final terminator, keeping the preceding
                            // line break would introduce one at EOF.
                            title + line.trim_end_matches(['\r', '\n']).len()
                        } else {
                            start
                        };
                        changes.push((remove_from..start + raw.len(), String::new()));
                        continue;
                    }
                    (
                        marker.len(),
                        if next == 1 { "=" } else { "-" }.repeat(marker.len()),
                    )
                } else {
                    if trimmed.bytes().take_while(|&b| b == b'#').count() != heading.level {
                        return Err("Не удалось однозначно определить маркер заголовка".into());
                    }
                    (heading.level, "#".repeat(next))
                };
                changes.push((at..at + marker, replacement));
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
                        let expected = if (i..end).contains(&j) {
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
            // Prefix remapping normally advances a selection starting on the
            // marker. Keep a whole-section selection anchored to its first byte.
            if range.start == section.start && !range.is_empty() {
                edit.selections[0].0.start = section.start;
            }
            Ok(edit)
        }
        Next => unreachable!(),
    }
}
