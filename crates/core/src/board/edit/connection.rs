use super::*;
use crate::board::Side;
use serde_json::json;

pub struct Connection {
    path: String,
    rev: String,
    id: String,
    before: String,
    change: Change,
}
enum Change {
    Create {
        from: String,
        from_side: Side,
        to: String,
        to_side: Side,
    },
    Redirect {
        index: usize,
        source: bool,
        node: String,
        side: Side,
    },
}
impl Cursor<'_> {
    pub(super) fn append_edge(
        &self,
        expected: &mut Value,
        edge: Value,
        value: &str,
        edits: &mut Vec<(std::ops::Range<usize>, String)>,
    ) -> Result<()> {
        if let Some(end) = self.edges_end {
            let edges = expected["edges"]
                .as_array_mut()
                .ok_or("Нет массива связей")?;
            if edges.len() >= 6000 || edges.iter().any(|e| e["id"] == edge["id"]) {
                return Err("Не удалось добавить связь".into());
            }
            let prefix = if edges.is_empty() { "" } else { "," };
            edits.push((end..end, format!("{prefix}{value}")));
            edges.push(edge)
        } else {
            if expected.get("edges").is_some() {
                return Err("Проверьте массив связей".into());
            }
            let end = self.root_end.ok_or("Нет границы холста")?;
            edits.push((end..end, format!(",\"edges\":[{value}]")));
            expected["edges"] = Value::Array(vec![edge]);
        }
        Ok(())
    }
}
impl Connection {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn before(&self) -> &str {
        &self.before
    }
}
impl Board {
    pub fn connect(&self, path: &str, from: (&str, Side), to: (&str, Side)) -> Result<Connection> {
        if self.edges.len() >= 6000
            || !self.index.contains_key(from.0)
            || !self.index.contains_key(to.0)
        {
            return Err("Проверьте карточки и число связей".into());
        }
        let id = (0..)
            .map(|i| {
                blake3::hash(format!("{}-{i}", self.revision).as_bytes()).to_hex()[..16].to_owned()
            })
            .find(|id| !self.index.contains_key(id) && !self.edges.iter().any(|e| &e.id == id))
            .ok_or("Нет свободного ID")?;
        Ok(Connection {
            path: path.into(),
            rev: self.revision.clone(),
            id,
            before: "Новая связь".into(),
            change: Change::Create {
                from: from.0.into(),
                from_side: from.1,
                to: to.0.into(),
                to_side: to.1,
            },
        })
    }

    pub fn redirect(
        &self,
        path: &str,
        id: &str,
        source: bool,
        node: &str,
        side: Side,
    ) -> Result<Connection> {
        if !self.index.contains_key(node) {
            return Err("Нет карточки".into());
        }
        let (index, edge) = self
            .edges
            .iter()
            .enumerate()
            .find(|(_, e)| e.id == id)
            .ok_or("Нет связи")?;
        Ok(Connection {
            path: path.into(),
            rev: self.revision.clone(),
            id: id.into(),
            before: format!("{:?} → {:?}", edge.from_node, edge.to_node),
            change: Change::Redirect {
                index,
                source,
                node: node.into(),
                side,
            },
        })
    }
}
impl Vault {
    pub fn plan_connection(&self, c: &Connection) -> Result<CardPlan> {
        let raw = self.read_canvas_revision(&c.path, &c.rev)?;
        let targets = match c.change {
            Change::Redirect { index, .. } => HashSet::from([index]),
            _ => HashSet::new(),
        };
        let (mut cursor, mut expected) = Cursor::parse(&raw, "edges", targets)?;
        let nodes = expected["nodes"].as_array().ok_or("Нет карточек")?;
        let exists = |id: &str| nodes.iter().any(|n| n["id"] == id);
        let mut edits = Vec::new();
        let token = match &c.change {
            Change::Create {
                from,
                from_side,
                to,
                to_side,
            } => {
                if !exists(from) || !exists(to) || exists(&c.id) {
                    return Err("Проверьте ID карточек и связи".into());
                }
                let edge = json!({"id":c.id,"fromNode":from,"fromSide":from_side,"toNode":to,"toSide":to_side});
                let value = edge.to_string();
                cursor.append_edge(&mut expected, edge, &value, &mut edits)?;
                value
            }
            Change::Redirect {
                index,
                source,
                node,
                side,
            } => {
                if !exists(node) {
                    return Err("Нет карточки".into());
                }
                let edge = expected["edges"].get_mut(*index).ok_or("Нет связи")?;
                if edge["id"] != c.id {
                    return Err("Связь изменилась".into());
                }
                let (key, anchor) = if *source {
                    ("fromNode", "fromSide")
                } else {
                    ("toNode", "toSide")
                };
                for (field, new) in [(key, json!(node)), (anchor, json!(side))] {
                    if edge[field] == new {
                        continue;
                    }
                    if let Some(span) = cursor.spans.remove(&(*index, field.into())) {
                        edits.push((span, new.to_string()));
                    } else if field == anchor && edge.get(field).is_none() {
                        let end = *cursor.ends.get(index).ok_or("Нет границы связи")?;
                        edits.push((end..end, format!(",\"{anchor}\":{new}")));
                    } else {
                        return Err("Нет поля связи".into());
                    }
                    edge[field] = new;
                }
                format!(
                    "{} · {key} = {} · {anchor} = {}",
                    if *source {
                        "Начало"
                    } else {
                        "Конец"
                    },
                    edge[key],
                    edge[anchor]
                )
            }
        };
        cursor.finish(&c.path, &c.rev, edits, expected, token)
    }
}
