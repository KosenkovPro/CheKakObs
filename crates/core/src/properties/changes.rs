use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Text,
    Number,
    Date,
    Boolean,
    List,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Add(Format),
    Rename,
    Delete,
    Append,
    Value(usize),
}

fn encode(format: Format, value: &str) -> Result<String> {
    if value.chars().any(char::is_control) {
        return Err("Введите одну строку".into());
    }
    match format {
        Format::Text => serde_json::to_string(value).map_err(crate::err),
        Format::List if value.is_empty() => Ok("[]".into()),
        Format::List => Ok(format!("[{}]", encode(Format::Text, value)?)),
        Format::Date if kind(value) == Kind::Date => Ok(value.into()),
        Format::Number if kind(value) == Kind::Number => Ok(value.into()),
        Format::Boolean if kind(value) == Kind::Boolean => Ok(value.into()),
        Format::Date => Err("Нужна дата ГГГГ-ММ-ДД".into()),
        Format::Number => Err("Введите число".into()),
        Format::Boolean => Err("Введите true или false".into()),
    }
}

fn line_start(src: &str, row: usize) -> Result<usize> {
    src.match_indices('\n')
        .nth(row - 1)
        .map(|(i, _)| i + 1)
        .ok_or("Не найдена строка YAML".into())
}

fn check_name(data: &[Field], name: &str, old: Option<&str>) -> Result<()> {
    if name.trim() != name
        || name.is_empty()
        || name.starts_with("- ")
        || name == "-"
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || " _-".contains(c))
    {
        return Err("Введите имя без отступов и спецсимволов".into());
    }
    if data
        .iter()
        .any(|f| Some(f.key.as_str()) != old && f.key.to_lowercase() == name.to_lowercase())
    {
        return Err("Свойство с таким именем уже есть".into());
    }
    Ok(())
}

fn remove(src: &str, field: &Field, start: usize) -> Result<(Range<usize>, String)> {
    // Keep standalone comments and detach end-of-line comments from removed values.
    let last = field.values.last().map_or(start, |v| v.span.end);
    let end = src[last..].find('\n').ok_or("Не найден конец свойства")? + last + 1;
    let mut keep = String::new();
    for line in src[start..end].split_inclusive('\n') {
        let (before, comment) = split(line, '#').ok_or("Не удалось отделить комментарий")?;
        if before.trim().is_empty() {
            keep.push_str(line);
        } else if let Some(comment) = comment {
            keep.push('#');
            keep.push_str(comment);
        }
    }
    Ok((start..end, keep))
}

fn append(src: &str, field: &Field, start: usize, value: &str) -> Result<(Range<usize>, String)> {
    let where_value = start + field.key.len() + 1;
    let token = encode(Format::Text, value)?;
    if !field.list {
        if !field.values.is_empty() {
            return Err("Свойство не является списком".into());
        }
        return Ok((where_value..where_value, format!(" {token}")));
    }
    let raw = src[where_value..]
        .lines()
        .next()
        .ok_or("Не найден список")?;
    let header = split(raw, '#').ok_or("Неполный список")?.0.trim_end();
    if header.ends_with(']') {
        let i = where_value + header.len() - 1;
        let sep = if field.values.is_empty() { "" } else { ", " };
        return Ok((i..i, format!("{sep}{token}")));
    }
    let last = field.values.last().ok_or("Нет элементов")?;
    let line = src[..last.span.start]
        .rfind('\n')
        .ok_or("Нет начала строки")?
        + 1;
    let prefix = &src[line..last.span.start];
    let i = src[last.span.end..].find('\n').ok_or("Нет конца строки")? + last.span.end + 1;
    Ok((i..i, format!("{prefix}{token}\n")))
}

/// Operate on normalized editor text. The caller must check revision and persist via Vault.
pub fn change(src: &str, action: Action, key: &str, value: &str) -> Result<(Range<usize>, String)> {
    if let Action::Value(index) = action {
        return edit(src, key, index, value);
    }
    let data = fields(src)?;
    let (span, token) = if let Action::Add(format) = action {
        check_name(&data, key, None)?;
        let line = format!("{key}: {}\n", encode(format, value)?);
        if src.starts_with("---\n") {
            let i = src
                .split_inclusive('\n')
                .skip(1)
                .take_while(|line| !matches!(line.trim_end_matches('\n'), "---" | "..."))
                .map(str::len)
                .sum::<usize>()
                + 4;
            (i..i, line)
        } else {
            (0..0, format!("---\n{line}---\n"))
        }
    } else {
        let field = data
            .iter()
            .find(|f| f.key == key)
            .ok_or("Свойство не найдено")?;
        let start = line_start(src, field.row)?;
        match action {
            Action::Rename => {
                check_name(&data, value, Some(key))?;
                (start..start + key.len(), value.into())
            }
            Action::Delete => remove(src, field, start)?,
            Action::Append => append(src, field, start, value)?,
            _ => unreachable!(),
        }
    };
    let mut updated = src.to_owned();
    updated.replace_range(span.clone(), &token);
    let next = fields(&updated)?;
    let expected = data.len() + usize::from(matches!(action, Action::Add(_)))
        - usize::from(action == Action::Delete);
    if body(&updated) != body(src) || next.len() != expected {
        return Err("Не удалось сохранить структуру документа".into());
    }
    Ok((span, token))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn patch(s: &mut String, a: Action, k: &str, v: &str) {
        let (range, t) = change(s, a, k, v).unwrap();
        s.replace_range(range, &t);
    }
    #[test]
    fn new_yaml_and_typed_fields() {
        let mut s = "# Текст 🧭\n---\n".to_string();
        patch(&mut s, Action::Add(Format::Text), "Номер", "007");
        patch(&mut s, Action::Add(Format::Number), "amount", "-2.5");
        patch(&mut s, Action::Add(Format::Date), "день", "2028-02-29");
        patch(&mut s, Action::Add(Format::Boolean), "done", "true");
        patch(&mut s, Action::Rename, "Номер", "Код");
        assert_eq!(
            s,
            "---\nКод: \"007\"\namount: -2.5\nдень: 2028-02-29\ndone: true\n---\n# Текст 🧭\n---\n"
        );
        assert!(change(&s, Action::Rename, "amount", "КОД").is_err());
        assert!(change(&s, Action::Add(Format::Number), "cost", "NaN").is_err());
        assert!(change(&s, Action::Add(Format::Text), "a:\nb", "x").is_err());
        assert!(change("---\na: 1", Action::Delete, "a", "").is_err());
    }
    #[test]
    fn preserve_comments_and_neighboring_values() {
        let mut s="---\n# before\ntags: # header\n  - 'a # b' # first\n  # spacer\n  - second\ncustom: \"007\" # сохранить\n...\nТело".to_string();
        patch(&mut s, Action::Append, "tags", "x, y");
        assert!(s.contains("  - second\n  - \"x, y\"\ncustom:"));
        patch(&mut s, Action::Delete, "tags", "");
        assert_eq!(
            s,
            "---\n# before\n# header\n# first\n  # spacer\ncustom: \"007\" # сохранить\n...\nТело"
        );
        patch(&mut s, Action::Delete, "custom", "");
        assert!(s.ends_with("# сохранить\n...\nТело"));
    }
    #[test]
    fn empty_fields_and_inline_lists() {
        let mut s = "---\nstatus: # оставить\n---".to_string();
        patch(&mut s, Action::Append, "status", "готово");
        patch(&mut s, Action::Add(Format::List), "aliases", "");
        patch(&mut s, Action::Append, "aliases", "A");
        patch(&mut s, Action::Append, "aliases", "Б");
        assert_eq!(
            s,
            "---\nstatus: \"готово\" # оставить\naliases: [\"A\", \"Б\"]\n---"
        );
        assert!(change(&s, Action::Append, "status", "x").is_err());
    }
}
