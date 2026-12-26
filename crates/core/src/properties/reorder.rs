use super::{Action, Field, Result, body, fields};
use std::ops::Range;

const INVALID: &str = "Невозможно изменить порядок свойств или элементов списка";

fn order(len: usize, from: usize, to: usize) -> Result<Vec<usize>> {
    if from >= len || to >= len || from == to {
        return Err(INVALID.into());
    }
    let mut indices: Vec<_> = (0..len).collect();
    indices.remove(from);
    indices.insert(to, from);
    Ok(indices)
}

// Move original slices, keeping the separators at their original positions.
// Block item and property end-of-line comments travel with their owner.
fn rearrange(
    src: &str,
    spans: &[Range<usize>],
    indices: &[usize],
) -> Result<(Range<usize>, String)> {
    let first = indices
        .iter()
        .enumerate()
        .position(|(i, j)| i != *j)
        .ok_or(INVALID)?;
    let last = indices
        .iter()
        .enumerate()
        .rposition(|(i, j)| i != *j)
        .ok_or(INVALID)?;
    let span = spans[first].start..spans[last].end;
    let mut token = String::with_capacity(span.len());
    for i in first..=last {
        if i > first {
            token.push_str(src.get(spans[i - 1].end..spans[i].start).ok_or(INVALID)?);
        }
        token.push_str(src.get(spans[indices[i]].clone()).ok_or(INVALID)?);
    }
    if token == src[span.clone()] {
        return Err("Порядок не изменится".into());
    }
    Ok((span, token))
}

fn line_end(src: &str, start: usize) -> Result<usize> {
    let end = start + src[start..].find('\n').ok_or(INVALID)?;
    Ok(end - usize::from(src[..end].ends_with('\r')))
}

fn field_span(src: &str, lines: &[usize], field: &Field) -> Result<Range<usize>> {
    let start = *lines.get(field.row).ok_or(INVALID)?;
    let end = field.values.last().map_or(start, |v| v.span.end);
    Ok(start..line_end(src, end)?)
}

pub(super) fn change_order(src: &str, key: &str, action: Action) -> Result<(Range<usize>, String)> {
    let data = fields(src)?;
    let at = data
        .iter()
        .position(|f| f.key == key && !f.read_only)
        .ok_or(INVALID)?;
    let field = &data[at];
    let mut expected = data.iter().collect::<Vec<_>>();
    let mut items = None;
    let (span, token) = match action {
        Action::MoveProperty(to) => {
            let indices = order(data.len(), at, to)?;
            let mut lines = vec![0];
            lines.extend(
                src[..src.len() - body(src).len()]
                    .match_indices('\n')
                    .map(|(i, _)| i + 1),
            );
            let spans = data
                .iter()
                .map(|f| field_span(src, &lines, f))
                .collect::<Result<Vec<_>>>()?;
            expected = indices.iter().map(|&i| &data[i]).collect();
            rearrange(src, &spans, &indices)?
        }
        Action::MoveItem { from, to } if field.list => {
            let indices = order(field.values.len(), from, to)?;
            let first = field.values[0].span.start;
            let block = src[..first]
                .rsplit('\n')
                .next()
                .is_some_and(|s| s.trim() == "-");
            let mut spans = Vec::new();
            for v in &field.values {
                spans.push(if block {
                    let start = src[..v.span.start].rfind('\n').ok_or(INVALID)? + 1;
                    start..line_end(src, v.span.end)?
                } else {
                    v.span.clone()
                });
            }
            let change = rearrange(src, &spans, &indices)?;
            items = Some(indices);
            change
        }
        _ => return Err(INVALID.into()),
    };
    let mut updated = src.to_owned();
    updated.replace_range(span.clone(), &token);
    let next = fields(&updated)?;
    if next.len() != expected.len() || body(src) != body(&updated) {
        return Err(INVALID.into());
    }
    for (old, new) in expected.into_iter().zip(&next) {
        if old.key != new.key || old.list != new.list || old.values.len() != new.values.len() {
            return Err(INVALID.into());
        }
        for (i, v) in new.values.iter().enumerate() {
            let j = if old.key == key {
                items.as_ref().map_or(i, |order| order[i])
            } else {
                i
            };
            let before = &old.values[j];
            if before.kind != v.kind || src[before.span.clone()] != updated[v.span.clone()] {
                return Err(INVALID.into());
            }
        }
    }
    Ok((span, token))
}
