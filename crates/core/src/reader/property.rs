use super::*;
use crate::properties::{self as yaml, Action, Format};

#[derive(serde::Serialize)]
pub enum PropertyOperation<'a> {
    Set(Option<Format>, &'a str),
    Rename(&'a str),
    Remove(Option<usize>),
    Append(&'a str),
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
) -> Result<()> {
    let values: Vec<String> = serde_json::from_str(raw).map_err(|_| "Нужен JSON-массив строк")?;
    if values.len() > 256 || field.is_some_and(|f| f.values.len() > 256) {
        return Err("Для замены поддерживаются списки до 256 элементов".into());
    }
    let Some(field) = field else {
        let (range, insert) =
            yaml::change_staged(text, Action::Add(Format::List), key, "", &values)?;
        text.replace_range(range, &insert);
        return Ok(());
    };
    if !field.list {
        return Err("Сначала преобразуйте свойство в список".into());
    }
    let old = field.values.len();
    // Value edits use independent source coordinates. Apply in descending order.
    let mut changes = Vec::new();
    for (value, item) in field.values.iter().zip(&values) {
        if value.text != *item {
            changes.push(yaml::edit_value(text, value, item)?);
        }
    }
    for (span, value) in changes.into_iter().rev() {
        text.replace_range(span, &value);
    }
    if values.len() > old {
        let (span, value) = yaml::change_staged(text, Action::Append, key, "", &values[old..])?;
        text.replace_range(span, &value);
    }
    for i in (values.len()..old).rev() {
        let (span, value) = yaml::removal(text, key, Some(i))?;
        text.replace_range(span, &value);
    }
    Ok(())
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
        let fields = yaml::fields(&text)?;
        let normalized = name.to_lowercase();
        let mut candidates = fields.iter().filter(|f| f.key.to_lowercase() == normalized);
        let field = candidates.next();
        if candidates.next().is_some() || field.is_some_and(|f| f.read_only) {
            return Err("Свойство неоднозначно или доступно только для чтения".into());
        }
        let key = field.map_or(name, |f| &f.key);
        let mut next = text.clone();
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
                    replace_list(&mut next, key, field, value)?;
                    None
                } else {
                    Some(match field {
                        None => yaml::change(&text, Action::Add(fmt), key, value)?,
                        Some(f) if f.values.is_empty() => yaml::fill_blank(&text, key, fmt, value)?,
                        Some(_) => yaml::change(&text, Action::Value(0), key, value)?,
                    })
                }
            }
            PropertyOperation::Rename(new_name) => {
                target = new_name;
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
        let old = previous.remove(key);
        let new = after_values.remove(target);
        let parsed = yaml::fields(&next)?;
        let actual = parsed.iter().find(|f| f.key == target);
        if yaml::body(&next) != yaml::body(&text)
            || previous != after_values
            || new.is_none() != removed
            || actual.is_none() != removed
            || expected.is_some_and(|fmt| actual.and_then(|f| f.format()) != Some(fmt))
            || matches!(op, PropertyOperation::Rename(_)) && old != new
        {
            return Err("Не удалось сохранить структуру YAML".into());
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
