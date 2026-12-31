use super::*;
use crate::board::Side;
use serde_json::json;
use std::fmt::Write;

#[path = "objects/placement.rs"]
mod placement;

pub(super) fn column_limits(g: Geometry, count: usize) -> Option<(usize, usize)> {
    let capacity = |start: i32, size: u32| {
        1 + ((8_000_000 - i64::from(start)) / (i64::from(size) + placement::GAP)) as usize
    };
    g.translated(0, 0)?;
    let min = count.div_ceil(capacity(g.y, g.height));
    let max = count.min(capacity(g.x, g.width));
    (min > 0 && min <= max).then_some((min, max))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NewCard {
    Text,
    Group,
    File,
    Link,
}
enum Operation {
    Insert(Geometry),
    Wrap(Geometry, usize, usize),
    Files(Geometry, Vec<String>, Vec<(Geometry, bool, String)>, usize),
    Remove { edge: bool },
}
struct Incoming {
    source: String,
    from: Side,
    to: Side,
    edge_id: String,
}
pub struct ObjectDraft {
    incoming: Option<Incoming>,
    removal: HashSet<String>,
    rev: String,
    path: String,
    id: String,
    op: Operation,
}
impl ObjectDraft {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn wrapped_extra(&self) -> Option<usize> {
        match self.op {
            Operation::Wrap(_, _, count) => Some(count),
            _ => None,
        }
    }
    pub fn file_neighbors(&self) -> impl Iterator<Item = (Geometry, bool)> + '_ {
        let nodes = match &self.op {
            Operation::Files(_, _, nodes, _) => nodes.as_slice(),
            _ => &[],
        };
        nodes.iter().map(|(rect, group, _)| (*rect, *group))
    }

    pub fn files(&self) -> bool {
        matches!(self.op, Operation::Files(..))
    }
    pub fn placement(&self) -> Option<Geometry> {
        match self.op {
            Operation::Insert(g) | Operation::Wrap(g, ..) => Some(g),
            _ => None,
        }
    }
    pub fn incoming_source(&self) -> Option<&str> {
        self.incoming.as_ref().map(|edge| edge.source.as_str())
    }
    pub fn connected_geometry(&self) -> Option<(Geometry, Side, Side)> {
        let Operation::Insert(geometry) = self.op else {
            return None;
        };
        let incoming = self.incoming.as_ref()?;
        Some((geometry, incoming.from, incoming.to))
    }
    pub fn connected(&self) -> bool {
        self.incoming.is_some()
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
            incoming: None,
            removal: Default::default(),
            op: Operation::Insert(g),
        })
    }
    pub(super) fn group_bounds(
        &self,
        selected: &std::collections::BTreeSet<usize>,
    ) -> Result<Geometry> {
        let mut left = i64::MAX;
        let mut top = i64::MAX;
        let mut right = i64::MIN;
        let mut bottom = i64::MIN;
        if selected.is_empty() {
            return Err("Выберите карточки".into());
        }
        for &i in selected {
            let g = Geometry::from(self.nodes.get(i).ok_or("Карточка недоступна")?);
            left = left.min(i64::from(g.x));
            top = top.min(i64::from(g.y));
            right = right.max(i64::from(g.x) + i64::from(g.width));
            bottom = bottom.max(i64::from(g.y) + i64::from(g.height));
        }
        let limit = "Группа выходит за пределы холста";
        let g = Geometry {
            x: (left - 24).try_into().map_err(|_| limit)?,
            y: (top - 48).try_into().map_err(|_| limit)?,
            width: (right - left + 48).try_into().map_err(|_| limit)?,
            height: (bottom - top + 72).try_into().map_err(|_| limit)?,
        };
        if g.x.unsigned_abs() > 8_000_000
            || g.y.unsigned_abs() > 8_000_000
            || !(1..=1_000_000).contains(&g.width)
            || !(1..=1_000_000).contains(&g.height)
        {
            return Err(limit.into());
        }
        Ok(g)
    }

    pub fn group_selection(
        &self,
        path: &str,
        selected: &std::collections::BTreeSet<usize>,
    ) -> Result<ObjectDraft> {
        let g = self.group_bounds(selected)?;
        let limit = "Группа выходит за пределы холста";
        let mut draft = self.new_card(path, g)?;
        // Canvas membership is spatial. Put the new layer below all enclosed cards.
        let mut enclosed = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| g.contains((*n).into()))
            .map(|(i, _)| i);
        let first = enclosed.next().ok_or("Нет карточек внутри рамки")?;
        let extra = (1 + enclosed.count())
            .checked_sub(selected.len())
            .ok_or(limit)?;
        draft.op = Operation::Wrap(g, first, extra);
        Ok(draft)
    }
    pub fn file_cards(&self, path: &str, g: Geometry, paths: Vec<String>) -> Result<ObjectDraft> {
        if paths.is_empty() || paths.len() > 3000usize.saturating_sub(self.nodes.len()) {
            return Err("Проверьте число карточек. На холсте допускается до 3000".into());
        }
        let mut d = self.new_card(path, g)?;
        // Freeze geometry from the revision used to create the draft. The
        // review worker needs no live board access or existing note contents.
        let existing = self
            .nodes
            .iter()
            .map(|n| {
                (
                    Geometry::from(n),
                    matches!(n.kind, Kind::Group { .. }),
                    n.id.clone(),
                )
            })
            .collect();
        let (min, max) =
            column_limits(g, paths.len()).ok_or("Карточки выходят за границы холста")?;
        let columns = CardPlan::grid_columns(paths.len()).clamp(min, max);
        d.op = Operation::Files(g, paths, existing, columns);
        Ok(d)
    }
    pub fn connected_card(
        &self,
        path: &str,
        geometry: Geometry,
        source: &str,
        from: Side,
        to: Side,
    ) -> Result<ObjectDraft> {
        if self.edges.len() >= 6000 || !self.index.contains_key(source) {
            return Err("Проверьте исходную карточку и количество связей".into());
        }
        let mut draft = self.new_card(path, geometry)?;
        let edge_id = (0..)
            .map(|i| {
                blake3::hash(format!("edge-{}-{i}", draft.id).as_bytes()).to_hex()[..16].to_owned()
            })
            .find(|id| {
                id != &draft.id
                    && !self.index.contains_key(id)
                    && !self.edges.iter().any(|e| &e.id == id)
            })
            .ok_or("Нет свободного ID связи")?;
        draft.incoming = Some(Incoming {
            source: source.into(),
            from,
            to,
            edge_id,
        });
        Ok(draft)
    }
    pub fn remove_selection(
        &self,
        path: &str,
        selection: &std::collections::BTreeSet<usize>,
    ) -> Option<ObjectDraft> {
        let first = &self.nodes.get(*selection.first()?)?.id;
        let mut d = self.remove_object(path, first, false)?;
        for &i in selection {
            d.removal.insert(self.nodes.get(i)?.id.clone());
        }
        Some(d)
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
            incoming: None,
            removal: Default::default(),
            op: Operation::Remove { edge },
        })
    }
}
impl Vault {
    pub fn plan_file_cards(&self, d: &ObjectDraft) -> Result<CardPlan> {
        let Operation::Files(g, paths, existing, columns) = &d.op else {
            return Err("Нет списка файлов".into());
        };
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (cursor, mut expected) = Cursor::parse(&raw, "objects", HashSet::new())?;
        let mut used: HashSet<String> = ["nodes", "edges"]
            .into_iter()
            .flat_map(|k| expected[k].as_array().into_iter().flatten())
            .filter_map(|obj| obj["id"].as_str().map(str::to_owned))
            .collect();
        let columns = *columns as i32;
        let mut batch = Vec::new();
        let mut targets = Vec::with_capacity(paths.len());
        let mut placements = Vec::with_capacity(paths.len());
        for (i, path) in paths.iter().enumerate() {
            if path == &d.path
                || !(self.paths.contains(path)
                    || self.assets.contains(path)
                    || self.canvases.contains(path)
                    || self.bases.contains(path))
            {
                return Err(format!("Нельзя добавить файл на этот холст · {path}"));
            }
            self.canonical_file(path)?;
            let id = (0..)
                .map(|salt| {
                    if i == 0 && salt == 0 {
                        return d.id.clone();
                    }
                    blake3::hash(format!("{}-{i}-{salt}", d.id).as_bytes()).to_hex()[..16]
                        .to_owned()
                })
                .find(|id| used.insert(id.clone()))
                .ok_or("Нет свободного ID")?;
            let x = i64::from(g.x)
                + i64::from(i as i32 % columns) * (i64::from(g.width) + placement::GAP);
            let y = i64::from(g.y)
                + i64::from(i as i32 / columns) * (i64::from(g.height) + placement::GAP);
            if x.abs() > 8_000_000 || y.abs() > 8_000_000 {
                return Err("Карточки выходят за границы холста".into());
            }
            placements.push((
                path.clone(),
                Geometry {
                    x: x as i32,
                    y: y as i32,
                    ..*g
                },
            ));
            targets.push(crate::CanvasMatch::Node(id.clone()));
            batch.push(json!({"id":id,"type":"file","file":path,"x":x,"y":y,"width":g.width,"height":g.height}));
        }
        let token = batch
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(",\n");
        let payload = token.replace(",\n", ",");
        let (end, insert) = if let Some(end) = cursor.nodes_end {
            let nodes = expected["nodes"]
                .as_array_mut()
                .ok_or("Нет массива карточек")?;
            if nodes.len() + batch.len() > 3000 {
                return Err("Слишком много карточек".into());
            }
            let sep = if nodes.is_empty() { "" } else { "," };
            nodes.extend(batch);
            (end, format!("{sep}{payload}"))
        } else {
            let obj = expected.as_object_mut().ok_or("Нет корня холста")?;
            if obj.contains_key("nodes") {
                return Err("Проверьте массив карточек".into());
            }
            let sep = if obj.is_empty() { "" } else { "," };
            obj.insert("nodes".into(), Value::Array(batch));
            (
                cursor.root_end.ok_or("Нет границы холста")?,
                format!("{sep}\"nodes\":[{payload}]"),
            )
        };
        let mut plan = cursor.finish(&d.path, &d.rev, vec![(end..end, insert)], expected, token)?;
        plan.targets = targets;
        let mut summary = ArrangementImpact::default();
        plan.impacts = placements
            .iter()
            .zip(&plan.targets)
            .map(|((_, rect), target)| {
                let crate::CanvasMatch::Node(new_id) = target else {
                    unreachable!("file placements only create nodes")
                };
                let mut impact = PlacementImpact::default();
                for (other, group, id) in existing {
                    if !rect.overlaps(*other) {
                        continue;
                    }
                    if *group && other.contains(*rect) {
                        impact.containing_groups += 1;
                        summary.entries += 1;
                        arrange::sample_pair(&mut summary.entry_examples, new_id, id);
                        continue;
                    }
                    summary.new_overlaps += 1;
                    summary.stationary_overlaps += 1;
                    arrange::sample_pair(&mut summary.overlap_examples, new_id, id);
                    if *group {
                        impact.crossed_groups += 1;
                    } else {
                        impact.overlapping_cards += 1;
                    }
                    if impact.overlap_examples.len() < 3 && id.len() <= 256 {
                        impact.overlap_examples.push(id.clone());
                    }
                }
                impact
            })
            .collect();
        plan.arrangement = Some(Box::new(summary));
        plan.file_columns = columns as usize;
        plan.file_placements = placements;
        Ok(plan)
    }
    pub fn plan_new_card(&self, d: &ObjectDraft, kind: NewCard, input: &str) -> Result<CardPlan> {
        self.plan_new_card_with_fragment(d, kind, input, "")
    }
    pub fn plan_new_card_with_fragment(
        &self,
        d: &ObjectDraft,
        kind: NewCard,
        input: &str,
        part: &str,
    ) -> Result<CardPlan> {
        if kind != NewCard::File && !part.is_empty() {
            return Err("Фрагмент доступен только для файла".into());
        }
        let (g, before) = match d.op {
            Operation::Insert(g) => (g, None),
            Operation::Wrap(g, index, _) if kind == NewCard::Group => (g, Some(index)),
            _ => return Err("Нет новой карточки".into()),
        };
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (cursor, mut expected) = Cursor::parse(&raw, "objects", HashSet::new())?;
        if input.len() > LIMIT || input.contains('\0') {
            return Err("Проверьте содержимое карточки".into());
        }
        let mut node = json!({"id":d.id,"x":g.x,"y":g.y,"width":g.width,"height":g.height});
        let value = if kind == NewCard::File {
            input
        } else {
            input.trim()
        };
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
                self.check_card_file(&d.path, value)?;
                self.check_card_fragment(value, part)?;
                if !part.is_empty() {
                    node["subpath"] = part.into();
                }
                node["type"] = "file".into();
                node["file"] = value.into()
            }
            NewCard::Link => {
                crate::web::address(value)?;
                node["type"] = "link".into();
                node["url"] = value.into()
            }
        }
        let first = before.unwrap_or_else(|| expected["nodes"].as_array().map_or(0, Vec::len));
        let token = node.to_string();
        let (end, insert) = if let Some(end) = cursor.nodes_end {
            let nodes = expected["nodes"]
                .as_array_mut()
                .ok_or("Нет массива карточек")?;
            if nodes.len() >= 3000 || nodes.iter().any(|n| n["id"] == d.id) {
                return Err("Не удалось добавить карточку".into());
            }
            if let Some(i) = before {
                let start = cursor.objects[0].get(i).ok_or("Нет слоя для группы")?.start;
                nodes.insert(i, node);
                (start, format!("{token},"))
            } else {
                let sep = if nodes.is_empty() { "" } else { "," };
                nodes.push(node);
                (end, format!("{sep}{token}"))
            }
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
        let mut edits = vec![(end..end, insert)];
        let mut token = token;
        if let Some(link) = &d.incoming {
            let nodes = expected["nodes"].as_array().ok_or("Нет массива карточек")?;
            if !nodes.iter().any(|n| n["id"] == link.source)
                || nodes.iter().any(|n| n["id"] == link.edge_id)
            {
                return Err("Проверьте исходную карточку и ID связи".into());
            }
            let edge = json!({"id":link.edge_id,"fromNode":link.source,"fromSide":link.from,"toNode":d.id,"toSide":link.to});
            let value = edge.to_string();
            cursor.append_edge(&mut expected, edge, &value, &mut edits)?;
            token.push('\n');
            token.push_str(&value);
        }
        let impact = arrange::insertion_impact(&expected, first, 1)?;
        let mut plan = cursor.finish(&d.path, &d.rev, edits, expected, token)?;
        plan.arrangement = Some(Box::new(impact));
        if kind == NewCard::File {
            plan.file_target(value, part);
        }
        plan.targets.push(crate::CanvasMatch::Node(d.id.clone()));
        if let Some(link) = &d.incoming {
            plan.targets
                .push(crate::CanvasMatch::Edge(link.edge_id.clone()));
        }
        Ok(plan)
    }
    pub(super) fn plan_cut_objects(
        &self,
        draft: &CardDraft,
        removal: HashSet<String>,
        clip: String,
    ) -> Result<CardPlan> {
        let d = ObjectDraft {
            id: draft.id.clone(),
            path: draft.path.clone(),
            rev: draft.rev.clone(),
            incoming: None,
            op: Operation::Remove { edge: false },
            removal,
        };
        let mut plan = self.plan_removal(&d, true)?;
        plan.cut = Some(clip);
        Ok(plan)
    }
    pub fn plan_remove_object(&self, d: &ObjectDraft) -> Result<CardPlan> {
        self.plan_removal(d, false)
    }
    fn plan_removal(&self, d: &ObjectDraft, cut: bool) -> Result<CardPlan> {
        let Operation::Remove { edge } = d.op else {
            return Err("Нет объекта удаления".into());
        };
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (cursor, mut expected) = Cursor::parse(&raw, "objects", HashSet::new())?;
        let mut edits = Vec::new();
        let mut token = String::new();
        let selected_id = |v: &Value| {
            v.as_str()
                .is_some_and(|id| id == d.id || d.removal.contains(id))
        };
        let mut internal = 0usize;
        let mut external = 0usize;
        let mut selected = 0usize;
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
                let direct = (i == 1) == edge && selected_id(&item["id"]);
                selected += usize::from(direct);
                let remove = direct
                    || (!edge
                        && i == 1
                        && (selected_id(&item["fromNode"]) || selected_id(&item["toNode"])));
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
                    if cut && i == 1 {
                        if selected_id(&item["fromNode"]) && selected_id(&item["toNode"]) {
                            internal += 1;
                            token.push_str("В буфер · ");
                        } else {
                            external += 1;
                            token.push_str("Внешняя связь · удалится без копии · ");
                        }
                    }
                    let _ = writeln!(token, "{key}[{j}] · {}", &raw[span.clone()]);
                    edits.push((span, String::new()));
                } else {
                    retained.push(item)
                }
            }
            *items = retained;
        }
        if selected != d.removal.len().max(1) {
            return Err("Объект не найден".into());
        }
        if cut {
            token.insert_str(0,&format!("В буфер · карточек {selected}, внутренних связей {internal}\nУдалится без копии · внешних связей {external}\n"));
        }
        cursor.finish(&d.path, &d.rev, edits, expected, token)
    }
}
