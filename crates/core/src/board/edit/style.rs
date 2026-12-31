use super::super::End;
use super::*;

pub struct StyleDraft {
    path: String,
    rev: String,
    items: Vec<StyleItem>,
    ends: Option<[bool; 2]>,
}
struct StyleItem {
    id: String,
    index: usize,
    color: Option<String>,
}
impl StyleDraft {
    pub fn original_colors(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.items
            .iter()
            .map(|item| (item.id.as_str(), item.color.as_deref()))
    }

    pub fn id(&self) -> &str {
        &self.items[0].id
    }
    pub fn color(&self) -> &str {
        if self.mixed() {
            ""
        } else {
            self.items[0].color.as_deref().unwrap_or_default()
        }
    }
    pub fn mixed(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.color != self.items[0].color)
    }
    pub fn count(&self) -> usize {
        self.items.len()
    }
    pub fn arrows(&self) -> Option<[bool; 2]> {
        self.ends
    }
    pub fn description(&self) -> String {
        if self.mixed() {
            format!("Карточек · {} · разные цвета", self.count())
        } else {
            describe(self.color(), self.ends)
        }
    }
}
fn describe(value: &str, ends: Option<[bool; 2]>) -> String {
    let tint = if value.is_empty() {
        "по умолчанию"
    } else {
        value
    };
    let mut s = format!("Цвет · {tint}");
    if let Some(pair) = ends {
        s.push_str(match pair {
            [false, false] => " · без стрелок",
            [true, false] => " · ← в начале",
            [false, true] => " · → в конце",
            [true, true] => " · ↔ с двух сторон",
        });
    }
    s
}
impl Board {
    pub fn style_selection(
        &self,
        path: &str,
        selected: &std::collections::BTreeSet<usize>,
    ) -> Option<StyleDraft> {
        if selected.is_empty() {
            return None;
        }
        let items = selected
            .iter()
            .map(|&index| {
                let node = self.nodes.get(index)?;
                Some(StyleItem {
                    id: node.id.clone(),
                    index,
                    color: node.color.clone(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(StyleDraft {
            path: path.into(),
            rev: self.revision.clone(),
            items,
            ends: None,
        })
    }
    pub fn style_draft(&self, path: &str, id: &str, edge: bool) -> Option<StyleDraft> {
        let (index, color, ends) = if edge {
            let (i, e) = self.edges.iter().enumerate().find(|(_, e)| e.id == id)?;
            (
                i,
                e.color.clone(),
                Some([e.from_end == End::Arrow, e.to_end == End::Arrow]),
            )
        } else {
            let i = *self.index.get(id)?;
            (i, self.nodes.get(i)?.color.clone(), None)
        };
        Some(StyleDraft {
            path: path.into(),
            rev: self.revision.clone(),
            items: vec![StyleItem {
                id: id.into(),
                index,
                color,
            }],
            ends,
        })
    }
}
impl Vault {
    pub fn plan_style(
        &self,
        d: &StyleDraft,
        input: &str,
        ends: Option<[bool; 2]>,
    ) -> Result<CardPlan> {
        let color = input.trim();
        if !(matches!(color, "" | "1" | "2" | "3" | "4" | "5" | "6")
            || color
                .strip_prefix('#')
                .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit())))
        {
            return Err("Введите номер от 1 до 6 или цвет #RRGGBB".into());
        }
        if ends.is_some() != d.ends.is_some() {
            return Err("Проверьте тип объекта".into());
        }
        let collection = if ends.is_some() { "edges" } else { "nodes" };
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (mut cursor, mut expected) = Cursor::parse(
            &raw,
            collection,
            d.items.iter().map(|item| item.index).collect(),
        )?;
        let mut edits = vec![];
        let mut changed = 0;
        for target in &d.items {
            let before = edits.len();
            let item = expected[collection]
                .get_mut(target.index)
                .and_then(Value::as_object_mut)
                .ok_or("Нет объекта")?;
            if item.get("id").and_then(Value::as_str) != Some(&target.id)
                || item.get("color").is_some_and(|v| !v.is_string())
                || item.get("color").and_then(Value::as_str) != target.color.as_deref()
            {
                return Err("Проверьте исходный объект и цвет".into());
            }

            let mut append = String::new();
            let mut updates = vec![];
            if color.is_empty() && target.color.is_some() {
                let key = cursor
                    .color_keys
                    .remove(&target.index)
                    .ok_or("Нет ключа цвета")?;
                let end = cursor
                    .spans
                    .remove(&(target.index, "color".into()))
                    .ok_or("Нет цвета")?
                    .end;
                // Delete only the member and one adjacent comma. Preserve surrounding whitespace.
                let prefix = raw[..key].trim_end();
                let comma = if prefix.ends_with(',') {
                    prefix.len() - 1
                } else {
                    let next = raw.len() - raw[end..].trim_start().len();
                    if raw.as_bytes().get(next) != Some(&b',') {
                        return Err("Нет разделителя цвета".into());
                    }
                    next
                };
                edits.push((key..end, String::new()));
                edits.push((comma..comma + 1, String::new()));
                item.remove("color");
            } else if color != target.color.as_deref().unwrap_or_default() {
                updates.push(("color", color))
            }
            if let (Some(before), Some(after)) = (d.ends, ends) {
                for (i, key) in ["fromEnd", "toEnd"].into_iter().enumerate() {
                    if before[i] != after[i] {
                        updates.push((key, if after[i] { "arrow" } else { "none" }))
                    }
                }
            }
            for (key, value) in updates {
                let encoded = serde_json::to_string(value).map_err(err)?;
                if item.insert(key.into(), value.into()).is_some() {
                    let span = cursor
                        .spans
                        .remove(&(target.index, key.into()))
                        .ok_or("Нет поля оформления")?;
                    edits.push((span, encoded))
                } else {
                    append.push_str(&format!(",\"{key}\":{encoded}"))
                }
            }
            if !append.is_empty() {
                let end = *cursor
                    .ends
                    .get(&target.index)
                    .ok_or("Нет границы объекта")?;
                edits.push((end..end, append))
            }
            changed += usize::from(edits.len() > before);
        }
        let mut summary = describe(color, ends);
        if d.count() > 1 {
            summary.push_str(&format!(" · изменится карточек {changed} из {}", d.count()));
        }
        let mut plan = cursor.finish(&d.path, &d.rev, edits, expected, summary)?;
        plan.targets = d
            .items
            .iter()
            .map(|item| {
                if ends.is_some() {
                    crate::CanvasMatch::Edge(item.id.clone())
                } else {
                    crate::CanvasMatch::Node(item.id.clone())
                }
            })
            .collect();
        Ok(plan)
    }
}
