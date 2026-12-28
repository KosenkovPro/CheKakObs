use super::super::{Definition, Direction, Expr, Plan, View};
use super::*;
use std::collections::BTreeSet;

impl Document {
    pub fn sorting(&self) -> Result<(Columns, BTreeSet<String>)> {
        let (_, index) = self.origin.as_ref().ok_or("Откройте файл базы")?;
        self.sorting_at(index)
    }
    pub fn sorting_at(&self, index: &usize) -> Result<(Columns, BTreeSet<String>)> {
        let def: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        let view: View =
            serde_json::from_value(def.views.get(*index).ok_or("Нет представления")?.clone())
                .map_err(err)?;
        let mut cols = self.columns_at(index)?;
        cols.order.clear();
        let mut descending = BTreeSet::new();
        for rule in view.sort {
            let key = rule.property;
            if cols.order.contains(&key) {
                return Err("В сортировке повторяется свойство. Проверьте исходник".into());
            }
            if matches!(rule.direction, Direction::Desc) {
                descending.insert(key.clone());
            }
            cols.titles
                .entry(key.clone())
                .or_insert_with(|| key.clone());
            cols.order.push(key);
        }
        Ok((cols, descending))
    }
}
impl Vault {
    pub fn plan_base_sort(
        &self,
        path: &str,
        doc: &Document,
        keys: &[String],
        descending: &BTreeSet<String>,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемое представление".into());
        }
        Self::update_sort(path, doc, index, keys, descending, rev)
    }
    pub(super) fn update_sort(
        path: &str,
        doc: &Document,
        index: &usize,
        keys: &[String],
        descending: &BTreeSet<String>,
        rev: &String,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
        if descending.iter().any(|key| !keys.contains(key)) {
            return Err("Проверьте направления сортировки".into());
        }
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        if keys.len() > 16 {
            return Err("Доступно до 16 уровней сортировки".into());
        }
        let (previous, dirs) = doc.sorting_at(index)?;
        if previous.order == keys && &dirs == descending {
            return Err("Сортировка не изменилась".into());
        }
        let src = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let def: Definition = parse(src)?;
        let mut expected: Value = parse(src)?;
        let extra = fields(&expected);
        let target = expected["views"][*index]
            .as_object_mut()
            .ok_or("Нет представления")?;
        let old = target.get("sort").cloned().unwrap_or_default();
        let mut unique = BTreeSet::new();
        let mut rules = vec![];
        let mut validation = Plan::default();
        for key in keys {
            if key.is_empty()
                || key.trim() != key
                || key.len() > 1024
                || key.chars().any(char::is_control)
                || !unique.insert(key)
            {
                return Err("Проверьте пустые или повторяющиеся ключи сортировки".into());
            }
            validation.check(&Expr::Key(key.clone()), &def.formulas, 0)?;
            let direction = if descending.contains(key) {
                "DESC"
            } else {
                "ASC"
            };
            rules.push(serde_json::json!({"property":key,"direction":direction}));
        }
        let next = if rules.is_empty() {
            target.remove("sort");
            Value::Null
        } else {
            let value = Value::Array(rules);
            target.insert("sort".into(), value.clone());
            value
        };
        let changed = patch::patch("sort", src, Some(*index), &old, &next)?;
        let replacement = format!("{}{}", &raw[..raw.len() - src.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err("Не удалось сохранить остальные поля YAML".into());
        }
        let describe = |order: &[String], desc: &BTreeSet<String>| {
            if order.is_empty() {
                return "Без сортировки".to_string();
            }
            order
                .iter()
                .map(|k| format!("{k} {}", if desc.contains(k) { "↓" } else { "↑" }))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        Ok(RenamePlan {
            remap: Some(PositionChange::Sort(*index)),
            path: path.into(),
            rev: rev.clone(),
            original: raw.clone(),
            replacement,
            extra,
            old: describe(&previous.order, &dirs),
            new: describe(keys, descending),
        })
    }
}
