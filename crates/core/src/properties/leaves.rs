//! Bounded edits of scalar leaves and lists in independently parsed YAML mappings.
mod structure;
use super::*;
use serde_json::Value as Json;
use std::collections::BTreeMap;
pub use structure::can_delete_field;
pub(super) use structure::{add_leaf, delete_leaf};
type Anchors = BTreeMap<String, Range<usize>>;

pub fn panel_fields(src: &str) -> Result<Vec<Field>> {
    fields(src).or_else(|error| projection(src).ok_or(error))
}

pub fn values_only(fields: &[Field]) -> bool {
    fields.iter().any(|f| !f.read_only && f.key.contains('.'))
}

impl Field {
    pub fn allows_nested_edit(&self, action: Action) -> bool {
        !self.read_only
            && match action {
                Action::Value(i) => i < self.values.len(),
                Action::Rename | Action::Delete | Action::MoveProperty(_) => true,
                Action::Convert(_) => self.format().is_some(),
                Action::Append => self.list || self.values.is_empty(),
                Action::MoveItem { from, to } => {
                    self.list && from != to && from < self.values.len() && to < self.values.len()
                }
                Action::RemoveItem(i) => self.list && i < self.values.len(),
                _ => false,
            }
    }
}

fn typed(value: &Value) -> Option<Json> {
    match value.kind {
        Kind::Boolean => Some(Json::Bool(value.text.parse().ok()?)),
        Kind::Number => Some(Json::Number(value.text.parse().ok()?)),
        _ => Some(Json::String(value.text.clone())),
    }
}

// Build the expected tree independently of the YAML parser. The two must
// agree on every key, scalar type and list element before and after a patch.
fn tree(fields: &[Field]) -> Option<Json> {
    let mut root = Json::Object(Default::default());
    for field in fields {
        let mut at = root.as_object_mut()?;
        let mut path = field.key.split('.').peekable();
        while let Some(key) = path.next() {
            if path.peek().is_none() {
                let value = if field.list {
                    Json::Array(field.values.iter().map(typed).collect::<Option<_>>()?)
                } else {
                    match field.values.first() {
                        Some(value) => typed(value)?,
                        None => Json::Null,
                    }
                };
                if at.insert(key.to_owned(), value).is_some() {
                    return None;
                }
                break;
            }
            at = at
                .entry(key)
                .or_insert_with(|| Json::Object(Default::default()))
                .as_object_mut()?;
        }
    }
    Some(root)
}

fn mapping_entry<'a>(header: &str, content: &'a str) -> Option<(String, &'a str, Range<usize>)> {
    let (key, raw) = content.split_once(':')?;
    let start = (key.as_ptr() as usize).checked_sub(header.as_ptr() as usize)?;
    let span = start..start + key.len();
    let quoted = key.starts_with(['\'', '"']);
    if key.trim() != key || (!quoted && !raw.is_empty() && !raw.starts_with(' ')) {
        return None;
    }
    let key = if quoted {
        atom(header, key)?.text
    } else {
        key.to_owned()
    };
    if key.is_empty()
        || key.trim() != key
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || " _-".contains(c))
    {
        return None;
    }
    Some((key, raw.trim(), span))
}

// Split only between siblings. Keep slices of the original header so that
// atom() can record the exact token span even when two values are identical.
fn flow_items(raw: &str) -> Option<Vec<&str>> {
    let mut stack = Vec::new();
    let mut quote = None;
    let mut items = Vec::new();
    let mut start = 0;
    let mut chars = raw.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some('"') if c == '\\' => {
                chars.next()?;
            }
            Some('\'') if c == '\'' && chars.peek().is_some_and(|(_, next)| *next == '\'') => {
                chars.next();
            }
            Some(q) if c == q => quote = None,
            Some(_) => (),
            None => match c {
                '\'' | '"' => quote = Some(c),
                '{' | '[' if stack.len() >= 16 => return None,
                '{' => stack.push('}'),
                '[' => stack.push(']'),
                '}' | ']' => {
                    if stack.pop() != Some(c) {
                        return None;
                    }
                }
                ',' if stack.is_empty() => {
                    let item = raw[start..i].trim();
                    if item.is_empty() {
                        return None;
                    }
                    items.push(item);
                    start = i + 1;
                }
                _ => (),
            },
        }
    }
    if quote.is_some() || !stack.is_empty() {
        return None;
    }
    let last = raw[start..].trim();
    if !last.is_empty() {
        items.push(last);
    }
    Some(items)
}

fn flatten(
    header: &str,
    row: usize,
    path: &str,
    raw: &str,
    names: &mut Anchors,
    out: &mut Vec<Field>,
) -> Option<()> {
    if let Some(inner) = raw.strip_prefix('{') {
        if path.matches('.').count() >= 16 {
            return None;
        }
        let items = flow_items(inner.strip_suffix('}')?)?;
        if items.is_empty() {
            return None;
        }
        for item in items {
            let (key, value, span) = mapping_entry(header, item)?;
            let child = format!("{path}.{key}");
            if child.len() > 1024 || names.insert(child.to_lowercase(), span).is_some() {
                return None;
            }
            flatten(header, row, &child, value, names, out)?;
        }
        return Some(());
    }
    let list = raw.starts_with('[');
    let values = if list {
        flow_items(raw.strip_prefix('[')?.strip_suffix(']')?)?
            .into_iter()
            .map(|v| atom(header, v))
            .collect::<Option<Vec<_>>>()?
    } else if raw.is_empty() {
        Vec::new()
    } else {
        vec![atom(header, raw)?]
    };
    out.push(Field {
        key: path.to_owned(),
        row,
        values,
        list,
        read_only: false,
    });
    Some(())
}

fn projection(src: &str) -> Option<Vec<Field>> {
    located_leaves(src).map(|(fields, _)| fields)
}

pub(crate) fn located_leaves(src: &str) -> Option<(Vec<Field>, Anchors)> {
    let size = src.len() - body(src).len();
    if size == 0 || size > MAX_HEADER {
        return None;
    }
    let header = &src[..size];
    let mut parents: Vec<(usize, String)> = Vec::new();
    let mut names = Anchors::new();
    let mut children = BTreeMap::new();
    let mut out: Vec<Field> = Vec::new();
    let mut sequence = None;
    for (row, line) in header.lines().enumerate().skip(1) {
        if matches!(line, "---" | "...") {
            break;
        }
        let line = split(line, '#')?.0.trim_end();
        if line.is_empty() {
            continue;
        }
        if line.contains('\t') {
            return None;
        }
        let content = line.trim_start_matches(' ');
        let indent = line.len() - content.len();
        while parents.last().is_some_and(|p| p.0 >= indent) {
            parents.pop();
        }
        let prefix = if let Some((_, name)) = parents.last() {
            if *children.entry(name.clone()).or_insert(indent) != indent {
                return None;
            }
            format!("{name}.")
        } else if indent == 0 {
            String::new()
        } else {
            return None;
        };
        if let Some(raw) = content.strip_prefix("- ") {
            let (_, name) = parents.last()?;
            if sequence.as_ref() != Some(name) {
                let parent = out.pop()?;
                if parent.key != *name || !parent.values.is_empty() || parent.list {
                    return None;
                }
                out.push(Field {
                    list: true,
                    ..parent
                });
                sequence = Some(name.clone());
            }
            out.last_mut()?.values.push(atom(header, raw)?);
            continue;
        }
        sequence = None;
        let (key, raw, span) = mapping_entry(header, content)?;
        let path = prefix + &key;
        if path.len() > 1024 || names.insert(path.to_lowercase(), span).is_some() {
            return None;
        }
        if let Some((_, parent)) = parents.last()
            && out
                .last()
                .is_some_and(|f| f.key == *parent && f.values.is_empty() && !f.list)
        {
            out.pop();
        }
        let raw = raw.trim();
        if raw.is_empty() {
            if parents.len() >= 16 {
                return None;
            }
            parents.push((indent, path.clone()));
        }
        flatten(header, row, &path, raw, &mut names, &mut out)?;
    }
    if !values_only(&out) {
        return None;
    }
    let actual = Json::Object(property_values(header).ok()?.into_iter().collect());
    (tree(&out)? == actual).then_some((out, names))
}

pub(super) fn edit_leaf(
    src: &str,
    key: &str,
    index: usize,
    input: &str,
    parse_error: String,
) -> Result<(Range<usize>, String)> {
    if input.len() > MAX_HEADER {
        return Err("Слишком большой YAML".into());
    }
    let mut expected = projection(src).ok_or(parse_error)?;
    let value = expected
        .iter_mut()
        .find(|f| f.key == key)
        .and_then(|f| f.values.get_mut(index))
        .ok_or("Свойство не найдено")?;
    let (span, token) = edit_value(src, value, input)?;
    value.text = input.to_owned();
    let mut after = src[..src.len() - body(src).len()].to_owned();
    after.replace_range(span.clone(), &token);
    let next = projection(&after).ok_or("Проверьте значение и размер YAML")?;
    if tree(&expected).ok_or("Проверьте тип значения")?
        != tree(&next).ok_or("Ошибка чтения YAML")?
    {
        return Err("Структура YAML изменилась".into());
    }
    Ok((span, token))
}

pub(super) fn convert_leaf(src: &str, key: &str, format: Format) -> Result<(Range<usize>, String)> {
    let (mut expected, anchors) = located_leaves(src).ok_or("Недоступная структура YAML")?;
    let field = expected
        .iter_mut()
        .find(|f| f.key == key)
        .ok_or("Свойство не найдено")?;
    let pos = anchors
        .get(&key.to_lowercase())
        .ok_or("Нет позиции свойства")?
        .end
        + 1;
    let (span, token) = super::changes::convert(src, field, pos, format)?;
    let mut next = src[..src.len() - body(src).len()].to_owned();
    next.replace_range(span.clone(), &token);
    let parsed = projection(&next).ok_or("Проверьте тип и структуру YAML")?;
    let changed = parsed
        .iter()
        .find(|f| f.key == key)
        .ok_or("Свойство потеряно")?;
    if changed.format() != Some(format)
        || changed.values.len() != 1
        || changed.values[0].text != field.values[0].text
        || (format == Format::List && changed.values[0].kind != field.values[0].kind)
    {
        return Err("Смена типа изменит значение свойства".into());
    }
    field.list = changed.list;
    field.values[0].kind = changed.values[0].kind;
    if tree(&expected).ok_or("Проверьте тип значения")?
        != tree(&parsed).ok_or("Ошибка чтения YAML")?
    {
        return Err("Смена типа затронет соседние свойства".into());
    }
    Ok((span, token))
}

// Rename a single leaf within its current parent. Accept either a sibling
// name or the full path shown in the property form. Never move a subtree.
pub(crate) fn sibling_name(key: &str, input: &str) -> Result<String> {
    let (parent, _) = key.rsplit_once('.').unwrap_or(("", key));
    let leaf = match input.rsplit_once('.') {
        None => input,
        Some((base, name)) if !parent.is_empty() && base == parent => name,
        _ => return Err("Менять родительский путь нельзя".into()),
    };
    super::changes::check_name(&[], leaf, None)?;
    let next = if parent.is_empty() {
        leaf.to_owned()
    } else {
        format!("{parent}.{leaf}")
    };
    if next.len() > 1024 || next == key {
        return Err("Введите другое имя длиной до 1024 байт".into());
    }
    Ok(next)
}

pub(super) fn rename_leaf(src: &str, key: &str, input: &str) -> Result<(Range<usize>, String)> {
    let (mut expected, anchors) = located_leaves(src).ok_or("Недоступная структура YAML")?;
    let target = sibling_name(key, input)?;
    let folded = key.to_lowercase();
    if target.to_lowercase() != folded && anchors.contains_key(&target.to_lowercase()) {
        return Err("Свойство с таким именем уже есть".into());
    }
    let field = expected
        .iter_mut()
        .find(|f| f.key == key)
        .ok_or("Свойство не найдено")?;
    let span = anchors.get(&folded).ok_or("Нет позиции свойства")?.clone();
    let leaf = target.rsplit('.').next().ok_or("Введите имя")?;
    let token = if src[span.clone()].starts_with('\'') {
        format!("'{leaf}'")
    } else if src[span.clone()].starts_with('"') || !plain(leaf) || kind(leaf) != Kind::Text {
        serde_json::to_string(leaf).map_err(crate::err)?
    } else {
        leaf.to_owned()
    };
    field.key = target;
    let mut next = src[..src.len() - body(src).len()].to_owned();
    next.replace_range(span.clone(), &token);
    let parsed = projection(&next).ok_or("Проверьте имя и структуру YAML")?;
    if tree(&expected).ok_or("Недопустимый путь свойства")?
        != tree(&parsed).ok_or("Ошибка чтения YAML")?
    {
        return Err("Переименование изменит другие свойства".into());
    }
    Ok((span, token))
}

// Mutate only a list that was independently located in the original YAML.
// The returned edit is one splice in source coordinates for editor undo.
pub(super) fn list_edit(
    src: &str,
    key: &str,
    remove: Option<usize>,
    added: &[&str],
) -> Result<(Range<usize>, String)> {
    let (mut expected, anchors) = located_leaves(src).ok_or("Недоступная структура YAML")?;
    let field = expected
        .iter_mut()
        .find(|f| f.key == key && f.list)
        .ok_or("Выберите существующий список")?;
    let pos = anchors
        .get(&key.to_lowercase())
        .ok_or("Нет позиции списка")?
        .end
        + 1;
    let tail = src.get(pos..).ok_or("Нет начала списка")?;
    let inline = tail.trim_start_matches(' ').starts_with('[');
    let (span, token) = if let Some(i) = remove {
        let v = field.values.get(i).ok_or("Нет такого элемента списка")?;
        let patch = if inline {
            let span = if let Some(next) = field.values.get(i + 1) {
                v.span.start..next.span.start
            } else if i > 0 {
                field.values[i - 1].span.end..v.span.end
            } else {
                // A trailing comma is legal in a non-empty flow sequence.
                let suffix = &src[v.span.end..];
                let comma = suffix.trim_start_matches(' ');
                let end = if comma.starts_with(',') {
                    src.len() - comma.len() + 1
                } else {
                    v.span.end
                };
                v.span.start..end
            };
            (span, String::new())
        } else {
            super::changes::replace_block_item(
                src,
                v,
                (field.values.len() == 1).then_some((pos, "[]")),
            )?
        };
        field.values.remove(i);
        patch
    } else {
        if added.is_empty()
            || added.len() > 1024
            || added
                .iter()
                .any(|s| s.len() > MAX_HEADER || s.chars().any(char::is_control))
            || added.iter().map(|s| s.len()).sum::<usize>() > MAX_HEADER
        {
            return Err("Проверьте размер списка и однострочные значения".into());
        }
        let tokens = added
            .iter()
            .map(|s| serde_json::to_string(s).map_err(crate::err))
            .collect::<Result<Vec<_>>>()?;
        let patch = if inline {
            let (at, sep) = match field.values.last() {
                Some(last) => (last.span.end, ", "),
                None => (pos + tail.find('[').ok_or("Нет начала списка")? + 1, ""),
            };
            (at..at, format!("{sep}{}", tokens.join(", ")))
        } else {
            let last = field.values.last().ok_or("Нет элемента списка")?;
            let start = src[..last.span.start]
                .rfind('\n')
                .ok_or("Нет начала строки")?
                + 1;
            let prefix = &src[start..last.span.start];
            let at = last.span.end + src[last.span.end..].find('\n').ok_or("Нет конца строки")? + 1;
            let eol = if src[..at].ends_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let mut lines = String::new();
            for value in tokens {
                lines.push_str(prefix);
                lines.push_str(&value);
                lines.push_str(eol);
                if lines.len() > MAX_HEADER {
                    return Err("Слишком большой YAML".into());
                }
            }
            (at..at, lines)
        };
        field.values.extend(added.iter().map(|s| Value {
            text: (*s).into(),
            kind: Kind::Text,
            quote: Some('"'),
            span: 0..0,
        }));
        patch
    };
    let mut header = src[..src.len() - body(src).len()].to_owned();
    if header.get(span.clone()).is_none() {
        return Err("Правка выходит за пределы YAML".into());
    }
    header.replace_range(span.clone(), &token);
    let actual = projection(&header).ok_or("Проверьте размер и структуру YAML")?;
    if tree(&expected).ok_or("Проверьте значения списка")?
        != tree(&actual).ok_or("Ошибка чтения YAML")?
    {
        return Err("Изменения затрагивают другие свойства".into());
    }
    Ok((span, token))
}

pub(crate) fn replace_leaf_list(src: &mut String, key: &str, values: &[String]) -> Result<()> {
    let mut fields = projection(src).ok_or("Недоступная структура YAML")?;
    let field = fields
        .iter_mut()
        .find(|f| f.key == key && f.list && f.values.len() == values.len())
        .ok_or("Сохраните число элементов списка в YAML")?;
    let header = src.len() - body(src).len();
    let mut next = String::new();
    let mut cursor = 0;
    for (value, input) in field.values.iter_mut().zip(values) {
        let (span, token) = edit_value(src, value, input)?;
        next.push_str(
            src.get(cursor..span.start)
                .ok_or("Недоступная позиция YAML")?,
        );
        next.push_str(&token);
        if next.len() > MAX_HEADER {
            return Err("Слишком большой YAML".into());
        }
        cursor = span.end;
        value.text.clone_from(input);
    }
    next.push_str(&src[cursor..header]);
    let parsed = projection(&next).ok_or("Проверьте значения списка YAML")?;
    if tree(&fields).ok_or("Проверьте типы списка")? != tree(&parsed).ok_or("Ошибка чтения YAML")?
    {
        return Err("Структура YAML изменилась".into());
    }
    src.replace_range(..header, &next);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fill_one_nested_blank() {
        let mut src = "---\r\na:\r\n  'b': # keep\r\n  c: true\r\n---\r\nbody".to_owned();
        let (span, token) = change(&src, Action::Append, "a.b", "true").unwrap();
        src.replace_range(span, &token);
        assert_eq!(
            src,
            "---\r\na:\r\n  'b': \"true\" # keep\r\n  c: true\r\n---\r\nbody"
        );
        assert!(fill_blank(&src, "a.b", Format::Number, "2").is_err());
    }

    #[test]
    fn convert_one_nested_value() {
        let src = "---\na: {b: ['42', ], c: 42} # keep\n---\nbody";
        let (span, token) = convert_leaf(src, "a.b", Format::Number).unwrap();
        let mut next = src.to_owned();
        next.replace_range(span, &token);
        assert_eq!(next, "---\na: {b: 42, c: 42} # keep\n---\nbody");
        assert!(convert_leaf("---\na:\n  b: [1, 2]\n---\n", "a.b", Format::Text).is_err());
    }

    #[test]
    fn rename_only_the_reviewed_leaf() {
        let src = "---\nteam: {meta: {'name': Ice, id: 2}, name: Snow} # keep\n---\nBody";
        for input in ["label", "team.meta.label"] {
            let (r, token) = change(src, Action::Rename, "team.meta.name", input).unwrap();
            let mut next = src.to_owned();
            next.replace_range(r, &token);
            assert_eq!(next, src.replace("'name'", "'label'"));
        }
        for invalid in ["team.label", "ID", "team.meta.id", "a.b", "", "  name"] {
            assert!(change(src, Action::Rename, "team.meta.name", invalid).is_err());
        }
        assert!(change(src, Action::Rename, "team.meta", "other").is_err());
    }

    #[test]
    fn nested_list_splices_preserve_comments_types_and_body() {
        let mut src = "---\r\nmeta:\r\n  tags: # list\r\n    - 'x' # one\r\n    - true # two\r\n  extra: {tags: [\"a,b\", ], count: 2}\r\n---\r\nBody".to_string();
        let mut apply = |key, op, input| {
            let (r, token) = change(&src, op, key, input).unwrap();
            src.replace_range(r, &token);
        };
        apply("meta.tags", Action::MoveItem { from: 1, to: 0 }, "");
        apply("meta.tags", Action::Append, "007");
        apply("meta.tags", Action::RemoveItem(1), "");
        apply("meta.extra.tags", Action::RemoveItem(0), "");
        apply("meta.extra.tags", Action::Append, "a,b");
        assert_eq!(
            src,
            "---\r\nmeta:\r\n  tags: # list\r\n    - true # two\r\n    # one\r\n    - \"007\"\r\n  extra: {tags: [\"a,b\" ], count: 2}\r\n---\r\nBody"
        );
        assert!(change(&src, Action::Delete, "meta.tags", "").is_ok());
        assert!(change(&src, Action::Append, "meta.extra.count", "3").is_err());
    }

    #[test]
    fn inline_mapping_preserves_quoted_delimiters_and_siblings() {
        let src = "---\r\nteam: {name: 'x, }', meta: {\"rank\":2, tags: ['x, }', 'O''Neil']}} # keep\r\n---\r\nbody";
        let (span, token) = edit(src, "team.meta.tags", 0, "Snow").unwrap();
        let mut next = src.to_owned();
        next.replace_range(span, &token);
        assert_eq!(next, src.replace("['x, }'", "['Snow'"));
        assert!(edit(src, "team.meta.rank", 0, "bad").is_err());
        for value in [
            "{x: 1, X: 2}",
            "{x: [a, {y: 2}]}",
            "{x: [1, 2}",
            "{'x.y': 1}",
        ] {
            assert!(panel_fields(&format!("---\nteam: {value}\n---\n")).is_err());
        }
    }

    #[test]
    fn blank_siblings_stay_null_during_nested_edits() {
        let source = "---
blank: # keep
team:
  name: Ice
  pending:
  labels: []
---
Body";
        let (r, token) = edit(source, "team.name", 0, "Snow").unwrap();
        let mut next = source.to_owned();
        next.replace_range(r, &token);
        assert_eq!(next, source.replace("Ice", "Snow"));
        assert!(edit(source, "team.pending", 0, "new").is_err());
        assert!(edit(source, "blank", 0, "new").is_err());
    }

    #[test]
    fn block_mapping_only_changes_the_reviewed_scalar() {
        let raw = "---\r\nteam:\r\n  name: 'Лёд' # keep\r\n  flags:\r\n    - true\r\n    - false\r\ntags: [a, b]\r\n---\r\nbody";
        let all = panel_fields(raw).unwrap();
        assert_eq!(all[0].key, "team.name");
        assert_eq!(all[1].values.len(), 2);
        for (key, index, input, before, after) in [
            ("team.name", 0, "O'Neil", "'Лёд'", "'O''Neil'"),
            ("team.flags", 1, "true", "false", "true"),
        ] {
            let (r, token) = change(raw, Action::Value(index), key, input).unwrap();
            let mut copy = raw.to_owned();
            copy.replace_range(r, &token);
            assert_eq!(copy, raw.replacen(before, after, 1));
        }
        let (span, token) = change(raw, Action::Delete, "team.name", "").unwrap();
        let mut copy = raw.to_owned();
        copy.replace_range(span, &token);
        assert_eq!(copy, raw.replace("name: 'Лёд' # keep", "# keep"));
        for body in [
            "  a: &x 7",
            "  a: 1\n  A: 2",
            "  a: |\n    body",
            "  a: 1\nteam.a: 2",
        ] {
            let text = format!("---\nteam:\n{body}\n---\n");
            assert!(panel_fields(&text).is_err());
        }
    }
}
