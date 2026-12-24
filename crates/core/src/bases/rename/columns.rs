use super::super::{Definition, Expr, Plan, label};
use super::*;
use serde_saphyr::Spanned;
use std::collections::{BTreeMap, BTreeSet};

pub struct Columns {
    pub order: Vec<String>,
    pub titles: BTreeMap<String, String>,
    pub custom_titles: BTreeMap<String, String>,
}

impl Document {
    pub fn columns(&self) -> Result<Columns> {
        let (_, index) = self.origin.as_ref().ok_or("Откройте файл базы")?;
        let def: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        let view: super::super::View =
            serde_json::from_value(def.views.get(*index).ok_or("Нет представления")?.clone())
                .map_err(err)?;
        let mut order = view.order;
        if order.is_empty() {
            order.push("file.name".into())
        }
        let mut titles = BTreeMap::new();
        for key in [
            "file.name",
            "file.folder",
            "file.path",
            "file.basename",
            "file.ext",
            "file.size",
            "file.ctime",
            "file.mtime",
            "file.tags",
            "file.links",
            "file.backlinks",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(order.iter().cloned())
        .chain(def.properties.keys().cloned())
        .chain(def.formulas.keys().map(|k| format!("formula.{k}")))
        {
            let title = def
                .properties
                .get(&key)
                .and_then(|v| v["displayName"].as_str())
                .unwrap_or_else(|| label(&key));
            titles.insert(key.clone(), title.into());
        }
        let custom_titles = def
            .properties
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.get("displayName")?.as_str()?.to_owned())))
            .collect();
        Ok(Columns {
            order,
            titles,
            custom_titles,
        })
    }
}
#[derive(Deserialize)]
struct Located {
    views: Vec<Fields>,
}
#[derive(Deserialize)]
struct Fields {
    #[serde(default)]
    order: Vec<Spanned<String>>,
    name: Spanned<String>,
}
const UNSAFE: &str = "Не удалось однозначно изменить order с сохранением разметки YAML";

fn token(source: &str, item: &Spanned<String>) -> Result<std::ops::Range<usize>> {
    let span = item.defined.span();
    let start = span.byte_offset().ok_or(UNSAFE)? as usize;
    let end = start + span.byte_len().ok_or(UNSAFE)? as usize;
    let text = source.get(start..end).ok_or(UNSAFE)?;
    if text.contains(['\n', '\r'])
        || text.starts_with(['!', '&', '*', '|', '>'])
        || parse::<Value>(text)? != item.value
    {
        return Err(UNSAFE.into());
    }
    Ok(start..end)
}

pub(super) fn patch(source: &str, index: usize, keys: &[String], present: bool) -> Result<String> {
    let doc: Located = parse(source)?;
    let view = doc.views.get(index).ok_or(UNSAFE)?;
    let nl = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut result = source.to_owned();
    let Some(first) = view.order.first() else {
        if present {
            return Err("Пустой явный список order пока нельзя изменить".into());
        }
        let span = token(source, &view.name)?;
        let prefix = source[..span.start].rsplit('\n').next().unwrap();
        let key = prefix
            .trim_end()
            .strip_suffix(':')
            .ok_or(UNSAFE)?
            .trim_end();
        let pad = key.strip_suffix("name").ok_or(UNSAFE)?;
        if !pad.trim().is_empty() && pad.trim() != "-" {
            return Err(UNSAFE.into());
        }
        let end = span.end
            + source[span.end..]
                .find(['\r', '\n'])
                .unwrap_or(source.len() - span.end);
        let suffix = source[span.end..end].trim();
        if !suffix.is_empty() && !suffix.starts_with('#') {
            return Err(UNSAFE.into());
        }
        let indent = " ".repeat(pad.len());
        result.insert_str(
            end,
            &format!(
                "{nl}{indent}order: {}",
                serde_json::to_string(keys).map_err(err)?
            ),
        );
        return Ok(result);
    };
    let start = token(source, first)?.start;
    let prefix = source[..start].rsplit('\n').next().unwrap();
    let inline = prefix.trim_end().ends_with('[');
    if !inline && prefix.trim() != "-" {
        return Err(UNSAFE.into());
    }
    let mut end = start;
    let mut original = BTreeMap::new();
    for (i, key) in view.order.iter().enumerate() {
        let range = token(source, key)?;
        let sep = source.get(end..range.start).ok_or(UNSAFE)?;
        if i > 0
            && (if inline {
                sep.trim() != ","
            } else {
                sep != format!("{nl}{prefix}")
            })
        {
            return Err(UNSAFE.into());
        }
        original.insert(key.value.as_str(), &source[range.clone()]);
        end = range.end;
    }
    let tail = source[end..].split(['\r', '\n']).next().unwrap().trim();
    if !inline && !tail.is_empty() {
        return Err(UNSAFE.into());
    }
    let sep = if inline {
        ", ".to_string()
    } else {
        format!("{nl}{prefix}")
    };
    let mut values = Vec::new();
    for key in keys {
        values.push(match original.get(key.as_str()) {
            Some(raw) => raw.to_string(),
            None => serde_json::to_string(key).map_err(err)?,
        });
    }
    result.replace_range(start..end, &values.join(&sep));
    Ok(result)
}

impl Vault {
    pub fn plan_base_columns(
        &self,
        path: &str,
        doc: &Document,
        keys: &[String],
    ) -> Result<RenamePlan> {
        self.plan_base_columns_and_titles(path, doc, keys, &BTreeMap::new())
    }

    pub fn plan_base_columns_and_titles(
        &self,
        path: &str,
        doc: &Document,
        keys: &[String],
        titles: &BTreeMap<String, String>,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        if !self.is_base(path)
            || self.revision(path, doc.source.as_bytes()) != *rev
            || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемое представление".into());
        }
        let raw = &doc.source;
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        if keys.is_empty() || keys.len() > 64 {
            return Err("Выберите от 1 до 64 свойств".into());
        }
        let old = doc.columns()?.order;
        if old == keys && titles.is_empty() {
            return Err("Список свойств не изменился".into());
        }
        let src = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let def: Definition = parse(src)?;
        let mut unique = BTreeSet::new();
        let mut plan = Plan::default();
        for key in keys {
            if key.trim().is_empty()
                || key.trim() != key
                || key.len() > 1024
                || key.chars().any(char::is_control)
                || !unique.insert(key.as_str())
            {
                return Err("Проверьте пустые, повторяющиеся или недопустимые имена полей".into());
            }
            plan.check(&Expr::Key(key.clone()), &def.formulas, 0)?;
        }
        let mut expected: Value = parse(src)?;
        let selected: super::super::View =
            serde_json::from_value(expected["views"][*index].clone()).map_err(err)?;
        if let Some(key) = selected.summaries.keys().find(|k| !keys.contains(k)) {
            return Err(format!("Нельзя скрыть столбец со сводкой · {key}"));
        }
        let extra = fields(&expected);
        let present = expected["views"][*index].get("order").is_some();
        let mut changed = src.to_owned();
        if old != keys {
            changed = patch(src, *index, keys, present)?;
            expected["views"][*index]["order"] = serde_json::json!(keys);
        }
        let mut before = old.join(" · ");
        let mut after = keys.join(" · ");
        if !titles.is_empty() {
            changed =
                super::titles::update(&changed, &mut expected, titles, &mut before, &mut after)?;
        }
        let replacement = format!("{}{}", &raw[..raw.len() - src.len()], changed);
        if replacement == *raw {
            return Err("Свойства не изменились".into());
        }
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err(UNSAFE.into());
        }
        let mapping = old
            .iter()
            .map(|k| keys.iter().position(|v| v == k))
            .collect();
        Ok(RenamePlan {
            remap: (old != keys).then_some(PositionChange::Columns(*index, mapping)),
            path: path.into(),
            rev: rev.clone(),
            original: raw.clone(),
            replacement,
            old: before,
            new: after,
            extra,
        })
    }
}
