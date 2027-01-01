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
    if old.is_empty() {
        super::panel_fields(incoming)?;
        return Ok(incoming.to_owned());
    }
    let (Ok(incoming_fields), Ok(current)) = (fields(incoming), fields(old)) else {
        return merge_groups(old, incoming);
    };
    let index: BTreeMap<_, _> = current.iter().map(|f| (f.key.to_lowercase(), f)).collect();
    let base = rows(old);
    let source = rows(incoming);
    let mut additions = BTreeMap::<usize, String>::new();
    let mut missing = String::new();
    let mut cursor = *source.get(1).ok_or("Нет заголовка шаблона")?;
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
                out.push_str(if old[..at].ends_with("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                });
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

// Merge independent roots or disjoint children of a shared mapping.
// Reparse independently to catch indentation and implicit YAML type changes.
fn merge_groups(old: &str, incoming: &str) -> Result<String> {
    super::panel_fields(old)?;
    super::panel_fields(incoming)?;
    let mut expected = super::property_values(old)?;
    let mut names: BTreeSet<_> = expected.keys().map(|k| k.to_lowercase()).collect();
    let invalid = "Не удалось сохранить структуру свойств шаблона";
    let incoming_values = super::property_values(incoming)?;
    let mut shared = BTreeSet::new();
    for (name, value) in incoming_values {
        if names.insert(name.to_lowercase()) {
            expected.insert(name, value);
            continue;
        }
        let conflict = || format!("Проверьте пересечение свойств шаблона · {name}");
        let dest = expected
            .get_mut(&name)
            .and_then(|v| v.as_object_mut())
            .ok_or_else(conflict)?;
        let children = value.as_object().ok_or_else(conflict)?;
        let mut keys: BTreeSet<_> = dest.keys().map(|k| k.to_lowercase()).collect();
        for (child, data) in children {
            if !keys.insert(child.to_lowercase()) {
                return Err(format!("Свойство уже существует · {name}.{child}"));
            }
            dest.insert(child.clone(), data.clone());
        }
        shared.insert(name.to_lowercase());
    }
    let at = *rows(old).last().ok_or(invalid)?;
    let source = rows(incoming);
    let insert = incoming
        .get(*source.get(1).ok_or(invalid)?..*source.last().ok_or(invalid)?)
        .ok_or(invalid)?;
    let mut result = old.to_owned();
    if shared.is_empty() {
        result.insert_str(at, insert);
    } else {
        let (_, target_keys) = super::located_leaves(old).ok_or(invalid)?;
        let (_, incoming_keys) = super::located_leaves(incoming).ok_or(invalid)?;
        let mut roots: Vec<_> = incoming_keys
            .iter()
            .filter(|(k, _)| !k.contains('.'))
            .collect();
        roots.sort_by_key(|(_, span)| span.start);
        let mut rest = insert.to_owned();
        let mut edits = Vec::new();
        for (i, (name, span)) in roots.iter().copied().enumerate().rev() {
            if !shared.contains(name) {
                continue;
            }
            let target = target_keys.get(name).ok_or(invalid)?;
            let end = roots
                .get(i + 1)
                .map_or(*source.last().ok_or(invalid)?, |(_, s)| s.start);
            let line = |text: &str, start: usize| -> Result<usize> {
                Ok(start + text[start..].find('\n').ok_or(invalid)? + 1)
            };
            let first = line(incoming, span.end)?;
            let to = line(old, target.end)?;
            let raw = incoming[span.end..first].trim();
            if split(raw, '#').ok_or(invalid)?.1.is_some() {
                return Err("Проверьте комментарий общей группы шаблона".into());
            }
            let dest = split(&old[target.end..to], '#').ok_or(invalid)?.0.trim();
            if raw == ":" && dest == ":" {
                edits.push((to, incoming[first..end].to_owned()));
            } else {
                // Both groups must be inline. Keep any comment on the target
                // line and reject a template comment we cannot attach safely.
                let inner = raw
                    .strip_prefix(':')
                    .map(str::trim_start)
                    .and_then(|s| s.strip_prefix('{'))
                    .and_then(|s| s.strip_suffix('}'))
                    .ok_or(invalid)?;
                let dest = dest.strip_prefix(':').ok_or(invalid)?.trim_start();
                if !dest.starts_with('{') || !dest.ends_with('}') {
                    return Err(invalid.into());
                }
                let pos = target.end + old[target.end..to].find('{').ok_or(invalid)? + 1;
                let sep = if inner.trim_end().ends_with(',') {
                    " "
                } else {
                    ", "
                };
                edits.push((pos, format!("{inner}{sep}")));
            }
            let until = if raw == ":" { end } else { first };
            rest.replace_range(span.start - source[1]..until - source[1], "");
        }
        result.insert_str(at, &rest);
        edits.sort_by_key(|(pos, _)| std::cmp::Reverse(*pos));
        for (pos, token) in edits {
            result.insert_str(pos, &token);
        }
    }
    super::panel_fields(&result)?;
    if super::property_values(&result)? != expected {
        return Err(invalid.into());
    }
    Ok(result)
}

#[test]
fn template_groups_keep_comments_and_reject_collisions() {
    let old = "---\r\nmeta: {id: '007'} # stay\r\n...\r\n";
    let incoming = "---\r\n# from template\r\nproject:\r\n  stage: [a, b]\r\n---\r\n";
    assert_eq!(
        merge_header(old, incoming).unwrap(),
        "---\r\nmeta: {id: '007'} # stay\r\n# from template\r\nproject:\r\n  stage: [a, b]\r\n...\r\n"
    );
    assert!(merge_header(old, "---\nMETA: x\n---\n").is_err());
}

#[test]
fn template_adds_siblings_without_rewriting_the_group() {
    let old = "---\na: # existing\n  id: 1\nb: {x: 2} # keep\n---\n";
    let incoming = "---\nb: {y: '3'}\nname: Project\na:\n  status: active # new\n---\n";
    assert_eq!(
        merge_header(old, incoming).unwrap(),
        "---\na: # existing\n  status: active # new\n  id: 1\nb: {y: '3', x: 2} # keep\nname: Project\n---\n"
    );
    assert!(merge_header(old, "---\nb: {X: 9}\n---\n").is_err());
}
