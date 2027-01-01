use super::*;
use crate::properties::{self as yaml, Action, Format};

#[derive(serde::Serialize)]
pub enum PropertyOperation<'a> {
    Set(Option<Format>, &'a str),
    Rename(&'a str),
    Remove(Option<usize>),
    Append(&'a str),
    MoveItem { from: usize, to: usize },
    MoveField(usize),
    SetItem(usize, &'a str),
    Convert(Format),
}

pub struct PropertyEdit {
    owner: VaultReader,
    path: String,
    revision: String,
    updated: String,
    token: String,
    before: String,
    after: String,
    line: usize,
}

fn replace_list(
    text: &mut String,
    key: &str,
    field: Option<&yaml::Field>,
    raw: &str,
    nested: bool,
) -> Result<()> {
    let values: Vec<String> = serde_json::from_str(raw).map_err(|_| "Нужен JSON-массив строк")?;
    if nested && field.is_some_and(|f| f.list && f.values.len() == values.len()) {
        return yaml::replace_leaf_list(text, key, &values);
    }
    if values.len() > 256 || field.is_some_and(|f| f.values.len() > 256) {
        return Err("Для замены поддерживаются списки до 256 элементов".into());
    }
    let Some(field) = field else {
        let (range, insert) =
            yaml::change_staged(text, Action::Add(Format::List), key, "", &values)?;
        text.replace_range(range, &insert);
        return Ok(());
    };
    if !field.list && !field.values.is_empty() {
        return Err("Сначала преобразуйте свойство в список".into());
    }
    let old = field.values.len();
    let header = text.len() - yaml::body(text).len();
    let mut next = text[..header].to_owned();
    if !field.list {
        let (span, value) = yaml::fill_blank(&next, key, Format::List, "")?;
        next.replace_range(span, &value);
    }
    // Shrink in the draft before growing any scalar near the header size limit.
    for i in (values.len()..old).rev() {
        let (span, value) = yaml::removal(&next, key, Some(i))?;
        next.replace_range(span, &value);
    }
    if nested {
        yaml::replace_leaf_list(&mut next, key, &values[..old.min(values.len())])?;
    } else {
        // Removing trailing items leaves all surviving token offsets unchanged.
        for (value, item) in field.values.iter().zip(&values).rev() {
            if value.text != *item {
                let (span, token) = yaml::edit_value(&next, value, item)?;
                next.replace_range(span, &token);
            }
        }
    }
    if values.len() > old {
        let (span, value) = yaml::change_staged(&next, Action::Append, key, "", &values[old..])?;
        next.replace_range(span, &value);
    }
    text.replace_range(..header, &next);
    Ok(())
}

fn take_property(
    map: &mut std::collections::BTreeMap<String, serde_json::Value>,
    key: &str,
) -> Option<serde_json::Value> {
    if let Some(value) = map.remove(key) {
        return Some(value);
    }
    let (parent, rest) = key.split_once('.')?;
    let mut node = map.get_mut(parent)?;
    let mut parts = rest.split('.').peekable();
    while let Some(part) = parts.next() {
        let object = node.as_object_mut()?;
        if parts.peek().is_none() {
            return object.remove(part);
        }
        node = object.get_mut(part)?;
    }
    None
}

impl PropertyEdit {
    pub fn prepare(
        reader: &VaultReader,
        path: &str,
        name: &str,
        op: PropertyOperation<'_>,
    ) -> Result<Self> {
        let mut owner = reader.for_plan()?;
        owner.select(path)?;
        let (text, revision) = owner.read(path)?;
        if text.starts_with('\u{feff}') {
            return Err(UNAVAILABLE.into());
        }
        let mut previous = yaml::property_values(&text)?;
        let fields = yaml::panel_fields(&text)?;
        let normalized = name.to_lowercase();
        let mut candidates = fields.iter().filter(|f| f.key.to_lowercase() == normalized);
        let field = candidates.next();
        if candidates.next().is_some() || field.is_some_and(|f| f.read_only) {
            return Err("Свойство неоднозначно или доступно только для чтения".into());
        }
        let only = yaml::values_only(&fields);
        if only
            && !(field.is_none() && matches!(op, PropertyOperation::Set(..)))
            && !field.is_some_and(|f| match op {
                PropertyOperation::Set(..) => true,
                PropertyOperation::Rename(_) | PropertyOperation::MoveField(_) => true,
                PropertyOperation::Convert(kind) => f.allows_nested_edit(Action::Convert(kind)),
                PropertyOperation::Append(_) => f.list,
                PropertyOperation::MoveItem { from, to } => {
                    f.allows_nested_edit(Action::MoveItem { from, to })
                }
                PropertyOperation::SetItem(i, _) => {
                    f.list && f.allows_nested_edit(Action::Value(i))
                }
                PropertyOperation::Remove(Some(i)) => f.allows_nested_edit(Action::RemoveItem(i)),
                PropertyOperation::Remove(None) => yaml::can_delete_field(&fields, &f.key),
            })
        {
            return Err("Выберите доступную операцию для существующего поля YAML".into());
        }
        let key = field.map_or(name, |f| &f.key);
        let mut next = text.clone();
        let renamed;
        let mut target = key;
        let mut expected = None;
        let mut removed = false;
        let edit = match op {
            PropertyOperation::Set(format, value) => {
                let current = field.and_then(|f| f.format());
                let fmt = format.or(current).unwrap_or(Format::Text);
                if current.is_some_and(|f| f != fmt) {
                    return Err("Тип отличается. Используйте property:convert".into());
                }
                expected = Some(fmt);
                if fmt == Format::List {
                    replace_list(&mut next, key, field, value, only)?;
                    None
                } else {
                    Some(match field {
                        None => yaml::change(&text, Action::Add(fmt), key, value)?,
                        Some(f) if f.values.is_empty() => yaml::fill_blank(&text, key, fmt, value)?,
                        Some(_) => yaml::change(&text, Action::Value(0), key, value)?,
                    })
                }
            }
            PropertyOperation::MoveField(to) => {
                Some(yaml::change(&text, Action::MoveProperty(to), key, "")?)
            }
            PropertyOperation::MoveItem { from, to } => {
                expected = Some(Format::List);
                Some(yaml::change(&text, Action::MoveItem { from, to }, key, "")?)
            }
            PropertyOperation::SetItem(i, value) => {
                if !field.is_some_and(|f| f.list && i < f.values.len()) {
                    return Err("Нет такого элемента списка".into());
                }
                expected = Some(Format::List);
                Some(yaml::edit(&text, key, i, value)?)
            }
            PropertyOperation::Rename(new_name) => {
                target = if only {
                    renamed = yaml::sibling_name(key, new_name)?;
                    renamed.as_str()
                } else {
                    new_name
                };
                Some(yaml::change(&text, Action::Rename, key, new_name)?)
            }
            PropertyOperation::Remove(index) => {
                removed = index.is_none();
                Some(yaml::removal(&text, key, index)?)
            }
            PropertyOperation::Append(value) => {
                expected = Some(Format::List);
                Some(yaml::change(&text, Action::Append, key, value)?)
            }
            PropertyOperation::Convert(fmt) => {
                expected = Some(fmt);
                Some(yaml::change(&text, Action::Convert(fmt), key, "")?)
            }
        };
        if let Some((span, value)) = edit {
            next.replace_range(span, &value);
        }
        if text == next {
            return Err("Изменений нет".into());
        }
        let mut after_values = yaml::property_values(&next)?;
        let old = take_property(&mut previous, key);
        let new = take_property(&mut after_values, target);
        let parsed = yaml::panel_fields(&next)?;
        let actual = parsed.iter().find(|f| f.key == target);
        if yaml::body(&next) != yaml::body(&text)
            || previous != after_values
            || new.is_none() != removed
            || actual.is_none() != removed
            || expected.is_some_and(|fmt| actual.and_then(|f| f.format()) != Some(fmt))
            || matches!(
                op,
                PropertyOperation::Rename(_) | PropertyOperation::MoveField(_)
            ) && old != new
        {
            return Err("Не удалось сохранить структуру YAML".into());
        }
        if let PropertyOperation::SetItem(i, input) = op {
            let before = field.ok_or(UNAVAILABLE)?;
            let after = actual.ok_or(UNAVAILABLE)?;
            if before.values.len() != after.values.len()
                || before
                    .values
                    .iter()
                    .zip(&after.values)
                    .enumerate()
                    .any(|(j, (a, b))| {
                        a.kind != b.kind || b.text != if i == j { input } else { a.text.as_str() }
                    })
            {
                return Err("YAML изменил тип или значение элемента".into());
            }
        }
        if let PropertyOperation::Set(_, value) = op {
            let f = actual.ok_or(UNAVAILABLE)?;
            let wanted = if f.list {
                serde_json::from_str::<Vec<String>>(value).map_err(err)?
            } else {
                vec![value.to_string()]
            };
            if !f.values.iter().map(|v| &v.text).eq(wanted.iter()) {
                return Err("YAML изменил значение".into());
            }
        }
        let note = owner.index.read(path)?;
        if note.rev != revision || encode(&next, note.bom, note.crlf)?.len() > LIMIT as usize {
            return Err(UNAVAILABLE.into());
        }
        let mut hash = owner.index.revision_hasher(path);
        hash.update(b"ckobs-property-v1\0");
        hash.update(&serde_json::to_vec(&(&revision, name, &op)).map_err(err)?);
        hash.update(next.as_bytes());
        let token = hash.finalize().to_hex().to_string();
        let header = |src: &str| src.len() - yaml::body(src).len();
        let a = &text[..header(&text)];
        let b = &next[..header(&next)];
        let mut line = 1;
        let mut start = 0;
        for (x, y) in a.split_inclusive('\n').zip(b.split_inclusive('\n')) {
            if x != y {
                break;
            }
            line += 1;
            start += x.len();
        }
        let suffix: usize = a[start..]
            .split_inclusive('\n')
            .rev()
            .zip(b[start..].split_inclusive('\n').rev())
            .take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len())
            .sum();
        let before = a[start..a.len() - suffix].to_string();
        let after = b[start..b.len() - suffix].to_string();
        Ok(Self {
            owner,
            path: path.to_owned(),
            revision,
            updated: next,
            token,
            before,
            after,
            line,
        })
    }
    pub fn preview(&self) -> (usize, &str, &str) {
        (self.line, &self.before, &self.after)
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn commit(self, token: &str) -> Result<String> {
        if token != self.token {
            return Err("Изменились параметры или файл. Повторите предпросмотр".into());
        }
        self.owner.check()?;
        self.owner.file(&self.path)?;
        self.owner
            .index
            .save(&self.path, &self.revision, &self.updated)
    }
}
