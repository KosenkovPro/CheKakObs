use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BackgroundMode {
    Cover,
    Ratio,
    Repeat,
}
impl BackgroundMode {
    pub fn key(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Ratio => "ratio",
            Self::Repeat => "repeat",
        }
    }
}
pub struct BackgroundDraft {
    path: String,
    rev: String,
    index: usize,
    id: String,
    image: Option<String>,
    mode: Option<String>,
}
impl BackgroundDraft {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn image(&self) -> &str {
        self.image.as_deref().unwrap_or_default()
    }
    pub fn mode(&self) -> Result<BackgroundMode> {
        match self.mode.as_deref().unwrap_or("cover") {
            "cover" => Ok(BackgroundMode::Cover),
            "ratio" => Ok(BackgroundMode::Ratio),
            "repeat" => Ok(BackgroundMode::Repeat),
            _ => Err("Неизвестный режим фона. Изменение заблокировано".into()),
        }
    }
    pub fn description(&self) -> String {
        match (&self.image, &self.mode) {
            (None, None) => "Без фона".into(),
            _ => format!(
                "{} · {}",
                self.image(),
                self.mode.as_deref().unwrap_or("cover")
            ),
        }
    }
}
impl Board {
    pub fn background_draft(&self, path: &str, id: &str) -> Option<BackgroundDraft> {
        let index = *self.index.get(id)?;
        let Kind::Group {
            background,
            background_style,
            ..
        } = &self.nodes.get(index)?.kind
        else {
            return None;
        };
        Some(BackgroundDraft {
            path: path.into(),
            rev: self.revision.clone(),
            index,
            id: id.into(),
            image: background.clone(),
            mode: background_style.clone(),
        })
    }
}
impl Vault {
    /// Return the exact local image bytes bound to the review, or None for removal.
    pub fn plan_background(
        &self,
        d: &BackgroundDraft,
        input: &str,
        mode: BackgroundMode,
    ) -> Result<(CardPlan, Option<Vec<u8>>)> {
        let old_mode = d.mode()?;
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (mut cursor, mut expected) = Cursor::parse(&raw, "nodes", HashSet::from([d.index]))?;
        let item = expected["nodes"]
            .get_mut(d.index)
            .and_then(Value::as_object_mut)
            .ok_or("Нет группы")?;
        if item.get("id").and_then(Value::as_str) != Some(&d.id)
            || item.get("type").and_then(Value::as_str) != Some("group")
        {
            return Err("Группа изменилась".into());
        }
        for (key, before) in [("background", &d.image), ("backgroundStyle", &d.mode)] {
            if item.get(key).is_some_and(|v| !v.is_string())
                || item.get(key).and_then(Value::as_str) != before.as_deref()
            {
                return Err("Проверьте исходные поля фона".into());
            }
        }
        let mut edits = Vec::new();
        if input.is_empty() {
            let mut retained = false;
            for (i, (remove, span)) in cursor.members.iter().enumerate() {
                // Keep one separator before every retained member except the first.
                if i > 0 && (*remove || !retained) {
                    let start = cursor.members[i - 1].1.end;
                    let comma = start
                        + raw[start..span.start]
                            .find(',')
                            .ok_or("Нет разделителя полей")?;
                    edits.push((comma..comma + 1, String::new()))
                }
                if *remove {
                    edits.push((span.clone(), String::new()))
                } else {
                    retained = true
                }
            }
            item.remove("background");
            item.remove("backgroundStyle");
            return Ok((
                cursor.finish(&d.path, &d.rev, edits, expected, "Без фона".into())?,
                None,
            ));
        }
        let mut append = String::new();
        for (key, value) in [("background", input), ("backgroundStyle", mode.key())] {
            if item.get(key).and_then(Value::as_str) == Some(value)
                || (key == "backgroundStyle"
                    && d.mode.is_none()
                    && d.image.is_some()
                    && mode == old_mode)
            {
                continue;
            }
            let encoded = serde_json::to_string(value).map_err(err)?;
            if item.insert(key.into(), value.into()).is_some() {
                let span = cursor
                    .spans
                    .remove(&(d.index, key.into()))
                    .ok_or("Нет поля фона")?;
                edits.push((span, encoded))
            } else {
                append.push_str(&format!(",\"{key}\":{encoded}"))
            }
        }
        if !append.is_empty() {
            let end = *cursor.ends.get(&d.index).ok_or("Нет границы группы")?;
            edits.push((end..end, append))
        }
        let mut plan = cursor.finish(
            &d.path,
            &d.rev,
            edits,
            expected,
            format!("{} · {}", input, mode.key()),
        )?;
        let (rev, bytes) = self.image_snapshot(input)?;
        plan.image = Some((input.into(), rev));
        Ok((plan, Some(bytes)))
    }
}
