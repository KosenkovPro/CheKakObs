use super::*;
use std::collections::{BTreeSet, HashMap};

struct Clip<'a> {
    cursor: Cursor<'a>,
    values: Value,
    center: (i64, i64),
    references: clip_refs::References,
}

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
        let mut included = self.group_contents(selected)?;
        included.extend(selected.iter().copied());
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
    pub fn canvas_clip(&self, d: &CardDraft) -> Result<String> {
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (cursor, source) = Cursor::parse(&raw, "objects", HashSet::new())?;
        let mut ids = HashSet::new();
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for (i, r) in cursor.objects[0].iter().enumerate() {
            if d.contains_node(i) {
                ids.insert(source["nodes"][i]["id"].as_str().ok_or("Нет ID карточки")?);
                nodes.push(&raw[r.clone()]);
            }
        }
        if ids.len() != d.count() {
            return Err("Изменился состав выделения".into());
        }
        for (i, r) in cursor.objects[1].iter().enumerate() {
            let edge = &source["edges"][i];
            if ["fromNode", "toNode"]
                .iter()
                .all(|&key| edge[key].as_str().is_some_and(|id| ids.contains(id)))
            {
                edges.push(&raw[r.clone()]);
            }
        }
        Ok(format!(
            r#"{{"nodes":[{}],"edges":[{}]}}"#,
            nodes.join(","),
            edges.join(",")
        ))
    }

    pub fn plan_canvas_paste(
        &self,
        path: &str,
        rev: &str,
        clip: &str,
        x: i32,
        y: i32,
    ) -> Result<CardPlan> {
        let Clip {
            cursor,
            values,
            center: (cx, cy),
            references,
        } = self.checked_clip(path, clip, false)?;
        let mut plan = self.plan_copies(
            path,
            rev,
            (i64::from(x) - cx, i64::from(y) - cy),
            None,
            Some((cursor, values)),
        )?;
        plan.clip_refs = references.seal();
        Ok(plan)
    }

    fn checked_clip<'a>(&self, path: &str, clip: &'a str, cutting: bool) -> Result<Clip<'a>> {
        if clip.len() > LIMIT {
            return Err("Холст больше 8 МиБ".into());
        }
        let board = self.decode_board("Вставка", clip.as_bytes())?;
        if board.nodes.is_empty() || board.nodes.len() > 3000 || board.edges.len() > 6000 {
            return Err("Проверьте число карточек и связей".into());
        }
        let (source, values) = Cursor::parse(clip, "duplicate", HashSet::new())?;
        if source.objects[0].len() != board.nodes.len()
            || source.objects[1].len() != board.edges.len()
        {
            return Err("Проверьте массивы nodes и edges".into());
        }
        if source.extra.iter().any(|f| f.owner.is_none()) {
            return Err("Неизвестные поля в корне вставляемого холста".into());
        }
        let mut references = clip_refs::References::default();
        let mut left = i64::MAX;
        let mut top = i64::MAX;
        let mut right = i64::MIN;
        let mut bottom = i64::MIN;
        for node in &board.nodes {
            if node.width > 1_000_000 || node.height > 1_000_000 {
                return Err("Слишком большая карточка".into());
            }
            left = left.min(i64::from(node.x));
            top = top.min(i64::from(node.y));
            right = right.max(i64::from(node.x) + i64::from(node.width));
            bottom = bottom.max(i64::from(node.y) + i64::from(node.height));
            match &node.kind {
                Kind::File { file, .. } => {
                    if file == path
                        || !(self.paths.contains(file)
                            || self.assets.contains(file)
                            || self.bases.contains(file)
                            || self.canvases.contains(file))
                    {
                        return Err("Проверьте путь к файлу карточки".into());
                    }
                    references.remember(self, file)?;
                }
                Kind::Group {
                    background: Some(file),
                    ..
                } => {
                    if node.image_path().is_none() || !self.assets.contains(file) {
                        return Err("Проверьте фоновое изображение".into());
                    }
                    references.remember(self, file)?;
                }
                Kind::Link { url } => {
                    crate::web::address(url)?;
                }
                _ => {}
            }
        }
        let center = ((left + right).div_euclid(2), (top + bottom).div_euclid(2));
        if cutting
            && board
                .nodes
                .iter()
                .any(|n| Geometry::from(n).translated(-center.0, -center.1).is_none())
        {
            return Err("Карточки не помещаются на холсте при вставке".into());
        }
        Ok(Clip {
            cursor: source,
            values,
            center,
            references,
        })
    }

    pub fn plan_cut(&self, d: &CardDraft) -> Result<CardPlan> {
        let clip = self.canvas_clip(d)?;
        let Clip {
            values, references, ..
        } = self.checked_clip(&d.path, &clip, true)?;
        let ids = values["nodes"]
            .as_array()
            .ok_or("Нет карточек")?
            .iter()
            .map(|n| n["id"].as_str().map(str::to_owned).ok_or("Нет ID карточки"))
            .collect::<std::result::Result<HashSet<_>, _>>()?;
        if !ids.contains(&d.id)
            || ids.len() != d.count()
            || d.members.iter().any(|m| !ids.contains(&m.id))
        {
            return Err("Изменился состав выделения".into());
        }
        let mut plan = self.plan_cut_objects(d, ids, clip)?;
        plan.clip_refs = references.seal();
        Ok(plan)
    }

    pub fn plan_duplicate(&self, d: &CardDraft, next: Geometry) -> Result<CardPlan> {
        let dx = i64::from(next.x) - i64::from(d.geometry.x);
        let dy = i64::from(next.y) - i64::from(d.geometry.y);
        if dx == 0 && dy == 0 || d.geometry.translated(dx, dy) != Some(next) {
            return Err("Переместите копию в пределах холста".into());
        }
        self.plan_copies(&d.path, &d.rev, (dx, dy), Some(d), None)
    }
    fn plan_copies(
        &self,
        path: &str,
        rev: &str,
        (dx, dy): (i64, i64),
        selection: Option<&CardDraft>,
        external: Option<(Cursor<'_>, Value)>,
    ) -> Result<CardPlan> {
        let raw = self.read_canvas_revision(path, rev)?;
        let (mut cursor, mut expected) = Cursor::parse(&raw, "duplicate", HashSet::new())?;
        if !expected.is_object()
            || ["nodes", "edges"]
                .into_iter()
                .any(|key| expected.get(key).is_some_and(|v| !v.is_array()))
        {
            return Err("Проверьте структуру целевого холста".into());
        }
        let mut used: HashSet<String> = ["nodes", "edges"]
            .into_iter()
            .flat_map(|k| expected[k].as_array().into_iter().flatten())
            .filter_map(|v| v["id"].as_str().map(str::to_owned))
            .collect();
        if let Some((_, source)) = &external {
            for key in ["nodes", "edges"] {
                for item in source[key].as_array().into_iter().flatten() {
                    used.insert(item["id"].as_str().ok_or("Нет ID объекта")?.to_owned());
                }
            }
        }
        let mut fresh = |group: usize, index: usize| {
            (0..)
                .map(|salt| {
                    blake3::hash(format!("copy-{rev}-{group}-{index}-{salt}").as_bytes()).to_hex()
                        [..16]
                        .to_owned()
                })
                .find(|id| used.insert(id.clone()))
                .ok_or("Нет свободного ID")
        };
        let first = expected["nodes"].as_array().map_or(0, Vec::len);
        let mut mapped = HashMap::<String, String>::new();
        let mut edits = Vec::new();
        let mut report = String::new();
        let mut missing = Vec::new();
        let mut targets = Vec::new();
        let mut copies = HashMap::new();
        for (group, key) in ["nodes", "edges"].into_iter().enumerate() {
            let (source, values) = external
                .as_ref()
                .map(|(c, v)| (c, v))
                .unwrap_or((&cursor, &expected));
            let Some(items) = values[key].as_array() else {
                continue;
            };
            let count = expected[key].as_array().map_or(0, Vec::len);
            let mut additions = Vec::new();
            let mut insert = String::new();
            for (index, src) in items.iter().enumerate() {
                let mut changes = Vec::new();
                if group == 0 {
                    if selection.is_some_and(|d| !d.contains_node(index)) {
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
                let destination = count + additions.len();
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
                if group == 0 && external.is_some() {
                    targets.push(crate::CanvasMatch::Node(id.clone()));
                }
                changes.push(("id", Value::String(id)));
                let span = source.objects[group]
                    .get(index)
                    .ok_or("Нет границ объекта")?
                    .clone();
                let mut copy = src.clone();
                let mut patches = Vec::new();
                for (field, value) in changes {
                    let range = source
                        .spans
                        .get(&(index * 2 + group, field.to_owned()))
                        .ok_or("Нет границ поля")?;
                    patches.push((range, value.to_string()));
                    copy[field] = value;
                }
                patches.sort_unstable_by_key(|(r, _)| r.start);
                let mut pos = span.start;
                if destination > 0 {
                    insert.push(',');
                }
                let start = insert.len();
                for (r, value) in patches {
                    insert.push_str(source.raw.get(pos..r.start).ok_or("Пересечение полей")?);
                    insert.push_str(&value);
                    pos = r.end;
                }
                insert.push_str(source.raw.get(pos..span.end).ok_or("Граница копии")?);
                report.push_str(&insert[start..]);
                report.push('\n');
                additions.push(copy);
                let fields = source
                    .extra
                    .iter()
                    .filter(|f| f.owner == Some((group, index)))
                    .map(|f| (f.key.clone(), f.member.to_owned()))
                    .collect();
                copies.insert((group, destination), fields);
            }
            if group == 0 && mapped.len() != selection.map_or(items.len(), CardDraft::count) {
                return Err("Изменился состав выделения".into());
            }
            if !additions.is_empty() {
                if let Some(end) = if group == 0 {
                    cursor.nodes_end
                } else {
                    cursor.edges_end
                } {
                    edits.push((end..end, insert));
                    expected[key]
                        .as_array_mut()
                        .ok_or("Нет массива")?
                        .extend(additions);
                } else {
                    missing.push(format!(r#""{key}":[{insert}]"#));
                    expected[key] = Value::Array(additions);
                }
            }
        }
        if !missing.is_empty() {
            let end = cursor.root_end.ok_or("Нет границ холста")?;
            let sep = if raw[..end].ends_with('{') { "" } else { "," };
            edits.push((end..end, format!("{sep}{}", missing.join(","))));
        }
        cursor.copies = copies;
        let impact = arrange::insertion_impact(&expected, first, mapped.len())?;
        let mut plan = cursor.finish(path, rev, edits, expected, report)?;
        plan.arrangement = Some(Box::new(impact));
        plan.duplicates = mapped;
        plan.targets = targets;
        Ok(plan)
    }
}
