use crate::{FormatEdit, Result};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextCase {
    Upper,
    Lower,
    CapitalizeWords,
    Invert,
}

impl TextCase {
    fn append(self, value: &str, out: &mut String) {
        match self {
            Self::Upper => out.push_str(&value.to_uppercase()),
            Self::Lower => out.push_str(&value.to_lowercase()),
            Self::Invert => {
                for ch in value.chars() {
                    if ch.is_uppercase() {
                        out.extend(ch.to_lowercase());
                    } else {
                        out.extend(ch.to_uppercase());
                    }
                }
            }
            Self::CapitalizeWords => {
                let mut end = 0;
                for (offset, word) in value.unicode_word_indices() {
                    out.push_str(&value[end..offset]);
                    let lower = word.to_lowercase();
                    let mut chars = lower.chars();
                    for ch in chars.by_ref() {
                        if ch.is_lowercase() || ch.is_uppercase() {
                            out.extend(ch.to_uppercase());
                            break;
                        }
                        out.push(ch);
                    }
                    out.push_str(chars.as_str());
                    end = offset + word.len();
                }
                out.push_str(&value[end..]);
            }
        }
    }
}

/// Empty carets use the word under the caret or immediately to its left.
/// Scan words once even when many cursors occupy the same long line.
pub fn change_case(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: TextCase,
) -> Result<FormatEdit> {
    if selections.is_empty() || selections.len() > 4096 {
        return Err("Нужно от 1 до 4096 выделений".into());
    }
    let mut targets = Vec::with_capacity(selections.len());
    for (index, (range, reversed)) in selections.iter().enumerate() {
        src.get(range.clone()).ok_or("Недопустимое выделение")?;
        targets.push((range.clone(), index, *reversed));
    }
    targets.sort_unstable_by_key(|(range, index, _)| (range.start, *index));
    if let Some((first, _, _)) = targets.iter().find(|(r, _, _)| r.is_empty()) {
        let line = src[..first.start].rfind('\n').map_or(0, |i| i + 1);
        let mut words = src[line..]
            .unicode_word_indices()
            .map(|(i, w)| line + i..line + i + w.len())
            .peekable();
        let mut left = None;
        for (range, _, _) in &mut targets {
            if range.start != range.end {
                continue;
            }
            let at = range.start;
            while words.peek().is_some_and(|w| w.end <= at) {
                left = words.next();
            }
            *range = words
                .peek()
                .filter(|w| w.contains(&at))
                .cloned()
                .or_else(|| left.as_ref().filter(|w| w.end == at).cloned())
                .ok_or("Выделите текст или поставьте курсор на слово")?;
        }
    }
    targets.sort_unstable_by_key(|(range, index, _)| (range.start, *index));
    let begin = targets[0].0.start;
    let mut cursor = begin;
    let mut text = String::new();
    let mut mapped = Vec::with_capacity(targets.len());
    let mut previous = None;
    for (range, index, reversed) in targets {
        if previous.as_ref() == Some(&range) {
            continue;
        }
        if range.start < cursor {
            return Err("Выделения пересекаются".into());
        }
        text.push_str(&src[cursor..range.start]);
        let start = begin + text.len();
        action.append(&src[range.clone()], &mut text);
        mapped.push((index, (start..begin + text.len(), reversed)));
        cursor = range.end;
        previous = Some(range);
    }
    mapped.sort_unstable_by_key(|(index, _)| *index);
    let edit = FormatEdit {
        range: begin..cursor,
        text,
        selections: mapped.into_iter().map(|(_, s)| s).collect(),
    };
    if !edit.body_only(src) {
        return Err("Изменение регистра затрагивает свойства заметки".into());
    }
    Ok(edit)
}
