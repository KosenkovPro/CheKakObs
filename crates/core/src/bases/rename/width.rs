use super::super::{Presentation, View};
use super::*;
use std::collections::BTreeMap;

fn alternate(key: &str) -> Option<String> {
    if key.starts_with("file.") || key.starts_with("formula.") {
        return None;
    }
    Some(
        key.strip_prefix("note.")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("note.{key}")),
    )
}
pub(in crate::bases) fn width(key: &str, sizes: &Value) -> f32 {
    sizes
        .get(key)
        .or_else(|| sizes.get(alternate(key)?))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.)
        .map_or(196., |v| v.clamp(48., 4096.) as f32)
}
#[derive(Deserialize)]
struct Located {
    views: Vec<Sizes>,
}
#[derive(Deserialize)]
struct Sizes {
    #[serde(default, alias = "columnSize")]
    column_size: BTreeMap<String, serde_saphyr::Spanned<f64>>,
}
impl Vault {
    pub fn plan_base_width(
        &self,
        path: &str,
        doc: &Document,
        column: usize,
        pixels: Option<u16>,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        if !self.is_base(path)
            || self.revision(path, raw.as_bytes()) != *rev
            || table.presentation != Presentation::Table
        {
            return Err("Обновите базу и выберите таблицу".into());
        }
        Self::update_width(path, doc, index, column, pixels, rev)
    }
    pub fn plan_embedded_width(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        column: usize,
        pixels: Option<u16>,
        route: &[(String, String)],
    ) -> Result<EmbeddedEdit> {
        if doc.revision != super::super::position_revision(&doc.source, index)
            || index >= doc.views.len()
            || doc.origin.as_ref().is_some_and(|(_, i)| *i != index)
        {
            return Err("Обновите представление базы".into());
        }
        self.plan_embedded_definition(path, doc, route, |target, rev| {
            Self::update_width(target, doc, &index, column, pixels, rev)
        })
    }
    fn update_width(
        path: &str,
        doc: &Document,
        index: &usize,
        column: usize,
        pixels: Option<u16>,
        rev: &String,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        if table.presentation != Presentation::Table {
            return Err("Выберите таблицу".into());
        }
        let key = table.column_key(column).ok_or("Столбец недоступен")?;
        if pixels.is_some_and(|p| !(48..=4096).contains(&p)) {
            return Err("Ширина от 48 до 4096 пикселей".into());
        }
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let src = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut expected: Value = parse(src)?;
        let extra = fields(&expected);
        let selected = &mut expected["views"][*index];
        let field = if selected.get("column_size").is_some() {
            "column_size"
        } else {
            "columnSize"
        };
        let old = &selected[field];
        let mut sizes = if old.is_null() {
            serde_json::Map::new()
        } else {
            old.as_object()
                .ok_or("Неизвестный формат ширины столбцов")?
                .clone()
        };
        let alias = alternate(key).filter(|k| sizes.contains_key(k));
        let target = if sizes.contains_key(key) {
            key
        } else {
            alias.as_deref().unwrap_or(key)
        };
        let current = sizes.get(target).cloned();
        if let Some(px) = pixels {
            if current.as_ref().and_then(Value::as_f64) == Some(f64::from(px)) {
                return Err("Ширина не изменилась".into());
            }
            sizes.insert(target.to_owned(), Value::from(px));
        } else if sizes.remove(target).is_none() {
            return Err("У столбца уже стандартная ширина".into());
        }
        let next = if sizes.is_empty() {
            Value::Null
        } else {
            Value::Object(sizes)
        };
        let changed = if let (Some(px), Some(before)) = (pixels, current) {
            let located: Located = parse(src)?;
            let pos = located
                .views
                .get(*index)
                .and_then(|v| v.column_size.get(target))
                .ok_or("Нет координат ширины")?
                .defined
                .span();
            let start = pos.byte_offset().ok_or("Нет начала числа")? as usize;
            let end = start + pos.byte_len().ok_or("Нет конца числа")? as usize;
            let token = src.get(start..end).ok_or("Не найдена ширина")?;
            if !before.is_number()
                || token.contains(['\n', '\r'])
                || parse::<Value>(token)? != before
            {
                return Err("Не удалось отделить ширину от разметки".into());
            }
            let mut out = src.to_owned();
            out.replace_range(start..end, &px.to_string());
            out
        } else {
            if old
                .as_object()
                .is_some_and(|map| map.values().any(|v| !v.is_number()))
            {
                return Err(
                    "В настройках ширины есть нестандартные значения. Откройте исходник".into(),
                );
            }
            patch::patch(field, src, Some(*index), old, &next)?
        };
        if next.is_null() {
            selected
                .as_object_mut()
                .ok_or("Нет представления")?
                .remove(field);
        } else {
            selected[field] = next
        }
        let view: View = serde_json::from_value(selected.clone()).map_err(err)?;
        for (i, k) in table.keys.iter().enumerate() {
            let want = if i == column {
                pixels.map_or(196., f32::from)
            } else {
                table.widths[i]
            };
            if width(k, &view.column_size) != want {
                return Err("Ключ ширины используется несколькими столбцами или задан дважды. Проверьте исходник".into());
            }
        }
        let replacement = format!("{}{}", &raw[..raw.len() - src.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err("Не удалось сохранить остальные поля YAML".into());
        }
        Ok(RenamePlan {
            remap: Some(PositionChange::Width(column)),
            path: path.into(),
            rev: rev.clone(),
            original: raw.clone(),
            replacement,
            extra,
            old: format!("{key} · {} px", table.widths[column]),
            new: format!(
                "{key} · {}",
                pixels.map_or_else(|| "196 px по умолчанию".into(), |v| format!("{v} px"))
            ),
        })
    }
}
