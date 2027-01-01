//! Plan the header and body as one editor replacement. Offsets refer to
//! normalized UTF-8 editor text. The vault writer handles BOM and line endings.
mod variables;
use super::{Journal, Vault, check_insertion};
use crate::{
    FormatEdit, Result,
    properties::{self, Field, Kind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
pub(super) use variables::expand_header;

pub struct TemplateInsertion {
    stamp: jiff::Zoned,
    pub path: String,
    pub revision: String,
    pub edit: FormatEdit,
    pub preview: Option<String>,
    pub body: String,
}

impl TemplateInsertion {
    pub fn reviewed_at(&self) -> String {
        self.stamp.to_string()
    }
    pub fn ensure_current(&self) -> Result<()> {
        super::ensure_review_time(&self.stamp)
    }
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
            let fields = properties::panel_fields(raw)?;
            let values = if properties::values_only(&fields) {
                properties::property_values(raw)?
            } else if fields.is_empty() {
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

pub(crate) fn merge_template_header(old: &str, incoming: &str) -> Result<String> {
    let incoming = header(incoming)?.ok_or("Проверьте YAML шаблона")?;
    if old.is_empty() {
        return Ok(incoming.raw.to_owned());
    }
    let old = header(old)?.ok_or("Проверьте YAML заметки")?;
    merge(&old, &incoming)
}

fn merge(old: &Header<'_>, incoming: &Header<'_>) -> Result<String> {
    if properties::values_only(&old.fields) || properties::values_only(&incoming.fields) {
        return properties::merge_header(old.raw, incoming.raw);
    }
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

type Selection = (Range<usize>, bool);

// The editor returns the primary selection first. Only the splice order is
// positional. Keep original indices for primary selection and undo/redo.
fn ordered(src: &str, selections: &[Selection]) -> Result<Vec<usize>> {
    if selections.is_empty() {
        return Err("Нет позиции для вставки".into());
    }
    let mut order: Vec<_> = (0..selections.len()).collect();
    order.sort_unstable_by_key(|&i| (selections[i].0.start, selections[i].0.end));
    let mut previous: Option<&Range<usize>> = None;
    for &i in &order {
        let range = &selections[i].0;
        src.get(range.clone()).ok_or("Выделение изменилось")?;
        if previous.is_some_and(|p| p.end > range.start || p.start == range.start) {
            return Err("Выделения пересекаются. Разделите их перед вставкой".into());
        }
        previous = Some(range);
    }
    Ok(order)
}

fn splice(
    src: &str,
    selections: &[Selection],
    order: &[usize],
    prefix: Option<(usize, &str)>,
    body: &str,
) -> Result<FormatEdit> {
    let first = selections[order[0]].0.start;
    let last = selections[*order.last().unwrap()].0.end;
    let (mut pos, header) = prefix.unwrap_or((first, ""));
    let start = if prefix.is_some() { 0 } else { first };
    let removed: usize = selections.iter().map(|(r, _)| r.len()).sum();
    let size = body
        .len()
        .checked_mul(order.len())
        .and_then(|n| n.checked_add(last - pos - removed))
        .and_then(|n| n.checked_add(header.len()))
        .ok_or("Слишком большой результат вставки")?;
    // Avoid allocating an unbounded product of a large template and many
    // cursors. This limit only applies to the extra copies.
    if body.len() * (order.len() - 1) > 64 * 1024 * 1024 {
        return Err(
            "Дополнительные копии шаблона превышают 64 МиБ. Сократите число курсоров".into(),
        );
    }
    let mut text = String::new();
    text.try_reserve_exact(size)
        .map_err(|_| "Недостаточно памяти для вставки")?;
    text.push_str(header);
    let mut next = selections.to_vec();
    for &i in order {
        let range = &selections[i].0;
        text.push_str(&src[pos..range.start]);
        text.push_str(body);
        let at = start + text.len();
        next[i] = (at..at, false);
        pos = range.end;
    }
    Ok(FormatEdit {
        range: start..last,
        text,
        selections: next,
    })
}

impl Journal {
    pub fn plan_clock(
        &self,
        time: bool,
        src: &str,
        selections: &[Selection],
    ) -> Result<FormatEdit> {
        let order = ordered(src, selections)?;
        let text = self.clock_text(time)?;
        check_insertion(src, selections[order[0]].0.start, &text)?;
        splice(src, selections, &order, None, &text)
    }
}

impl Vault {
    pub fn plan_template(
        &self,
        journal: &Journal,
        path: &str,
        target: &str,
        src: &str,
        selection: Selection,
    ) -> Result<TemplateInsertion> {
        self.plan_template_many(journal, path, target, src, &[selection])
    }

    pub fn plan_template_many(
        &self,
        journal: &Journal,
        path: &str,
        target: &str,
        src: &str,
        selections: &[Selection],
    ) -> Result<TemplateInsertion> {
        let order = ordered(src, selections)?;
        let first = selections[order[0]].0.start;
        let template = self.template_note(journal, path, target)?;
        let stamp = super::clock()?;
        let text = journal.expand(&template.text, target, super::DisplayTime::Exact(&stamp))?;
        let mut plan = TemplateInsertion {
            stamp,
            path: path.into(),
            revision: template.rev,
            preview: None,
            body: String::new(),
            edit: FormatEdit {
                range: 0..0,
                text: String::new(),
                selections: vec![],
            },
        };
        // All other selections start at or after the earliest one.
        if src.is_empty() || !text.lines().next().is_some_and(|s| s.trim_end() == "---") {
            check_insertion(src, first, &text)?;
            plan.edit = splice(src, selections, &order, None, &text)?;
            // Keep the expansion at the time of review, including date and time.
            // edit.text may also contain unrelated text between multiple carets.
            plan.body = text;
            return Ok(plan);
        }
        let incoming = header(&text)?.ok_or("Проверьте YAML шаблона")?;
        let body = &text[incoming.raw.len()..];
        let (start, mut merged) = if let Some(old) = header(src)? {
            if first < old.raw.len() {
                return Err("Поместите все курсоры ниже свойств".into());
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
        if merged != src[..start] {
            plan.preview = Some(merged.clone());
        }
        if keep {
            plan.edit.selections = selections
                .iter()
                .map(|(r, rev)| {
                    let shift = |at: usize| merged.len() + (at - start);
                    (shift(r.start)..shift(r.end), *rev)
                })
                .collect();
            plan.edit.range = 0..start;
            plan.edit.text = merged;
        } else {
            plan.body = body.to_owned();
            plan.edit = splice(
                src,
                selections,
                &order,
                plan.preview.as_deref().map(|header| (start, header)),
                body,
            )?;
        }
        Ok(plan)
    }
}
