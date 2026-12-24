use super::*;
use std::collections::{BTreeSet, HashMap};

impl Board {
    pub fn selection_draft(
        &self,
        path: &str,
        id: &str,
        selected: &BTreeSet<usize>,
    ) -> Option<CardDraft> {
        let mut d = self.geometry_draft(path, id)?;
        if !selected.contains(&d.index) || selected.len() < 2 {
            return Some(d);
        }
        let mut included = selected.clone();
        for &idx in selected {
            let group = self.nodes.get(idx)?;
            if matches!(group.kind, Kind::Group { .. }) {
                let bounds = Geometry::from(group);
                included.extend(
                    self.nodes
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| bounds.contains((*n).into()))
                        .map(|(i, _)| i),
                );
            }
        }
        d.members = included
            .into_iter()
            .filter(|i| *i != d.index)
            .map(|index| {
                let n = &self.nodes[index];
                Member {
                    index,
                    id: n.id.clone(),
                    original: n.into(),
                }
            })
            .collect();
        Some(d)
    }
}
impl CardDraft {
    pub fn contains_node(&self, index: usize) -> bool {
        self.index == index
            || self
                .members
                .binary_search_by_key(&index, |m| m.index)
                .is_ok()
    }
    pub fn count(&self) -> usize {
        1 + self.members.len()
    }
}
impl Vault {
    pub fn plan_duplicate(&self, d: &CardDraft, next: Geometry) -> Result<CardPlan> {
        let dx = i64::from(next.x) - i64::from(d.geometry.x);
        let dy = i64::from(next.y) - i64::from(d.geometry.y);
        if dx == 0 && dy == 0 || d.geometry.translated(dx, dy) != Some(next) {
            return Err("Переместите копию в пределах холста".into());
        }
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (mut cursor, mut expected) = Cursor::parse(&raw, "duplicate", HashSet::new())?;
        let mut used: HashSet<String> = ["nodes", "edges"]
            .into_iter()
            .flat_map(|k| expected[k].as_array().into_iter().flatten())
            .filter_map(|v| v["id"].as_str().map(str::to_owned))
            .collect();
        let mut fresh = |group: usize, index: usize| {
            (0..)
                .map(|salt| {
                    blake3::hash(format!("copy-{}-{group}-{index}-{salt}", d.rev).as_bytes())
                        .to_hex()[..16]
                        .to_owned()
                })
                .find(|id| used.insert(id.clone()))
                .ok_or("Нет свободного ID")
        };
        let mut mapped = HashMap::<String, String>::new();
        let mut edits = Vec::new();
        let mut report = String::new();
        for (group, key) in ["nodes", "edges"].into_iter().enumerate() {
            let Some(items) = expected.get_mut(key).and_then(Value::as_array_mut) else {
                if group == 0 {
                    return Err("Нет массива карточек".into());
                }
                continue;
            };
            let mut additions = Vec::new();
            let mut insert = String::new();
            for (index, src) in items.iter().enumerate() {
                let mut changes = Vec::new();
                if group == 0 {
                    if !d.contains_node(index) {
                        continue;
                    }
                    for (field, delta) in [("x", dx), ("y", dy)] {
                        let value = src[field]
                            .as_i64()
                            .and_then(|v| v.checked_add(delta))
                            .filter(|n| n.unsigned_abs() <= 8_000_000)
                            .ok_or("Копия выходит за пределы холста")?;
                        changes.push((field, Value::from(value)));
                    }
                } else {
                    let Some(from) = src["fromNode"].as_str().and_then(|id| mapped.get(id)) else {
                        continue;
                    };
                    let Some(to) = src["toNode"].as_str().and_then(|id| mapped.get(id)) else {
                        continue;
                    };
                    changes.push(("fromNode", Value::String(from.clone())));
                    changes.push(("toNode", Value::String(to.clone())));
                }
                let destination = items.len() + additions.len();
                if destination >= if group == 0 { 3000 } else { 6000 } {
                    return Err("Превышен предел карточек или связей холста".into());
                }
                let id = fresh(group, index)?;
                if group == 0 {
                    mapped.insert(
                        src["id"].as_str().ok_or("Нет ID карточки")?.into(),
                        id.clone(),
                    );
                }
                changes.push(("id", Value::String(id)));
                let span = cursor.objects[group]
                    .get(index)
                    .ok_or("Нет границ объекта")?
                    .clone();
                let mut copy = src.clone();
                let mut patches = Vec::new();
                for (field, value) in changes {
                    let range = cursor
                        .spans
                        .get(&(index * 2 + group, field.to_owned()))
                        .ok_or("Нет границ поля")?;
                    patches.push((range, value.to_string()));
                    copy[field] = value;
                }
                patches.sort_unstable_by_key(|(r, _)| r.start);
                let mut pos = span.start;
                insert.push(',');
                let start = insert.len();
                for (r, value) in patches {
                    insert.push_str(raw.get(pos..r.start).ok_or("Пересечение полей")?);
                    insert.push_str(&value);
                    pos = r.end;
                }
                insert.push_str(raw.get(pos..span.end).ok_or("Граница копии")?);
                report.push_str(&insert[start..]);
                report.push('\n');
                additions.push(copy);
                cursor.copies.insert((group, destination), index);
            }
            if group == 0 && mapped.len() != d.count() {
                return Err("Изменился состав выделения".into());
            }
            if !additions.is_empty() {
                let end = if group == 0 {
                    cursor.nodes_end
                } else {
                    cursor.edges_end
                }
                .ok_or("Нет конца массива")?;
                edits.push((end..end, insert));
                items.extend(additions);
            }
        }
        let mut plan = cursor.finish(&d.path, &d.rev, edits, expected, report)?;
        plan.duplicates = mapped;
        Ok(plan)
    }
}
