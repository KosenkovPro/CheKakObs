//! Plan the header and body as one editor replacement. Offsets refer to
//! normalized UTF-8 editor text. The vault writer handles BOM and line endings.
use super::{Journal, Vault, check_insertion};
use crate::{
    FormatEdit, Result,
    properties::{self, Field, Kind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

pub struct TemplateInsertion {
    pub path: String,
    pub revision: String,
    pub edit: FormatEdit,
    pub preview: Option<String>,
    pub body: String,
}

struct Header<'a> {
    raw: &'a str,
    close: usize,
    fields: Vec<Field>,
    values: BTreeMap<String, serde_json::Value>,
}
fn header(text: &str) -> Result<Option<Header<'_>>> {
    if !text.lines().next().is_some_and(|s| s.trim_end() == "---") {
        return Ok(None);
    }
    if !text.starts_with("---\n") {
        return Err("Проверьте начало блока YAML".into());
    }
    let mut close = 4;
    for line in text[4..].split_inclusive('\n') {
        if matches!(line.trim_end_matches('\n'), "---" | "...") {
            let raw = &text[..close + line.len()];
            let fields = properties::fields(raw)?;
            let values = if fields.is_empty() {
                BTreeMap::new()
            } else {
                let mut options = serde_saphyr::Options::default();
                options.merge_keys = serde_saphyr::MergeKeyPolicy::Error;
                options.alias_limits.max_alias_expansions_per_anchor = 0;
                options.reject_unsupported_tags = true;
                let data: BTreeMap<String, serde_json::Value> =
                    serde_saphyr::from_str_with_options(&text[4..close], options)
                        .map_err(|_| "Не удалось подтвердить структуру YAML")?;
                if data.len() != fields.len() || fields.iter().any(|f| !data.contains_key(&f.key)) {
                    return Err("Неоднозначные имена свойств YAML".into());
                }
                data
            };
            return Ok(Some(Header {
                raw,
                close,
                fields,
                values,
            }));
        }
        close += line.len();
    }
    Err("Не найден конец блока свойств YAML".into())
}

fn same(a: &Field, b: &Field) -> bool {
    a.list == b.list
        && a.values.len() == b.values.len()
        && a.values
            .iter()
            .zip(&b.values)
            .all(|(a, b)| a.kind == b.kind && a.text == b.text)
}

fn merge(old: &Header<'_>, incoming: &Header<'_>) -> Result<String> {
    let mut expected_yaml = old.values.clone();
    let mut expected: BTreeMap<_, _> = old
        .fields
        .iter()
        .map(|f| (f.key.to_lowercase(), f.clone()))
        .collect();
    let mut insertions = BTreeMap::<usize, String>::new();
    let mut omit = BTreeSet::new();
    let lines: Vec<_> = old
        .raw
        .split_inclusive('\n')
        .scan(0, |at, line| {
            let start = *at;
            *at += line.len();
            Some(start)
        })
        .collect();
    let incoming_lines: Vec<_> = incoming
        .raw
        .split_inclusive('\n')
        .scan(0, |at, line| {
            let start = *at;
            *at += line.len();
            Some(start)
        })
        .collect();
    for field in &incoming.fields {
        let key = field.key.to_lowercase();
        let Some(current) = expected.get_mut(&key) else {
            expected_yaml.insert(field.key.clone(), incoming.values[&field.key].clone());
            expected.insert(key, field.clone());
            continue;
        };
        // Do not copy the same property twice. Keep independent comments.
        omit.insert(field.row);
        for value in &field.values {
            omit.insert(incoming_lines.partition_point(|&start| start <= value.span.start) - 1);
        }
        if same(current, field)
            && expected_yaml.get(&current.key) == incoming.values.get(&field.key)
        {
            continue;
        }
        if !matches!(key.as_str(), "tags" | "aliases" | "cssclasses")
            || !current.list
            || !field.list
            || current
                .values
                .iter()
                .chain(&field.values)
                .any(|v| v.kind != Kind::Text)
        {
            return Err(format!(
                "Разные значения свойства «{}». Вставка отменена",
                current.key
            ));
        }
        for (f, data) in [(&*current, &expected_yaml), (field, &incoming.values)] {
            if !data
                .get(&f.key)
                .and_then(|v| v.as_array())
                .is_some_and(|items| {
                    items.len() == f.values.len()
                        && items
                            .iter()
                            .zip(&f.values)
                            .all(|(item, value)| item.as_str() == Some(value.text.as_str()))
                })
            {
                return Err(format!("Неоднозначный тип элементов списка «{}»", f.key));
            }
        }
        let normalize = |s: &str| {
            if key == "tags" {
                s.to_lowercase()
            } else {
                s.to_owned()
            }
        };
        let mut seen: BTreeSet<_> = current.values.iter().map(|v| normalize(&v.text)).collect();
        let additions: Vec<_> = field
            .values
            .iter()
            .filter(|v| seen.insert(normalize(&v.text)))
            .collect();
        if additions.is_empty() {
            continue;
        }
        expected_yaml
            .get_mut(&current.key)
            .and_then(|v| v.as_array_mut())
            .ok_or("Не удалось подтвердить тип списка")?
            .extend(
                additions
                    .iter()
                    .map(|v| serde_json::Value::String(v.text.clone())),
            );
        let tokens: Vec<_> = additions
            .iter()
            .map(|v| serde_json::to_string(&v.text).map_err(crate::err))
            .collect::<Result<_>>()?;
        let pos = lines[current.row] + current.key.len() + 1;
        let line = old.raw[pos..].lines().next().ok_or("Нет строки списка")?;
        if line.trim_start().starts_with('[') {
            let last = current.values.last().map_or(pos, |v| v.span.end);
            let close = last + old.raw[last..].find(']').ok_or("Список не закрыт")?;
            let sep = if current.values.is_empty() { "" } else { ", " };
            insertions
                .entry(close)
                .or_default()
                .push_str(&format!("{sep}{}", tokens.join(", ")));
        } else {
            let last = current.values.last().ok_or("Пустой блок списка")?;
            let start = old.raw[..last.span.start]
                .rfind('\n')
                .ok_or("Нет начала строки списка")?
                + 1;
            let prefix = &old.raw[start..last.span.start];
            let end = last.span.end
                + old.raw[last.span.end..]
                    .find('\n')
                    .ok_or("Нет конца строки списка")?
                + 1;
            let added = insertions.entry(end).or_default();
            for token in tokens {
                added.push_str(prefix);
                added.push_str(&token);
                added.push('\n');
            }
        }
        current.values.extend(additions.into_iter().cloned());
    }
    let mut extra = String::new();
    for (row, line) in incoming.raw[4..incoming.close]
        .split_inclusive('\n')
        .enumerate()
    {
        if !omit.contains(&(row + 1)) {
            extra.push_str(line);
        }
    }
    if expected.len() > old.fields.len() || incoming.fields.is_empty() {
        insertions.entry(old.close).or_default().push_str(&extra);
    }
    let mut merged = old.raw.to_owned();
    for (pos, value) in insertions.into_iter().rev() {
        merged.insert_str(pos, &value);
    }
    let checked = header(&merged)?.ok_or("Потерян блок свойств")?;
    if checked.raw.len() != merged.len()
        || checked.values != expected_yaml
        || checked.fields.len() != expected.len()
        || checked.fields.iter().any(|f| {
            expected
                .get(&f.key.to_lowercase())
                .is_none_or(|old| old.key != f.key || !same(old, f))
        })
    {
        return Err("Не удалось сохранить значения свойств".into());
    }
    Ok(merged)
}

impl Vault {
    pub fn plan_template(
        &self,
        journal: &Journal,
        path: &str,
        target: &str,
        src: &str,
        selection: (Range<usize>, bool),
    ) -> Result<TemplateInsertion> {
        let (range, reversed) = selection;
        src.get(range.clone()).ok_or("Выделение изменилось")?;
        let template = self.template_note(journal, path, target)?;
        let text = journal.expand(&template.text, target, super::now()?)?;
        let mut plan = TemplateInsertion {
            path: path.into(),
            revision: template.rev,
            preview: None,
            body: String::new(),
            edit: FormatEdit {
                range: range.clone(),
                text: String::new(),
                selections: vec![],
            },
        };
        if src.is_empty() || !text.lines().next().is_some_and(|s| s.trim_end() == "---") {
            check_insertion(src, range.start, &text)?;
            let caret = range.start + text.len();
            plan.edit.text = text;
            plan.edit.selections.push((caret..caret, false));
            return Ok(plan);
        }
        let incoming = header(&text)?.ok_or("Проверьте YAML шаблона")?;
        let body = &text[incoming.raw.len()..];
        let (start, mut merged) = if let Some(old) = header(src)? {
            if range.start < old.raw.len() {
                return Err("Поместите курсор ниже свойств".into());
            }
            (old.raw.len(), merge(&old, &incoming)?)
        } else {
            (0, incoming.raw.to_owned())
        };
        let keep = body.trim().is_empty();
        if !merged.ends_with('\n') && (start < src.len() || !keep) {
            merged.push('\n');
        }
        if merged == src[..start] && keep {
            return Err("Все свойства шаблона уже есть в заметке".into());
        }
        let shift = merged.len() - start;
        if merged != src[..start] {
            plan.preview = Some(merged.clone());
        }
        if keep {
            plan.edit
                .selections
                .push((range.start + shift..range.end + shift, reversed));
            plan.edit.range = 0..start;
            plan.edit.text = merged;
        } else {
            plan.body = body.to_owned();
            let caret = range.start + shift + body.len();
            plan.edit.selections.push((caret..caret, false));
            if plan.preview.is_some() {
                merged.push_str(&src[start..range.start]);
                merged.push_str(body);
                plan.edit.range = 0..range.end;
                plan.edit.text = merged;
            } else {
                plan.edit.text = body.to_owned();
            }
        }
        Ok(plan)
    }
}
