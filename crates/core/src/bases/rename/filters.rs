use super::super::{Definition, Expr, Plan};
use super::*;

#[derive(Clone, PartialEq)]
pub struct Filters {
    pub common: Value,
    pub local: Value,
    formulas: std::collections::BTreeMap<String, Value>,
}
impl Filters {
    pub fn validate(&self, value: &Value) -> Result<()> {
        Plan::default().check(&Expr::filter(value, 0)?, &self.formulas, 0)
    }
}
impl Document {
    pub fn filters(&self) -> Result<Filters> {
        let (_, index) = self.origin.as_ref().ok_or("Откройте файл базы")?;
        self.filters_at(*index)
    }
    pub fn filters_at(&self, index: usize) -> Result<Filters> {
        if self.revision != super::super::position_revision(&self.source, index) {
            return Err("Обновите представление базы".into());
        }
        let root: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        Ok(Filters {
            common: root.filters,
            local: root.views.get(index).ok_or("Нет представления")?["filters"].clone(),
            formulas: root.formulas,
        })
    }
}
use super::patch::patch;
impl Vault {
    pub fn plan_base_filters(
        &self,
        path: &str,
        doc: &Document,
        next: &Filters,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемое представление".into());
        }
        Self::update_filters(path, doc, index, next, rev)
    }
    pub fn plan_embedded_filters(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        next: &Filters,
        route: &[(String, String)],
    ) -> Result<EmbeddedEdit> {
        if doc.table.is_err() || doc.origin.as_ref().is_some_and(|(_, i)| *i != index) {
            return Err("Обновите представление базы".into());
        }
        self.plan_embedded_definition(path, doc, route, |target, rev| {
            Self::update_filters(target, doc, &index, next, rev)
        })
    }
    fn update_filters(
        path: &str,
        doc: &Document,
        index: &usize,
        next: &Filters,
        rev: &str,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let src = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut expected: Value = parse(src)?;
        let old = doc.filters_at(*index)?;
        if old == *next {
            return Err("Фильтры не изменились".into());
        }
        let extra = fields(&expected);
        let mut changed = src.to_owned();
        let mut plan = Plan::default();
        for (scope, before, after) in [
            (None, &old.common, &next.common),
            (Some(*index), &old.local, &next.local),
        ] {
            plan.check(&Expr::filter(after, 0)?, &old.formulas, 0)?;
            if before == after {
                continue;
            }
            changed = patch("filters", &changed, scope, before, after)?;
            let target = match scope {
                Some(i) => &mut expected["views"][i],
                None => &mut expected,
            };
            if after.is_null() {
                target
                    .as_object_mut()
                    .ok_or("Нет поля фильтра")?
                    .remove("filters");
            } else {
                target["filters"] = after.clone()
            }
        }
        let replacement = format!("{}{}", &raw[..raw.len() - src.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err("Не удалось сохранить остальные поля YAML".into());
        }
        let describe =
            |f: &Filters| format!("Все представления · {}\nТекущее · {}", f.common, f.local);
        Ok(RenamePlan {
            remap: Some(PositionChange::Filters {
                index: *index,
                common: old.common != next.common,
            }),
            path: path.into(),
            rev: rev.to_owned(),
            original: raw.clone(),
            replacement,
            old: describe(&old),
            new: describe(next),
            extra,
        })
    }
}

/// A read-only evaluation of the proposed definition. Retain the file context
/// for this.file and use the exact same sorting, grouping and limit as opening it.
pub struct FilterPreview {
    path: String,
    revision: String,
    source: String,
    index: usize,
    sort: Option<(usize, bool)>,
    affected: Vec<usize>,
}
impl RenamePlan {
    pub fn filter_preview(
        &self,
        doc: &Document,
        sort: Option<(usize, bool)>,
    ) -> Result<FilterPreview> {
        let (revision, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        if revision != &self.rev || doc.source != self.original {
            return Err("План относится к другой версии базы".into());
        }
        Ok(FilterPreview {
            path: self.path.clone(),
            revision: revision.clone(),
            source: self.replacement.clone(),
            index: *index,
            affected: match &self.remap {
                Some(PositionChange::Filters { common: true, .. }) => {
                    (0..doc.views.len()).filter(|i| i != index).collect()
                }
                Some(PositionChange::FormulaViews(views)) => {
                    views.iter().copied().filter(|i| i != index).collect()
                }
                Some(PositionChange::FormulaColumns(views)) => {
                    views.keys().copied().filter(|i| i != index).collect()
                }
                _ => Vec::new(),
            },
            sort,
        })
    }
}
impl FilterPreview {
    pub fn check_summary_views(
        &self,
        v: &Vault,
        name: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<String> {
        let mut report = String::new();
        let root: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        for (i, view) in root.views.iter().enumerate() {
            if i == self.index || !summaries::uses(view, name) {
                continue;
            }
            if cancelled() {
                return Err("Отменено".into());
            }
            if v.base_changed(&self.path, &self.revision) {
                return Err("База изменилась. Обновите представление".into());
            }
            let title = view["name"].as_str().unwrap_or("Без названия");
            let table = v
                .source_with_column(self.source.clone(), i, Some(&self.path), None, &cancelled)
                .and_then(|d| d.table)
                .map_err(|e| format!("Сводка «{name}», представление {} «{title}» · {e}", i + 1))?;
            report.push_str(&format!(
                "{} · {title} · строк {} · строк итогов {}\n",
                i + 1,
                table.rows.len(),
                table.summaries.len()
            ));
            if table.random_sample.is_some() {
                report
                    .push_str("random() · При загрузке значения и состав строк могут измениться\n");
            }
            if table.skipped + table.incomplete_yaml + table.incomplete_backlinks > 0 {
                report.push_str(&format!(
                    "Пропущенные файлы {} · неполный YAML {} · неполные обратные ссылки {}\n",
                    table.skipped, table.incomplete_yaml, table.incomplete_backlinks
                ));
            }
        }
        Ok(report)
    }
    pub fn evaluate(self, v: &Vault, cancelled: impl Fn() -> bool) -> Result<super::super::Table> {
        self.evaluate_with_formula(v, None, cancelled)
    }
    pub fn evaluate_with_formula(
        self,
        v: &Vault,
        key: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<super::super::Table> {
        if key.is_some_and(|k| !k.starts_with("formula.")) {
            return Err("Нужен ключ формулы".into());
        }
        if cancelled() {
            return Err("Отменено".into());
        }
        if v.base_changed(&self.path, &self.revision) {
            return Err("База изменилась. Обновите представление".into());
        }
        // Shared formula and filter changes can affect other views. Do not approve a
        // preview when a dependent background view cannot be evaluated.
        for i in self.affected {
            if cancelled() {
                return Err("Отменено".into());
            }
            if v.base_changed(&self.path, &self.revision) {
                return Err("База изменилась. Обновите представление".into());
            }
            v.source_with_column(self.source.clone(), i, Some(&self.path), None, &cancelled)
                .and_then(|d| d.table)
                .map_err(|e| format!("Представление {} · {e}", i + 1))?;
        }
        let mut table = v
            .source_with_column(self.source, self.index, Some(&self.path), key, &cancelled)?
            .table?;
        if let Some((col, desc)) = self.sort {
            table.sort(Some(col), desc)
        }
        if cancelled() {
            return Err("Отменено".into());
        }
        if v.base_changed(&self.path, &self.revision) {
            return Err("Во время расчёта база изменилась. Обновите представление".into());
        }
        Ok(table)
    }
}
