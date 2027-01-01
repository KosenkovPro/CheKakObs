use super::super::{Definition, Presentation, View, views};
use super::*;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Located {
    summaries: BTreeMap<String, serde_saphyr::Spanned<String>>,
}
impl Document {
    /// Index references once even when many columns use the same definition.
    pub fn summary_definitions(&self) -> Result<Vec<Value>> {
        let def: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        let mut usage = BTreeMap::<&str, Vec<Value>>::new();
        for (index, view) in def.views.iter().enumerate() {
            if let Some(rules) = view.get("summaries").and_then(Value::as_object) {
                for (column, name) in rules {
                    if let Some(key) = name.as_str() {
                        usage.entry(key).or_default().push(serde_json::json!({
                            "viewIndex":index,"view":view.get("name"),"property":column
                        }));
                    }
                }
            }
        }
        Ok(def.summaries.iter().map(|(name,expression)| serde_json::json!({
            "name":name,"expression":expression.as_str(),"uses":usage.remove(name.as_str()).unwrap_or_default()
        })).collect())
    }

    pub fn summary_definition(&self, name: &str) -> Result<String> {
        let def: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        def.summaries
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or("Нет строковой формулы сводки".into())
    }
    pub fn summary_rules(&self) -> Result<BTreeMap<String, String>> {
        Ok(self.summary_options()?.0)
    }
    pub fn summary_options(&self) -> Result<(BTreeMap<String, String>, Vec<String>)> {
        let (_, index) = self.origin.as_ref().ok_or("Откройте файл базы")?;
        self.summary_options_at(*index)
    }
    pub fn summary_options_at(
        &self,
        index: usize,
    ) -> Result<(BTreeMap<String, String>, Vec<String>)> {
        if self.revision != super::super::position_revision(&self.source, index) {
            return Err("Обновите представление базы".into());
        }
        let root: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        let selected = root.views.get(index).ok_or("Нет представления")?;
        let view: View = serde_json::from_value(selected.clone()).map_err(err)?;
        if view.presentation()? != Presentation::Table {
            return Err("Сводки доступны только для таблиц".into());
        }
        Ok((view.summaries, root.summaries.into_keys().collect()))
    }
}
impl Vault {
    pub fn plan_base_summaries(
        &self,
        path: &str,
        doc: &Document,
        rules: &BTreeMap<String, String>,
    ) -> Result<RenamePlan> {
        self.plan_base_summary_edit(path, doc, rules, None)
    }
    pub fn plan_base_summary_edit(
        &self,
        path: &str,
        doc: &Document,
        rules: &BTreeMap<String, String>,
        definition: Option<(&str, &str, bool)>,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемую таблицу".into());
        }
        Self::summary_update(path, doc, rules, definition, rev, index)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the document snapshot, target coordinates and edit parameters separate in the Bases API"
    )]
    pub fn plan_embedded_summary(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        key: &str,
        name: &str,
        definition: Option<(&str, bool)>,
        route: &[(String, String)],
    ) -> Result<super::EmbeddedEdit> {
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        if !(0..table.headers.len()).any(|col| table.column_key(col) == Some(key)) {
            return Err("Выберите столбец текущей таблицы".into());
        }
        if let Some((expression, _)) = definition
            && (name.is_empty()
                || expression.len() > 8192
                || expression.chars().any(char::is_control))
        {
            return Err("Для сводки нужны имя и выражение в одну строку до 8192 байт".into());
        }
        let (mut rules, _) = doc.summary_options_at(index)?;
        if name.is_empty() {
            rules.remove(key);
        } else {
            rules.insert(key.into(), name.into());
        }
        self.plan_embedded_definition(path, doc, route, |target, rev| {
            Self::summary_update(
                target,
                doc,
                &rules,
                definition.map(|(expr, create)| (name, expr, create)),
                rev,
                &index,
            )
        })
    }

    fn summary_update(
        path: &str,
        doc: &Document,
        rules: &BTreeMap<String, String>,
        definition: Option<(&str, &str, bool)>,
        rev: &str,
        index: &usize,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let previous = doc.summary_options_at(*index)?.0;
        if &previous == rules && definition.is_none() {
            return Err("Сводки не изменились".into());
        }
        let src = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut expected: Value = parse(src)?;
        let extra = fields(&expected);
        let mut definitions: Definition = parse(src)?;
        let mut changed = src.to_owned();
        let mut before = String::new();
        let mut after = String::new();
        if let Some((name, expression, create)) = definition {
            check_name(&definitions.summaries, name, create, None)?;
            // Creating a definition must never silently make a dangling
            // reference in a different view start evaluating this expression.
            if create && definitions.views.iter().any(|v| uses(v, name)) {
                return Err("Это имя уже назначено столбцу базы".into());
            }
            if expression.trim().is_empty() || expression.contains(['\n', '\r', '\0']) {
                return Err("Введите выражение в одну строку".into());
            }
            if !rules.values().any(|n| n == name) {
                return Err("Назначьте сводку столбцу для проверки".into());
            }
            let old = definitions.summaries.insert(name.into(), expression.into());
            let next = serde_json::to_value(&definitions.summaries).map_err(err)?;
            if create {
                changed = patch::insert_entry(
                    "summaries",
                    src,
                    name,
                    &next[name],
                    &expected["summaries"],
                    &next,
                )?;
                before.push_str("Новая сводка\n");
            } else {
                let old = old
                    .as_ref()
                    .and_then(Value::as_str)
                    .ok_or("Нет исходной формулы сводки")?;
                if old == expression && &previous == rules {
                    return Err("Сводки не изменились".into());
                }
                if old != expression {
                    let located: Located = parse(src)?;
                    let span = located
                        .summaries
                        .get(name)
                        .ok_or("Нет формулы")?
                        .defined
                        .span();
                    changed = formulas::replace_scalar(
                        src,
                        span.byte_offset().ok_or("Нет позиции")? as usize,
                        span.byte_len().ok_or("Нет длины")? as usize,
                        old,
                        expression,
                    )?;
                }
                before = format!("{name} = {old}\n");
            }
            expected["summaries"] = next;
            after = format!("{name} = {expression}\n");
            for (i, v) in definitions.views.iter().enumerate() {
                let affected = if i == *index {
                    rules.values().any(|n| n == name)
                } else {
                    uses(v, name)
                };
                if affected {
                    after.push_str(&format!(
                        "Представление {} · {}\n",
                        i + 1,
                        v["name"].as_str().unwrap_or("Без названия")
                    ));
                }
            }
        }
        let selected = &mut expected["views"][*index];
        let mut view: View = serde_json::from_value(selected.clone()).map_err(err)?;
        if view.order.is_empty() {
            view.order.push("file.name".into())
        }
        view.summaries = rules.clone();
        // Validate function names and keys even for an empty table.
        views::Summaries::compile(&view, &definitions.summaries, &mut Default::default())?;
        let next = if rules.is_empty() {
            Value::Null
        } else {
            serde_json::to_value(rules).map_err(err)?
        };
        if &previous != rules {
            changed = names::patch_entries(&changed, Some(*index), &selected["summaries"], &next)?;
            if next.is_null() {
                selected
                    .as_object_mut()
                    .ok_or("Нет представления")?
                    .remove("summaries");
            } else {
                selected["summaries"] = next;
            }
        }
        let replacement = format!("{}{}", &raw[..raw.len() - src.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err("Не удалось сохранить остальные поля YAML".into());
        }
        let describe = |values: &BTreeMap<String, String>| {
            if values.is_empty() {
                return "Без сводок".to_string();
            }
            view.order
                .iter()
                .filter_map(|k| values.get(k).map(|name| format!("{k} · {name}")))
                .collect::<Vec<_>>()
                .join("\n")
        };
        Ok(RenamePlan {
            remap: None,
            path: path.into(),
            rev: rev.to_owned(),
            original: raw.clone(),
            replacement,
            extra,
            old: before + &describe(&previous),
            new: after + &describe(rules),
        })
    }
}
pub(super) fn uses(view: &Value, name: &str) -> bool {
    view["summaries"]
        .as_object()
        .is_some_and(|map| map.values().any(|v| v.as_str() == Some(name)))
}

mod names;

fn check_name(
    definitions: &BTreeMap<String, Value>,
    name: &str,
    check_unique: bool,
    except: Option<&str>,
) -> Result<()> {
    if name.trim().is_empty()
        || name.trim() != name
        || name.chars().any(char::is_control)
        || name.chars().count() > 128
        || name.contains(" · ")
    {
        return Err("Укажите имя до 128 символов без разделителя « · »".into());
    }
    use unicode_normalization::UnicodeNormalization;
    let normalized = |s: &str| s.to_lowercase().nfc().collect::<String>();
    let lower = normalized(name);
    if check_unique
        && (definitions
            .keys()
            .any(|k| Some(k.as_str()) != except && normalized(k) == lower)
            || [
                "Empty",
                "Filled",
                "Unique",
                "Checked",
                "Unchecked",
                "Earliest",
                "Latest",
                "Sum",
                "Average",
                "Median",
                "Min",
                "Max",
                "Range",
                "Stddev",
            ]
            .iter()
            .any(|k| k.eq_ignore_ascii_case(name)))
    {
        return Err("Это имя сводки уже используется".into());
    }
    Ok(())
}
