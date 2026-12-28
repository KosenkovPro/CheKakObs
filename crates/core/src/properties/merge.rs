use super::{MAX_HEADER, fields, split};
use crate::Result;
use std::collections::{BTreeMap, BTreeSet};

fn rows(header: &str) -> Vec<usize> {
    let mut offsets = vec![0];
    offsets.extend(
        header
            .match_indices('\n')
            .map(|(i, _)| i + 1)
            .filter(|i| *i < header.len()),
    );
    offsets
}

// Only insert source tokens. Never serialize or reformat existing properties.
pub(crate) fn merge_header(old: &str, incoming: &str) -> Result<String> {
    if old.len().saturating_add(incoming.len()) > MAX_HEADER {
        return Err("Слишком большой заголовок YAML для объединения".into());
    }
    let incoming_fields = fields(incoming)?;
    if old.is_empty() {
        return Ok(incoming.to_owned());
    }
    let current = fields(old)?;
    let index: BTreeMap<_, _> = current.iter().map(|f| (f.key.to_lowercase(), f)).collect();
    let base = rows(old);
    let source = rows(incoming);
    let mut additions = BTreeMap::<usize, String>::new();
    let mut missing = String::new();
    let mut cursor = 4;
    for (i, f) in incoming_fields.iter().enumerate() {
        let end = source[incoming_fields
            .get(i + 1)
            .map_or(source.len() - 1, |next| next.row)];
        let raw = &incoming[cursor..end];
        cursor = end;
        let Some(prev) = index.get(&f.key.to_lowercase()) else {
            missing.push_str(raw);
            continue;
        };
        if raw
            .lines()
            .any(|l| split(l, '#').is_none_or(|(_, comment)| comment.is_some()))
        {
            return Err(format!(
                "Проверьте комментарии входящего свойства {}",
                f.key
            ));
        }
        let identity = |v: &super::Value| (v.kind as u8, v.text.clone());
        if prev.key != f.key
            || prev.list != f.list
            || !f.list
                && !prev
                    .values
                    .iter()
                    .map(identity)
                    .eq(f.values.iter().map(identity))
        {
            return Err(format!("Конфликт значений или типа свойства {}", f.key));
        }
        if !f.list {
            continue;
        }
        let mut seen: BTreeSet<_> = prev.values.iter().map(identity).collect();
        let tokens: Vec<_> = f
            .values
            .iter()
            .filter(|v| seen.insert(identity(v)))
            .map(|v| &incoming[v.span.clone()])
            .collect();
        if tokens.is_empty() {
            continue;
        }
        let start = base[prev.row] + prev.key.len() + 1;
        let line = split(&old[start..base[prev.row + 1]], '#')
            .ok_or("Неполный список")?
            .0
            .trim_end();
        if line.ends_with(']') {
            let out = additions.entry(start + line.len() - 1).or_default();
            if !prev.values.is_empty() {
                out.push_str(", ");
            }
            out.push_str(&tokens.join(", "));
        } else {
            let last = prev.values.last().ok_or("Нет элементов списка")?;
            let prefix = &old[old[..last.span.start]
                .rfind('\n')
                .ok_or("Нет начала строки")?
                + 1..last.span.start];
            let at = last.span.end + old[last.span.end..].find('\n').ok_or("Нет конца строки")? + 1;
            let out = additions.entry(at).or_default();
            for token in tokens {
                if out.len() + prefix.len() + token.len() + 1 > MAX_HEADER {
                    return Err("Превышен размер YAML".into());
                }
                out.push_str(prefix);
                out.push_str(token);
                out.push('\n');
            }
        }
    }
    missing.push_str(&incoming[cursor..*source.last().unwrap()]);
    additions
        .entry(*base.last().unwrap())
        .or_default()
        .push_str(&missing);
    let mut result = String::new();
    let mut start = 0;
    for (at, value) in additions {
        if result.len() + at - start + value.len() > MAX_HEADER {
            return Err("Превышен размер YAML".into());
        }
        result.push_str(&old[start..at]);
        result.push_str(&value);
        start = at;
    }
    result.push_str(&old[start..]);
    if result.len() > MAX_HEADER {
        return Err("Превышен размер YAML".into());
    }
    fields(&result)?;
    Ok(result)
}
