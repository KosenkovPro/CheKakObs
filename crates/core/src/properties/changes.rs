use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Text,
    Number,
    Date,
    DateTime,
    Boolean,
    List,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Add(Format),
    Convert(Format),
    Rename,
    Delete,
    RemoveItem(usize),
    MoveItem { from: usize, to: usize },
    MoveProperty(usize),
    Append,
    Value(usize),
}

impl Action {
    pub fn is_move(self) -> bool {
        matches!(self, Self::MoveProperty(_) | Self::MoveItem { .. })
    }
}

fn encode(format: Format, value: &str) -> Result<String> {
    if value.chars().any(char::is_control) {
        return Err("Введите одну строку".into());
    }
    match format {
        Format::Text => serde_json::to_string(value).map_err(crate::err),
        Format::List if value.is_empty() => Ok("[]".into()),
        Format::List => Ok(format!("[{}]", encode(Format::Text, value)?)),
        Format::DateTime if kind(value) == Kind::DateTime => Ok(value.into()),
        Format::DateTime => {
            Err("Нужны дата и время ГГГГ-ММ-ДДTчч:мм или ГГГГ-ММ-ДДTчч:мм:сс".into())
        }
        Format::Date if kind(value) == Kind::Date => Ok(value.into()),
        Format::Number if kind(value) == Kind::Number => Ok(value.into()),
        Format::Boolean if kind(value) == Kind::Boolean => Ok(value.into()),
        Format::Date => Err("Нужна дата ГГГГ-ММ-ДД".into()),
        Format::Number => Err("Введите число".into()),
        Format::Boolean => Err("Введите true или false".into()),
    }
}

pub fn fill_blank(
    src: &str,
    key: &str,
    format: Format,
    value: &str,
) -> Result<(Range<usize>, String)> {
    let (data, anchors) = match fields(src) {
        Ok(fields) => (fields, None),
        Err(error) => {
            let (fields, anchors) = super::leaves::located_leaves(src).ok_or(error)?;
            (fields, Some(anchors))
        }
    };
    let field = data
        .iter()
        .find(|f| f.key == key && !f.list && !f.read_only && f.values.is_empty())
        .ok_or("Свойство уже заполнено или доступно только для чтения")?;
    let pos = if let Some(anchors) = &anchors {
        anchors
            .get(&key.to_lowercase())
            .ok_or("Нет позиции свойства")?
            .end
            + 1
    } else {
        line_start(src, field.row)? + key.len() + 1
    };
    let rest = src[pos..]
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_end_matches('\r');
    if anchors.is_none()
        && !rest.is_empty()
        && (!rest.starts_with(' ')
            || !(rest.trim().is_empty() || rest.trim_start().starts_with('#')))
    {
        return Err("Не удалось отделить комментарий свойства".into());
    }
    let token = format!(" {}", encode(format, value)?);
    let mut next = src.to_owned();
    next.insert_str(pos, &token);
    let after = super::panel_fields(&next)?;
    if body(src) != body(&next)
        || data.len() != after.len()
        || data.iter().zip(&after).any(|(a, b)| {
            a.key != b.key
                || if a.key == key {
                    b.format() != Some(format)
                        || if format == Format::List && value.is_empty() {
                            !b.values.is_empty()
                        } else {
                            b.values.len() != 1 || b.values[0].text != value
                        }
                } else {
                    a.list != b.list
                        || a.values.len() != b.values.len()
                        || a.values
                            .iter()
                            .zip(&b.values)
                            .any(|(x, y)| x.text != y.text || x.kind != y.kind)
                }
        })
    {
        return Err("Не удалось сохранить структуру свойств".into());
    }
    Ok((pos..pos, token))
}

fn line_start(src: &str, row: usize) -> Result<usize> {
    src.match_indices('\n')
        .nth(row - 1)
        .map(|(i, _)| i + 1)
        .ok_or("Не найдена строка YAML".into())
}

pub(super) fn check_name(data: &[Field], name: &str, old: Option<&str>) -> Result<()> {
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

pub(super) fn remove(src: &str, field: &Field, start: usize) -> Result<(Range<usize>, String)> {
    // Keep standalone comments and detach end-of-line comments from removed values.
    let last = field.values.last().map_or(start, |v| v.span.end);
    let end = src[last..].find('\n').ok_or("Не найден конец свойства")? + last + 1;
    let mut keep = String::new();
    for line in src[start..end].split_inclusive('\n') {
        let (before, comment) = split(line, '#').ok_or("Не удалось отделить комментарий")?;
        if before.trim().is_empty() {
            keep.push_str(line);
        } else if let Some(comment) = comment {
            if field.key.contains('.') {
                keep.push_str(&before[..before.len() - before.trim_start().len()]);
            }
            keep.push('#');
            keep.push_str(comment);
        }
    }
    Ok((start..end, keep))
}

fn append(
    src: &str,
    field: &Field,
    start: usize,
    tokens: &[String],
) -> Result<(Range<usize>, String)> {
    let where_value = start + field.key.len() + 1;
    let token = tokens.join(", ");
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
    let newline = if src[..i].ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let lines = tokens
        .iter()
        .map(|value| format!("{prefix}{value}{newline}"))
        .collect();
    Ok((i..i, lines))
}

impl Field {
    /// Only explicit preferences suggest a conversion. Creation defaults
    /// (including special list keys) must not flag existing scalar notes.
    pub fn type_mismatch(&self, workspace: &crate::Workspace) -> Option<Format> {
        let actual = self.format()?;
        workspace
            .property_type(&self.key)
            .filter(|kind| *kind != actual)
    }

    pub fn conversion_target(&self, workspace: &crate::Workspace) -> Option<Format> {
        self.type_mismatch(workspace).or_else(|| self.format())
    }

    pub fn format(&self) -> Option<Format> {
        if self.read_only {
            return None;
        }
        if self.list {
            return Some(Format::List);
        }
        Some(match self.values.first()?.kind {
            Kind::Text => Format::Text,
            Kind::Boolean => Format::Boolean,
            Kind::Number => Format::Number,
            Kind::Date => Format::Date,
            Kind::DateTime => Format::DateTime,
        })
    }
}

/// Convert the shape of one field without reserializing adjacent keys.
/// Keep the lexical value intact, even for leading zeros or escaped strings.
pub(super) fn convert(
    src: &str,
    field: &Field,
    pos: usize,
    format: Format,
) -> Result<(Range<usize>, String)> {
    if field.format() == Some(format) {
        return Err("Выберите другой тип свойства".into());
    }
    let [v] = field.values.as_slice() else {
        return Err(if field.values.is_empty() {
            "Сначала добавьте значение"
        } else {
            "В списке несколько значений. Оставьте одно перед сменой типа"
        }
        .into());
    };
    let raw = &src[v.span.clone()];
    if format == Format::List {
        return Ok((v.span.clone(), format!("[{raw}]")));
    }
    if format == Format::Number && v.text.parse::<serde_json::Number>().is_err() {
        return Err(
            "Нужно десятичное число без ведущих нулей, пробелов и разделителей групп".into(),
        );
    }
    let token = if format == Format::Text && v.kind == Kind::Text && v.quote.is_some() {
        raw.to_owned()
    } else {
        encode(format, &v.text)?
    };
    if !field.list {
        return Ok((v.span.clone(), token));
    }

    let prefix = src.get(pos..v.span.start).ok_or("Нет начала списка")?;
    if prefix.trim() == "[" {
        let suffix = src[v.span.end..].trim_start_matches(' ');
        let close = suffix
            .strip_prefix(',')
            .unwrap_or(suffix)
            .trim_start_matches(' ');
        if !close.starts_with(']') {
            return Err("Не удалось отделить конец списка".into());
        }
        let open = pos + prefix.find('[').ok_or("Нет начала списка")?;
        return Ok((open..src.len() - close.len() + 1, token));
    }

    // One block item. Retain the header comment, intervening blank lines and
    // standalone comments. An item comment stays on its own indented line.
    replace_block_item(src, v, Some((pos, &token)))
}

pub(super) fn replace_block_item(
    src: &str,
    v: &Value,
    header: Option<(usize, &str)>,
) -> Result<(Range<usize>, String)> {
    let item = src[..v.span.start]
        .rfind('\n')
        .ok_or("Нет строки элемента")?
        + 1;
    let end = v.span.end + src[v.span.end..].find('\n').ok_or("Нет конца строки")? + 1;
    let suffix = &src[v.span.end..end];
    let (pos, mut replacement) = match header {
        Some((pos, token)) => (pos, format!(" {token}{}", &src[pos..item])),
        None => (item, String::new()),
    };
    if suffix.trim_start().starts_with('#') {
        let prefix = &src[item..v.span.start];
        replacement.push_str(&prefix[..prefix.len() - prefix.trim_start().len()]);
        replacement.push_str(suffix.trim_start());
    } else if !suffix.trim().is_empty() {
        return Err("Не удалось сохранить комментарий списка".into());
    }
    Ok((pos..end, replacement))
}

/// Delete a whole property or a single list item, preserving every surviving token.
pub fn removal(src: &str, key: &str, index: Option<usize>) -> Result<(Range<usize>, String)> {
    let data = match fields(src) {
        Ok(fields) => fields,
        Err(_) if index.is_some() => return super::leaves::list_edit(src, key, index, &[]),
        Err(_) => return super::leaves::delete_leaf(src, key),
    };
    let field = data
        .iter()
        .find(|f| f.key == key && !f.read_only)
        .ok_or("Свойство недоступно")?;
    let start = line_start(src, field.row)?;
    let (span, token) = if let Some(i) = index {
        let v = field
            .values
            .get(i)
            .filter(|_| field.list)
            .ok_or("Нет такого элемента списка")?;
        let pos = start + key.len() + 1;
        if src[pos..v.span.start].contains('\n') {
            let header = (field.values.len() == 1).then_some((pos, "[]"));
            replace_block_item(src, v, header)?
        } else {
            // Inline values are already parsed. Never split a quoted value on a comma.
            let span = if let Some(next) = field.values.get(i + 1) {
                v.span.start..next.span.start
            } else if i > 0 {
                field.values[i - 1].span.end..v.span.end
            } else {
                v.span.clone()
            };
            (span, String::new())
        }
    } else {
        remove(src, field, start)?
    };
    let mut updated = src.to_owned();
    updated.replace_range(span.clone(), &token);
    let next = fields(&updated)?;
    let mut expected = data.iter().filter(|f| index.is_some() || f.key != key);
    let error = "Удаление затрагивает другие данные заметки";
    if body(src) != body(&updated) {
        return Err(error.into());
    }
    for actual in &next {
        let old = expected.next().ok_or(error)?;
        if old.key != actual.key || old.list != actual.list {
            return Err(error.into());
        }
        let mut values = old
            .values
            .iter()
            .enumerate()
            .filter(|(i, _)| old.key != key || Some(*i) != index);
        for value in &actual.values {
            let (_, original) = values.next().ok_or(error)?;
            if original.kind != value.kind
                || src[original.span.clone()] != updated[value.span.clone()]
            {
                return Err(error.into());
            }
        }
        if values.next().is_some() {
            return Err(error.into());
        }
    }
    if expected.next().is_some() {
        return Err(error.into());
    }
    Ok((span, token))
}

/// Operate on normalized editor text. The caller must check revision and persist via Vault.
pub fn change(src: &str, action: Action, key: &str, value: &str) -> Result<(Range<usize>, String)> {
    change_staged(src, action, key, value, &[])
}

/// A list draft produces one insertion in source coordinates. No splitting
/// on punctuation, and the empty input after staging is not another item.
pub fn change_staged(
    src: &str,
    action: Action,
    key: &str,
    value: &str,
    staged: &[String],
) -> Result<(Range<usize>, String)> {
    if !staged.is_empty() && !matches!(action, Action::Add(Format::List) | Action::Append) {
        return Err("Сначала завершите редактирование списка".into());
    }
    if action.is_move() {
        return super::reorder::change_order(src, key, action);
    }
    if let Action::RemoveItem(index) = action {
        return removal(src, key, Some(index));
    }
    if action == Action::Delete {
        return removal(src, key, None);
    }
    if let Action::Value(index) = action {
        return edit(src, key, index, value);
    }
    let mut items: Vec<&str> = staged.iter().map(String::as_str).collect();
    if !value.is_empty() || staged.is_empty() {
        items.push(value);
    }
    let data = match fields(src) {
        Ok(fields) => fields,
        Err(_) if matches!(action, Action::Add(_)) => {
            let Action::Add(format) = action else {
                unreachable!()
            };
            let encoded = if staged.is_empty() {
                encode(format, value)?
            } else {
                let tokens = items
                    .iter()
                    .map(|s| encode(Format::Text, s))
                    .collect::<Result<Vec<_>>>()?;
                format!("[{}]", tokens.join(", "))
            };
            return super::leaves::add_leaf(src, key, format, &encoded);
        }
        Err(_) if matches!(action, Action::Convert(_)) => {
            let Action::Convert(format) = action else {
                unreachable!()
            };
            return super::leaves::convert_leaf(src, key, format);
        }
        Err(_) if action == Action::Rename => return super::leaves::rename_leaf(src, key, value),
        Err(_) if action == Action::Append => {
            if staged.is_empty()
                && super::panel_fields(src)?
                    .iter()
                    .any(|f| f.key == key && !f.list && f.values.is_empty())
            {
                return fill_blank(src, key, Format::Text, value);
            }
            return super::leaves::list_edit(src, key, None, &items);
        }
        Err(e) => return Err(e),
    };
    let tokens = || {
        items
            .iter()
            .map(|s| encode(Format::Text, s))
            .collect::<Result<Vec<_>>>()
    };
    let (span, token) = if let Action::Add(format) = action {
        check_name(&data, key, None)?;
        let encoded = if staged.is_empty() {
            encode(format, value)?
        } else {
            format!("[{}]", tokens()?.join(", "))
        };
        let first = src.split_inclusive('\n').next().unwrap_or_default();
        let newline = if first.ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let line = format!("{key}: {encoded}{newline}");
        if matches!(first, "---\n" | "---\r\n") {
            let i = src
                .split_inclusive('\n')
                .skip(1)
                .take_while(|line| !matches!(line.trim_end_matches(['\r', '\n']), "---" | "..."))
                .map(str::len)
                .sum::<usize>()
                + first.len();
            (i..i, line)
        } else {
            (0..0, format!("---{newline}{line}---{newline}"))
        }
    } else {
        let field = data
            .iter()
            .find(|f| f.key == key)
            .ok_or("Свойство не найдено")?;
        let start = line_start(src, field.row)?;
        match action {
            Action::Convert(format) => convert(src, field, start + field.key.len() + 1, format)?,
            Action::Rename => {
                check_name(&data, value, Some(key))?;
                (start..start + key.len(), value.into())
            }
            Action::Append => {
                if !staged.is_empty() && (!field.list || field.read_only) {
                    return Err("Выберите редактируемый список".into());
                }
                append(src, field, start, &tokens()?)?
            }
            _ => unreachable!(),
        }
    };
    let mut updated = src.to_owned();
    updated.replace_range(span.clone(), &token);
    let next = fields(&updated)?;
    let expected = data.len() + usize::from(matches!(action, Action::Add(_)));
    if body(&updated) != body(src) || next.len() != expected {
        return Err("Не удалось сохранить структуру документа".into());
    }
    if !staged.is_empty() {
        let old = data
            .iter()
            .find(|f| f.key == key)
            .map_or(&[][..], |f| f.values.as_slice());
        let list = next
            .iter()
            .find(|f| f.key == key && f.list)
            .ok_or("Список не распознан")?;
        if list.values.len() != old.len() + items.len()
            || old
                .iter()
                .zip(&list.values)
                .any(|(a, b)| a.kind != b.kind || a.text != b.text)
            || list.values[old.len()..]
                .iter()
                .zip(items)
                .any(|(v, s)| v.kind != Kind::Text || v.text != s)
        {
            return Err("Не удалось сохранить значения списка без изменений".into());
        }
    }
    if let Action::Convert(format) = action {
        for (old, new) in data.iter().zip(&next) {
            if old.key != new.key
                || old.values.len() != new.values.len()
                || old.values.iter().zip(&new.values).any(|(a, b)| {
                    a.text != b.text
                        || ((old.key != key || format == Format::List) && a.kind != b.kind)
                })
                || (if old.key == key {
                    new.format() != Some(format)
                } else {
                    old.format() != new.format()
                })
            {
                return Err("Преобразование изменило данные. Операция отменена".into());
            }
        }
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

#[test]
fn flat_add_and_append_keep_crlf() {
    let mut src = "---\r\ntags:\r\n  - a # original\r\n...\r\nBody\r\n".to_owned();
    for (action, key, value) in [
        (Action::Append, "tags", "b"),
        (Action::Add(Format::Number), "n", "3"),
    ] {
        let (span, token) = change(&src, action, key, value).unwrap();
        src.replace_range(span, &token);
    }
    assert_eq!(
        src,
        "---\r\ntags:\r\n  - a # original\r\n  - \"b\"\r\nn: 3\r\n...\r\nBody\r\n"
    );
}
