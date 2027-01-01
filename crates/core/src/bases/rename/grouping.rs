use super::super::{Definition, Direction, Expr, Plan, View, views};
use super::*;
use serde_json::json;

#[derive(Clone, PartialEq)]
pub struct Grouping {
    pub property: String,
    pub descending: bool,
    pub order: Option<Vec<Value>>,
    pub limit: Option<usize>,
}
impl Grouping {
    /// Indices are ranks in groupOrder, including empty groups. The destination
    /// is the final rank, and the intervening groups keep their relative order.
    pub fn move_value(order: &mut [Value], from: usize, to: usize) -> bool {
        if from == to || from >= order.len() || to >= order.len() {
            return false;
        }
        if from < to {
            order[from..=to].rotate_left(1);
        } else {
            order[to..=from].rotate_right(1);
        }
        true
    }

    /// Ranks refer to the saved order, or to the complete sorted catalog
    /// before the view limit. Never promote a partial catalog to groupOrder.
    pub fn move_rank(
        &mut self,
        choices: Option<&crate::bases::GroupChoices>,
        from: usize,
        to: usize,
    ) -> Result<()> {
        if self.property.is_empty() {
            return Err("Выберите группировку".into());
        }
        let mut order = match &self.order {
            Some(saved) => saved.clone(),
            None => choices
                .and_then(|c| c.reveal_all(&[]))
                .ok_or("Список групп неполный. Проверьте группировку и обновите доску")?,
        };
        if !Self::move_value(&mut order, from, to) {
            return Err("Выберите две разные колонки".into());
        }
        self.order = Some(order);
        Ok(())
    }

    fn from_view(view: View) -> Self {
        Self {
            descending: view
                .group_by
                .as_ref()
                .is_some_and(|g| matches!(g.direction, Direction::Desc)),
            property: view.group_by.map(|g| g.property).unwrap_or_default(),
            order: view.group_order,
            limit: view.limit,
        }
    }
    fn describe(&self) -> String {
        let group = if self.property.is_empty() {
            "Без группировки".into()
        } else {
            format!(
                "{} {}",
                self.property,
                if self.descending { "↓" } else { "↑" }
            )
        };
        let limit = self
            .limit
            .map_or_else(|| "без ограничения".to_owned(), |n| n.to_string());
        let order = self
            .order
            .as_ref()
            .map_or_else(String::new, |v| format!("\nПорядок групп · {}", json!(v)));
        format!("{group} · строк {limit}{order}")
    }
}
impl Document {
    pub fn grouping(&self) -> Result<Grouping> {
        let (_, index) = self.origin.as_ref().ok_or("Откройте файл базы")?;
        self.grouping_at(*index)
    }
    pub fn grouping_at(&self, index: usize) -> Result<Grouping> {
        if self.revision != super::super::position_revision(&self.source, index) {
            return Err("Обновите представление базы".into());
        }
        let root: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        let selected = root.views.get(index).ok_or("Нет представления")?;
        Ok(Grouping::from_view(
            serde_json::from_value(selected.clone()).map_err(err)?,
        ))
    }
}
impl Vault {
    pub fn plan_base_grouping(
        &self,
        path: &str,
        doc: &Document,
        next: &Grouping,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемое представление".into());
        }
        Self::update_grouping(path, doc, index, next, rev)
    }

    pub fn plan_embedded_grouping(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        next: &Grouping,
        route: &[(String, String)],
    ) -> Result<EmbeddedEdit> {
        if doc.table.is_err() || doc.origin.as_ref().is_some_and(|(_, i)| *i != index) {
            return Err("Обновите представление базы".into());
        }
        doc.grouping_at(index)?;
        self.plan_embedded_definition(path, doc, route, |target, rev| {
            Self::update_grouping(target, doc, &index, next, rev)
        })
    }

    fn update_grouping(
        path: &str,
        doc: &Document,
        index: &usize,
        next: &Grouping,
        rev: &str,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let src = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let def: Definition = parse(src)?;
        let mut expected: Value = parse(src)?;
        let extra = fields(&expected);
        let selected = &mut expected["views"][*index];
        let old = Grouping::from_view(serde_json::from_value(selected.clone()).map_err(err)?);
        if &old == next {
            return Err("Группировка и лимит не изменились".into());
        }
        let key = &next.property;
        let group = if key.is_empty() {
            if next.order.is_some() {
                return Err("Очистите порядок групп или выберите свойство".into());
            }
            Value::Null
        } else {
            if key.trim() != key || key.len() > 1024 || key.chars().any(char::is_control) {
                return Err("Проверьте ключ группировки".into());
            }
            Plan::default().check(&Expr::Key(key.clone()), &def.formulas, 0)?;
            json!({"property":key,"direction":if next.descending{"DESC"}else{"ASC"}})
        };
        let mut changed = src.to_owned();
        for (field, modified, value) in [
            (
                "groupBy",
                old.property != next.property || old.descending != next.descending,
                group,
            ),
            ("groupOrder", old.order != next.order, json!(next.order)),
            ("limit", old.limit != next.limit, json!(next.limit)),
        ] {
            if !modified {
                continue;
            }
            changed = patch::patch(field, &changed, Some(*index), &selected[field], &value)?;
            if value.is_null() {
                selected
                    .as_object_mut()
                    .ok_or("Нет представления")?
                    .remove(field);
            } else {
                selected[field] = value;
            }
        }
        let view: View = serde_json::from_value(selected.clone()).map_err(err)?;
        views::ranks(&view)?;
        if Grouping::from_view(view) != *next {
            return Err("Не удалось применить параметры группировки".into());
        }
        let replacement = format!("{}{}", &raw[..raw.len() - src.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err("Не удалось сохранить остальные поля YAML".into());
        }
        Ok(RenamePlan {
            remap: Some(PositionChange::FirstPage(*index)),
            path: path.into(),
            rev: rev.to_owned(),
            original: raw.clone(),
            replacement,
            extra,
            old: old.describe(),
            new: next.describe(),
        })
    }
}
