use super::*;
const UNSAFE: &str = "Нельзя однозначно изменить поле с сохранением разметки YAML";
pub(super) fn comment(line: &str) -> Result<&str> {
    let mut quote = None;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some('"') if c == '\\' => {
                chars.next().ok_or(UNSAFE)?;
            }
            Some('\'') if c == '\'' && chars.peek().is_some_and(|(_, v)| *v == '\'') => {
                chars.next();
            }
            Some(q) if c == q => quote = None,
            None if c == '#' && (i == 0 || line[..i].ends_with(char::is_whitespace)) => {
                return Ok(&line[i..]);
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            _ => {}
        }
    }
    if quote.is_some() {
        return Err(UNSAFE.into());
    }
    Ok("")
}
pub(super) fn patch(
    field: &str,
    source: &str,
    index: Option<usize>,
    old: &Value,
    next: &Value,
) -> Result<String> {
    let nl = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut offsets = Vec::new();
    let mut pos = 0;
    for line in source.split_inclusive('\n') {
        let text = line.trim_end_matches(['\r', '\n']);
        let body = text.trim_start_matches(' ');
        if !body.is_empty() && !body.starts_with('#') {
            offsets.push((pos, text.len() - body.len(), body));
        }
        pos += line.len();
    }
    let mut start = 0;
    let mut limit = offsets.len();
    let mut indent = 0;
    let mut insertion = None;
    if let Some(i) = index {
        let names: Names = parse(source)?;
        let view = names.views.get(i).ok_or(UNSAFE)?;
        let (anchor_key, field_span) = match &view.name {
            Some(name) => ("name", name),
            None => ("type", view.kind.as_ref().ok_or(UNSAFE)?),
        };
        let anchor = field_span.defined.span().byte_offset().ok_or(UNSAFE)? as usize;
        let row = offsets
            .iter()
            .rposition(|(p, _, _)| *p <= anchor)
            .ok_or(UNSAFE)?;
        let (p, pad, line) = offsets[row];
        let key = line
            .strip_prefix("- ")
            .unwrap_or(line)
            .trim_start_matches(' ');
        if !key
            .split_once(':')
            .is_some_and(|(k, _)| k.trim_end().trim_matches(['\'', '"']) == anchor_key)
        {
            return Err(UNSAFE.into());
        }
        indent = pad + line.len() - key.len();
        insertion = Some(p + pad + line.len());
        start = (0..=row)
            .rev()
            .find(|&j| offsets[j].1 < indent)
            .ok_or(UNSAFE)?;
        if offsets[start].2 != "-" && !offsets[start].2.starts_with("- ") {
            return Err(UNSAFE.into());
        }
        limit = (start + 1..limit)
            .find(|&j| offsets[j].1 < indent)
            .unwrap_or(limit);
    }
    let mut hit = None;
    for (j, &(p, pad, line)) in offsets.iter().enumerate().take(limit).skip(start) {
        let key = if j == start && index.is_some() {
            line.strip_prefix("- ")
                .unwrap_or(line)
                .trim_start_matches(' ')
        } else {
            line
        };
        if pad + line.len() - key.len() != indent {
            continue;
        }
        if key
            .split_once(':')
            .is_some_and(|(k, _)| k.trim_end().trim_matches(['\'', '"']) == field)
        {
            if hit.is_some() {
                return Err(UNSAFE.into());
            }
            hit = Some((j, p + indent));
        }
    }
    let mut out = source.to_owned();
    let pad = " ".repeat(indent);
    let Some((j, from)) = hit else {
        if !old.is_null() || next.is_null() {
            return Err(UNSAFE.into());
        }
        if let Some(at) = insertion {
            out.insert_str(at, &format!("{nl}{pad}{field}: {next}"));
        } else {
            let at = offsets.first().ok_or(UNSAFE)?.0;
            if offsets[0].2.starts_with(['{', '%']) {
                return Err(UNSAFE.into());
            }
            let at = if offsets[0].2 == "---" {
                offsets.get(1).ok_or(UNSAFE)?.0
            } else {
                at
            };
            out.insert_str(at, &format!("{field}: {next}{nl}"));
        }
        return Ok(out);
    };
    let end = (j + 1..limit)
        .find(|&k| {
            offsets[k].1 < indent
                || (offsets[k].1 == indent
                    && !offsets[k].2.starts_with("- ")
                    && offsets[k].2 != "-")
        })
        .unwrap_or(limit);
    let (p, n, line) = offsets[end - 1];
    let to = p + n + line.len();
    let original = &source[from..to];
    if parse::<Value>(original)?.get(field) != Some(old) {
        return Err(UNSAFE.into());
    }
    let mut replacement = if next.is_null() {
        String::new()
    } else {
        format!("{field}: {next}")
    };
    for (i, line) in original.lines().enumerate() {
        let c = comment(line)?;
        if i == 0 {
            if !c.is_empty() {
                if !replacement.is_empty() {
                    replacement.push(' ')
                }
                replacement.push_str(c)
            }
        } else if line.trim().is_empty() || line.trim_start().starts_with('#') {
            replacement.push_str(nl);
            replacement.push_str(line);
        } else if !c.is_empty() {
            replacement.push_str(nl);
            replacement.push_str(&pad);
            replacement.push_str(c);
        }
    }
    out.replace_range(from..to, &replacement);
    Ok(out)
}

// Insert at the start of the mapping. Retain the original key order, spelling
// and comments, including comments leading the first existing entry.
pub(super) fn insert_entry(
    section: &str,
    source: &str,
    name: &str,
    value: &Value,
    old: &Value,
    next: &Value,
) -> Result<String> {
    if old.is_null() {
        return patch(section, source, None, old, next);
    }
    let error = "Нельзя однозначно определить начало раздела YAML";
    let key = serde_json::to_string(name).map_err(err)?;
    let entry = format!("{key}: {value}");
    let nl = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let Some((field, tail)) = line.split_once(':') else {
            continue;
        };
        if field.trim_end().trim_matches(['\'', '"']) != section {
            continue;
        }
        let mut out = source.to_owned();
        if tail.trim_start().starts_with('{') {
            let at = start + line.find('{').ok_or(error)? + 1;
            let separator = if old.as_object().is_some_and(|map| map.is_empty()) {
                ""
            } else {
                ", "
            };
            out.insert_str(at, &format!("{entry}{separator}"));
            return Ok(out);
        }
        if !tail.trim().is_empty() && !tail.trim_start().starts_with('#') {
            return Err(error.into());
        }
        let mut first_at = offset;
        let first = source[offset..]
            .split_inclusive('\n')
            .find(|line| {
                if line.trim().is_empty() || line.trim_start().starts_with('#') {
                    first_at += line.len();
                    false
                } else {
                    true
                }
            })
            .ok_or(error)?;
        let indent = first.len() - first.trim_start_matches(' ').len();
        if indent == 0 {
            return Err(error.into());
        }
        let pad = &first[..indent];
        if first.trim_start().starts_with('{') {
            let at = first_at + indent + 1;
            let separator = if old.as_object().is_some_and(|map| map.is_empty()) {
                ""
            } else {
                ", "
            };
            out.insert_str(at, &format!("{entry}{separator}"));
        } else {
            out.insert_str(offset, &format!("{pad}{entry}{nl}"));
        }
        return Ok(out);
    }
    Err(error.into())
}
