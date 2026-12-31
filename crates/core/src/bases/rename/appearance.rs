use super::super::{Definition, Expr, Marker, Plan, Presentation, View};
use super::*;
use serde_json::json;

#[derive(Clone, PartialEq)]
pub struct Appearance {
    pub presentation: Presentation,
    pub image: String,
}
impl Appearance {
    fn from_view(view: View) -> Result<Self> {
        Ok(Self {
            presentation: view.presentation()?,
            image: view.image.unwrap_or_default(),
        })
    }
    fn fields(&self) -> Result<Vec<(&'static str, Value)>> {
        match &self.presentation {
            Presentation::Table => Err("Выберите карточки или список".into()),
            Presentation::Cards {
                width,
                aspect,
                contain,
            } => {
                if !(60.0..=1200.).contains(width) || !(0.1..=10.).contains(aspect) {
                    return Err("Ширина от 60 до 1200, соотношение сторон от 0,1 до 10".into());
                }
                let decimal = |n: f32| serde_json::from_str::<Value>(&n.to_string()).map_err(err);
                Ok(vec![
                    ("cardSize", decimal(*width)?),
                    ("imageAspectRatio", decimal(*aspect)?),
                    (
                        "imageFit",
                        json!(if *contain { "contain" } else { "cover" }),
                    ),
                    (
                        "image",
                        if self.image.is_empty() {
                            Value::Null
                        } else {
                            json!(self.image)
                        },
                    ),
                ])
            }
            Presentation::List {
                marker,
                indent,
                separator,
            } => {
                if separator.len() > 128 {
                    return Err("Разделитель длиннее 128 байт".into());
                }
                let style = match marker {
                    Marker::Bullet => "bullets",
                    Marker::Number => "numbers",
                    Marker::None => "none",
                };
                Ok(vec![
                    ("markers", json!(style)),
                    ("indentProperties", json!(indent)),
                    ("separator", json!(separator)),
                ])
            }
        }
    }
}
impl Document {
    pub fn appearance(&self) -> Result<Appearance> {
        let (_, index) = self.origin.as_ref().ok_or("Откройте файл базы")?;
        self.appearance_at(*index)
    }
    pub fn appearance_at(&self, index: usize) -> Result<Appearance> {
        if self.revision != super::super::position_revision(&self.source, index) {
            return Err("Обновите представление базы".into());
        }
        let root: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        let selected = root.views.get(index).ok_or("Нет представления")?;
        Appearance::from_view(serde_json::from_value(selected.clone()).map_err(err)?)
    }
}
impl Vault {
    pub fn plan_base_appearance(
        &self,
        path: &str,
        doc: &Document,
        next: &Appearance,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемое представление".into());
        }
        Self::update_appearance(path, doc, index, next, rev)
    }
    pub fn plan_embedded_appearance(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        next: &Appearance,
        route: &[(String, String)],
    ) -> Result<EmbeddedEdit> {
        if doc.table.is_err() || doc.origin.as_ref().is_some_and(|(_, i)| *i != index) {
            return Err("Обновите представление базы".into());
        }
        self.plan_embedded_definition(path, doc, route, |target, rev| {
            Self::update_appearance(target, doc, &index, next, rev)
        })
    }
    fn update_appearance(
        path: &str,
        doc: &Document,
        index: &usize,
        next: &Appearance,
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
        let extra = fields(&expected);
        let old = doc.appearance_at(*index)?;
        if std::mem::discriminant(&old.presentation) != std::mem::discriminant(&next.presentation) {
            return Err("Тип представления изменился".into());
        }
        if old.image != next.image && !next.image.is_empty() {
            if next.image.trim() != next.image
                || next.image.len() > 1024
                || next.image.chars().any(char::is_control)
            {
                return Err("Проверьте ключ обложки".into());
            }
            let def: Definition = parse(src)?;
            Plan::default().check(&Expr::Key(next.image.clone()), &def.formulas, 0)?;
        }
        let selected = &mut expected["views"][*index];
        let mut changed = src.to_owned();
        let mut before = Vec::new();
        let mut after = Vec::new();
        for ((key, previous), (_, new)) in old.fields()?.into_iter().zip(next.fields()?) {
            if previous == new {
                continue;
            }
            before.push(format!("{key} · {previous}"));
            after.push(format!("{key} · {new}"));
            changed = patch::patch(key, &changed, Some(*index), &selected[key], &new)?;
            if new.is_null() {
                selected
                    .as_object_mut()
                    .ok_or("Нет представления")?
                    .remove(key);
            } else {
                selected[key] = new;
            }
        }
        if after.is_empty() {
            return Err("Оформление не изменилось".into());
        }
        if Appearance::from_view(serde_json::from_value(selected.clone()).map_err(err)?)? != *next {
            return Err("Проверьте настройки представления".into());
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
            old: before.join("\n"),
            new: after.join("\n"),
        })
    }
}
