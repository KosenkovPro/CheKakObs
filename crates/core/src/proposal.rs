//! A portable suggestion, never a write capability.
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub format: String,
    pub path: String,
    pub revision: String,
    pub offset: usize,
    pub before: String,
    pub after: String,
}
impl Proposal {
    pub const FORMAT: &'static str = "CheKakObs-Edit/1";
    pub fn range(&self, path: &str, rev: &str, body: &str) -> super::Result<Range<usize>> {
        if self.before.is_empty() {
            return Err("Нет исходного фрагмента".into());
        }
        self.edit_range(path, rev, body)
    }

    pub fn edit_range(&self, path: &str, rev: &str, body: &str) -> super::Result<Range<usize>> {
        if self.format != Self::FORMAT || self.path != path || self.revision != rev {
            return Err("Откройте исходную заметку и проверьте версию предложения".into());
        }
        if self.before == self.after
            || !valid_fragment(&self.before)
            || !valid_fragment(&self.after)
        {
            return Err(
                "Проверьте размер фрагмента, управляющие символы и наличие изменений".into(),
            );
        }
        let start = body
            .char_indices()
            .chain(std::iter::once((body.len(), '\0')))
            .nth(self.offset)
            .map(|p| p.0)
            .ok_or("Нет исходного фрагмента")?;
        if !body[start..].starts_with(&self.before) {
            return Err("Исходный фрагмент не совпадает".into());
        }
        let end = start + self.before.len();
        validate_body_edit(body, start, end, &self.after)?;
        Ok(start..end)
    }
}

/// Build one atomic body edit for sorted, non-overlapping literal search hits.
/// Validate the combined first line as multiple deletions can create a YAML marker.
pub fn replace_hits(
    body: &str,
    hits: &[Range<usize>],
    replacement: &str,
) -> super::Result<(Range<usize>, String)> {
    let first = hits.first().ok_or("Нет совпадений")?;
    let last = hits.last().ok_or("Нет совпадений")?;
    let mut at = first.start;
    let mut changed = false;
    let mut size = 0usize;
    for hit in hits {
        let before = body
            .get(hit.clone())
            .ok_or("Некорректная граница совпадения")?;
        if hit.start < at || before.is_empty() || !valid_fragment(before) {
            return Err("Некорректный диапазон поиска".into());
        }
        changed |= before != replacement;
        size = size
            .saturating_add(hit.start - at)
            .saturating_add(replacement.len());
        at = hit.end;
    }
    if !changed || !valid_fragment(replacement) || size > 16 * 1024 * 1024 {
        return Err("Проверьте размер и содержимое замены".into());
    }
    let mut output = String::with_capacity(size);
    at = first.start;
    for hit in hits {
        output.push_str(&body[at..hit.start]);
        output.push_str(replacement);
        at = hit.end;
    }
    validate_body_edit(body, first.start, last.end, &output)?;
    Ok((first.start..last.end, output))
}

/// Replace every selection as a single undoable body edit. The editor lists
/// the primary selection first, which may be anywhere in the document.
pub fn replace_selections(
    src: &str,
    selections: &[(Range<usize>, bool)],
    before: &[&str],
    after: &[&str],
) -> super::Result<crate::FormatEdit> {
    let count = selections.len();
    if count == 0 || before.len() != count || after.len() != count {
        return Err("Для каждой позиции нужны исходный и новый фрагменты".into());
    }
    let mut order: Vec<_> = (0..count).collect();
    order.sort_unstable_by_key(|&i| selections[i].0.start);
    let start = selections[order[0]].0.start;
    let mut end = start;
    let mut previous = None;
    let mut size = 0usize;
    for &i in &order {
        let range = &selections[i].0;
        if range.start < end
            || previous == Some(range.start)
            || src.get(range.clone()) != Some(before[i])
            || !valid_fragment(before[i])
            || !valid_fragment(after[i])
        {
            return Err("Проверьте выделения и точное содержимое фрагментов".into());
        }
        size = size
            .saturating_add(range.start - end)
            .saturating_add(after[i].len());
        if size > 16 * 1024 * 1024 {
            return Err("Область замены превышает 16 МиБ".into());
        }
        previous = Some(range.start);
        end = range.end;
    }
    let edits = order
        .into_iter()
        .map(|i| {
            let at = after[i].len();
            (selections[i].0.clone(), after[i].to_owned(), at..at, i)
        })
        .collect();
    let mut edit = crate::formatting::combine(src, selections, edits)?;
    // Two individually harmless changes can form a YAML delimiter together.
    validate_body_edit(src, start, end, &edit.text)?;
    if edit.text == src[start..end] {
        return Err("Текст не изменился".into());
    }
    for (_, reversed) in &mut edit.selections {
        *reversed = false;
    }
    Ok(edit)
}

fn valid_fragment(s: &str) -> bool {
    !(s.chars().count() > 4096
        || s.chars().any(|c| {
            matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')
                || (c.is_control() && c != '\n' && c != '\t')
        }))
}

impl crate::FormatEdit {
    pub fn body_only(&self, source: &str) -> bool {
        source.get(self.range.clone()).is_some()
            && validate_body_edit(source, self.range.start, self.range.end, &self.text).is_ok()
    }
}

fn validate_body_edit(body: &str, start: usize, end: usize, after: &str) -> super::Result<()> {
    let marker = |s: &str| s.trim_end() == "---";
    if marker(body.lines().next().unwrap_or_default()) {
        let mut boundary = 0;
        let mut closed = false;
        for (i, line) in body.split_inclusive('\n').enumerate() {
            boundary += line.len();
            if i > 0 && (marker(line) || line.trim_end() == "...") {
                closed = true;
                break;
            }
        }
        if !closed
            || start < boundary
            || (start == boundary && !body[..boundary].ends_with('\n') && !after.starts_with('\n'))
        {
            return Err("Предложения не могут менять YAML".into());
        }
    } else if !body[..start].contains('\n') {
        let first = body[..start]
            .chars()
            .chain(after.chars())
            .chain(body[end..].chars())
            .take_while(|c| *c != '\n')
            .collect::<String>();
        if marker(&first) {
            return Err("Предложения не могут создавать YAML".into());
        }
    }
    Ok(())
}
