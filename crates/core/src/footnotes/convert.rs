use super::{Footnote, footnotes, fresh_label};
use crate::{FormatEdit, Result};
use std::ops::Range;

const UNSAFE: &str = "Нельзя преобразовать сноску без изменения разметки";
const TARGET: &str = "Поместите курсор в одну сноску или её ссылку";

fn row_start(src: &str, at: usize) -> usize {
    src[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn touches(src: &str, note: &Footnote, selection: &Range<usize>) -> bool {
    let contains = |r: &Range<usize>| r.start <= selection.start && selection.end <= r.end;
    note.uses.iter().any(|(_, r)| contains(r))
        || (!note.inline && contains(&(row_start(src, note.body.start)..note.body.end)))
}

// Compare every unaffected explanation and its references in source order.
// Offsets and row numbers intentionally change when a definition moves.
fn unchanged<'a>(
    src: &'a str,
    notes: &[Footnote],
    skip: usize,
) -> Vec<(bool, &'a str, Vec<&'a str>)> {
    notes
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != skip)
        .map(|(_, n)| {
            (
                n.inline,
                &src[n.body.clone()],
                n.uses.iter().map(|(_, r)| &src[r.clone()]).collect(),
            )
        })
        .collect()
}

pub fn convert_footnote(
    text: &str,
    selections: &[(Range<usize>, bool)],
    to_inline: bool,
) -> Result<FormatEdit> {
    let [(selection, reversed)] = selections else {
        return Err(TARGET.into());
    };
    text.get(selection.clone()).ok_or(TARGET)?;
    let notes = footnotes(text);
    let mut targets = notes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.inline != to_inline && touches(text, n, selection));
    let (index, note) = targets.next().ok_or(TARGET)?;
    if targets.next().is_some() {
        return Err(TARGET.into());
    }
    let [(_, marker)] = note.uses.as_slice() else {
        return Err("Для преобразования нужна ровно одна ссылка на сноску".into());
    };
    let body = &text[note.body.clone()];
    if note.row != note.end_row || body.contains(['\r', '\n']) {
        return Err("Встроенная сноска занимает одну строку".into());
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if text.split_inclusive('\n').any(|line| {
        let content = line.strip_suffix(newline).unwrap_or(line);
        content.contains(['\r', '\n'])
    }) {
        return Err("Сначала приведите окончания строк к одному виду".into());
    }
    if to_inline && body.contains('|') && crate::in_cell(&crate::markdown_rows(text), marker.start)
    {
        return Err("Вертикальная черта в сноске может изменить столбцы таблицы".into());
    }
    let (range, replacement, expected_marker, focus) = if to_inline {
        let label = &text[marker.clone()];
        let start = row_start(text, note.body.start);
        let prefix = &text[start..note.body.start];
        // Never delete a list indentation, block quote, comment or another
        // definition that happens to have the same identifier.
        if !prefix
            .strip_prefix(label)
            .and_then(|s| s.strip_prefix(':'))
            .is_some_and(|s| s.trim().is_empty())
            || note.duplicate_definition
            || text.matches(label).count() != 2
        {
            return Err(UNSAFE.into());
        }
        let end = note.body.end;
        let inline = format!("^[{body}]");
        let (range, replacement, at) = if end < marker.start {
            let between = text[end..marker.start]
                .strip_prefix(newline)
                .ok_or(UNSAFE)?;
            (
                start..marker.end,
                format!("{between}{inline}"),
                start + between.len(),
            )
        } else {
            if marker.end > start {
                return Err(UNSAFE.into());
            }
            let mut end = end;
            if text[end..].starts_with(newline) {
                end += newline.len();
            } else if end != text.len() {
                return Err(UNSAFE.into());
            }
            let mut between = &text[marker.end..start];
            // Only a definition at EOF without a terminator borrows the
            // preceding line break. A middle definition owns its own break.
            if note.body.end == text.len() {
                between = between.strip_suffix(newline).ok_or(UNSAFE)?;
            }
            (
                marker.start..end,
                format!("{inline}{between}"),
                marker.start,
            )
        };
        (
            range,
            replacement,
            at..at + inline.len(),
            at + 2..at + 2 + body.len(),
        )
    } else {
        let label = fresh_label(text);
        let mut replacement = format!("{label}{}", &text[marker.end..]);
        if !replacement.ends_with(newline) {
            replacement.push_str(newline);
        }
        if !replacement.ends_with(&format!("{newline}{newline}")) {
            replacement.push_str(newline);
        }
        replacement.push_str(&label);
        replacement.push_str(": ");
        let at = marker.start + replacement.len();
        replacement.push_str(body);
        if text.ends_with('\n') {
            replacement.push_str(newline);
        }
        (
            marker.start..text.len(),
            replacement,
            marker.start..marker.start + label.len(),
            at..at + body.len(),
        )
    };
    let mut candidate = text.to_owned();
    candidate.replace_range(range.clone(), &replacement);
    let after = footnotes(&candidate);
    let converted = after
        .iter()
        .position(|n| {
            n.inline == to_inline
                && n.body == focus
                && n.uses.len() == 1
                && n.uses[0].1 == expected_marker
        })
        .ok_or(UNSAFE)?;
    if unchanged(text, &notes, index) != unchanged(&candidate, &after, converted) {
        return Err(UNSAFE.into());
    }
    let edit = FormatEdit {
        range,
        text: replacement,
        selections: vec![(focus, *reversed)],
    };
    if !edit.body_only(text) {
        return Err(UNSAFE.into());
    }
    Ok(edit)
}

/// Select all label interiors, or rename them as one checked editor transaction.
/// Only parsed references belong to a definition. Literal examples in fenced
/// code, YAML, links and comments must stay byte-for-byte unchanged.
pub fn footnote_labels(
    text: &str,
    selections: &[(Range<usize>, bool)],
    replacement: Option<&str>,
) -> Result<FormatEdit> {
    let [(selection, reversed)] = selections else {
        return Err(TARGET.into());
    };
    text.get(selection.clone()).ok_or(TARGET)?;
    let notes = footnotes(text);
    let mut hits = notes
        .iter()
        .enumerate()
        .filter(|(_, n)| !n.inline && touches(text, n, selection));
    let (index, note) = hits.next().ok_or(TARGET)?;
    if hits.next().is_some() || note.duplicate_definition {
        return Err("Метка сноски неоднозначна".into());
    }
    let definition = note.label.clone().ok_or(TARGET)?;
    let old = &text[definition.clone()];
    let mut labels = note
        .uses
        .iter()
        .map(|(_, r)| r.start + 2..r.end - 1)
        .collect::<Vec<_>>();
    labels.push(definition.clone());
    labels.sort_by_key(|r| r.start);
    if labels.iter().any(|r| text.get(r.clone()) != Some(old)) {
        return Err("Метка сноски изменилась".into());
    }
    let Some(name) = replacement else {
        if labels.len() > 4096 {
            return Err("Слишком много выделений".into());
        }
        return Ok(FormatEdit {
            range: 0..0,
            text: String::new(),
            selections: labels.into_iter().map(|r| (r, *reversed)).collect(),
        });
    };
    if name.is_empty()
        || name.chars().count() > 128
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(
            "Метка сноски допускает до 128 букв, цифр, точек, дефисов и подчёркиваний".into(),
        );
    }
    if name == old {
        return Err("У сноски уже эта метка".into());
    }
    if notes
        .iter()
        .any(|n| n.label.as_ref().is_some_and(|r| &text[r.clone()] == name))
    {
        return Err("Эта метка уже занята другой сноской".into());
    }
    let range = labels[0].start..labels.last().unwrap().end;
    let span = &text[range.clone()];
    if span.contains('\r')
        && (span.split_inclusive('\n').any(|line| {
            line.strip_suffix("\r\n")
                .unwrap_or(line)
                .contains(['\r', '\n'])
        }))
    {
        return Err("Сначала приведите окончания строк к одному виду".into());
    }
    if name
        .len()
        .saturating_sub(old.len())
        .saturating_mul(labels.len())
        > 1_048_576
    {
        return Err("Слишком большой объём замены".into());
    }
    let mut insert = String::new();
    let mut from = range.start;
    let mut expected = Vec::new();
    let mut new_definition = None;
    let mut focus = None;
    for r in labels {
        insert.push_str(&text[from..r.start]);
        let at = range.start + insert.len();
        let new_range = at..at + name.len();
        if r == definition {
            new_definition = Some(new_range.clone());
        } else {
            expected.push(at - 2..new_range.end + 1);
            if r.start - 2 <= selection.start && selection.end <= r.end + 1 {
                focus = Some(new_range);
            }
        }
        insert.push_str(name);
        from = r.end;
    }
    let mut candidate = text.to_owned();
    candidate.replace_range(range.clone(), &insert);
    let after = footnotes(&candidate);
    let (renamed, result) = after
        .iter()
        .enumerate()
        .find(|(_, n)| n.label == new_definition)
        .ok_or("Не удалось проверить новую метку")?;
    if result.duplicate_definition
        || !result.uses.iter().map(|(_, r)| r).eq(expected.iter())
        || text[note.body.clone()] != candidate[result.body.clone()]
        || unchanged(text, &notes, index) != unchanged(&candidate, &after, renamed)
    {
        return Err("Новая метка меняет другие ссылки или разметку сносок".into());
    }
    let edit = FormatEdit {
        range,
        text: insert,
        selections: vec![(focus.or(new_definition).ok_or(TARGET)?, *reversed)],
    };
    if !edit.body_only(text) {
        return Err("Нельзя менять свойства заметки".into());
    }
    Ok(edit)
}

/// Complete an unresolved marker without rewriting any existing bytes. Check
/// both the new binding and every previous note after parsing the result.
pub fn define_footnote(
    text: &str,
    selections: &[(Range<usize>, bool)],
) -> Result<(FormatEdit, usize)> {
    let invalid = "Выберите ссылку на сноску без определения";
    let [(selection, _)] = selections else {
        return Err(invalid.into());
    };
    text.get(selection.clone()).ok_or(invalid)?;
    let mut before = super::footnote_index(text);
    let mut matches = before
        .iter()
        .enumerate()
        .flat_map(|(i, n)| n.uses.iter().map(move |(_, span)| (i, span)))
        .filter(|(_, r)| r.start <= selection.start && selection.end <= r.end);
    let (i, marker) = matches.next().ok_or(invalid)?;
    if matches.next().is_some() || !before[i].missing_definition {
        return Err(invalid.into());
    }
    let origin = marker.start;
    let label = &text[marker.clone()];
    let target = before.remove(i);
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if text.split_inclusive('\n').any(|line| {
        line.strip_suffix(newline)
            .unwrap_or(line)
            .contains(['\r', '\n'])
    }) {
        return Err("Сначала приведите окончания строк к одному виду".into());
    }
    let mut insert = String::new();
    if !text.ends_with(newline) {
        insert.push_str(newline);
    }
    if !text.ends_with(&format!("{newline}{newline}")) {
        insert.push_str(newline);
    }
    let definition = text.len() + insert.len();
    insert.push_str(label);
    insert.push_str(": ");
    let caret = text.len() + insert.len();
    if text.ends_with('\n') {
        insert.push_str(newline);
    }
    let mut candidate = text.to_owned();
    candidate.push_str(&insert);
    let mut after = super::footnote_index(&candidate);
    let error = "Не удалось безопасно добавить определение сноски";
    let at = after
        .iter()
        .position(|n| {
            !n.missing_definition
                && !n.inline
                && !n.duplicate_definition
                && n.body == (caret..caret)
                && n.label == Some(definition + 2..definition + label.len() - 1)
                && n.uses == target.uses
        })
        .ok_or(error)?;
    after.remove(at);
    if before != after {
        return Err(error.into());
    }
    let edit = FormatEdit {
        range: text.len()..text.len(),
        text: insert,
        selections: vec![(caret..caret, false)],
    };
    if !edit.body_only(text) {
        return Err(error.into());
    }
    Ok((edit, origin))
}
