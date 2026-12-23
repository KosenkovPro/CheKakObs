use super::*;
use serde_json::json;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NewCard {
    Text,
    Group,
    File,
    Link,
}
enum Operation {
    Insert(Geometry),
    Remove { edge: bool },
}
pub struct ObjectDraft {
    rev: String,
    path: String,
    id: String,
    op: Operation,
}
impl ObjectDraft {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn removing(&self) -> bool {
        matches!(self.op, Operation::Remove { .. })
    }
    pub fn edge(&self) -> bool {
        matches!(self.op, Operation::Remove { edge: true })
    }
}
impl Board {
    pub fn new_card(&self, path: &str, g: Geometry) -> Result<ObjectDraft> {
        if self.nodes.len() >= 3000
            || g.x.unsigned_abs() > 8_000_000
            || g.y.unsigned_abs() > 8_000_000
            || !(1..=1_000_000).contains(&g.width)
            || !(1..=1_000_000).contains(&g.height)
        {
            return Err("Проверьте размер, координаты и количество карточек".into());
        }
        let id = (0..)
            .map(|i| {
                blake3::hash(format!("node-{}-{i}", self.revision).as_bytes()).to_hex()[..16]
                    .to_owned()
            })
            .find(|id| !self.index.contains_key(id) && !self.edges.iter().any(|e| &e.id == id))
            .ok_or("Нет свободного ID")?;
        Ok(ObjectDraft {
            rev: self.revision.clone(),
            path: path.into(),
            id,
            op: Operation::Insert(g),
        })
    }
    pub fn remove_object(&self, path: &str, id: &str, edge: bool) -> Option<ObjectDraft> {
        let found = if edge {
            self.edges.iter().any(|e| e.id == id)
        } else {
            self.index.contains_key(id)
        };
        found.then(|| ObjectDraft {
            rev: self.revision.clone(),
            path: path.into(),
            id: id.into(),
            op: Operation::Remove { edge },
        })
    }
}
impl Vault {
    pub fn plan_new_card(&self, d: &ObjectDraft, kind: NewCard, input: &str) -> Result<CardPlan> {
        let Operation::Insert(g) = d.op else {
            return Err("Нет новой карточки".into());
        };
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (cursor, mut expected) = Cursor::parse(&raw, "objects", HashSet::new())?;
        if input.len() > LIMIT || input.contains('\0') {
            return Err("Проверьте содержимое карточки".into());
        }
        let mut node = json!({"id":d.id,"x":g.x,"y":g.y,"width":g.width,"height":g.height});
        let value = input.trim();
        match kind {
            NewCard::Text => {
                let text = input.replace("\r\n", "\n");
                if text.contains('\r') {
                    return Err("Неподдерживаемые окончания строк".into());
                }
                node["type"] = "text".into();
                node["text"] = text.into();
            }
            NewCard::Group => {
                if value.chars().count() > 256 || input.chars().any(char::is_control) {
                    return Err("Название группы до 256 символов в одну строку".into());
                }
                node["type"] = "group".into();
                if !value.is_empty() {
                    node["label"] = value.into()
                }
            }
            NewCard::File => {
                if !(self.paths.contains(value)
                    || self.assets.contains(value)
                    || self.bases.contains(value)
                    || self.canvases.contains(value))
                    || value == d.path
                {
                    return Err("Укажите путь к существующему файлу относительно хранилища".into());
                }
                self.canonical_file(value)?;
                node["type"] = "file".into();
                node["file"] = value.into()
            }
            NewCard::Link => {
                crate::web::address(value)?;
                node["type"] = "link".into();
                node["url"] = value.into()
            }
        }
        let token = node.to_string();
        let (end, insert) = if let Some(end) = cursor.nodes_end {
            let nodes = expected["nodes"]
                .as_array_mut()
                .ok_or("Нет массива карточек")?;
            if nodes.len() >= 3000 || nodes.iter().any(|n| n["id"] == d.id) {
                return Err("Не удалось добавить карточку".into());
            }
            let sep = if nodes.is_empty() { "" } else { "," };
            nodes.push(node);
            (end, format!("{sep}{token}"))
        } else {
            let object = expected.as_object_mut().ok_or("Нет корня холста")?;
            if object.contains_key("nodes") {
                return Err("Проверьте массив карточек".into());
            }
            let sep = if object.is_empty() { "" } else { "," };
            object.insert("nodes".into(), Value::Array(vec![node]));
            (
                cursor.root_end.ok_or("Нет границы холста")?,
                format!("{sep}\"nodes\":[{token}]"),
            )
        };
        cursor.finish(&d.path, &d.rev, vec![(end..end, insert)], expected, token)
    }
    pub fn plan_remove_object(&self, d: &ObjectDraft) -> Result<CardPlan> {
        let Operation::Remove { edge } = d.op else {
            return Err("Нет объекта удаления".into());
        };
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (cursor, mut expected) = Cursor::parse(&raw, "objects", HashSet::new())?;
        let mut edits = Vec::new();
        let mut token = String::new();
        let mut selected = false;
        for (i, key) in ["nodes", "edges"].into_iter().enumerate() {
            let Some(items) = expected.get_mut(key).and_then(|v| v.as_array_mut()) else {
                continue;
            };
            let ranges = &cursor.objects[i];
            if ranges.len() != items.len() {
                return Err("Не определены границы объектов".into());
            }
            let mut retained = Vec::new();
            for (j, item) in items.drain(..).enumerate() {
                let direct = (i == 1) == edge && item["id"] == d.id;
                selected |= direct;
                let remove = direct
                    || (!edge && i == 1 && (item["fromNode"] == d.id || item["toNode"] == d.id));
                // Keep one separator before each retained item except the first.
                if j > 0 && (remove || retained.is_empty()) {
                    let start = ranges[j - 1].end;
                    let comma = start
                        + raw[start..ranges[j].start]
                            .find(',')
                            .ok_or("Нет разделителя")?;
                    edits.push((comma..comma + 1, String::new()))
                }
                if remove {
                    let span = ranges[j].clone();
                    let _ = writeln!(token, "{key}[{j}] · {}", &raw[span.clone()]);
                    edits.push((span, String::new()));
                } else {
                    retained.push(item)
                }
            }
            *items = retained;
        }
        if !selected {
            return Err("Объект не найден".into());
        }
        cursor.finish(&d.path, &d.rev, edits, expected, token)
    }
}
