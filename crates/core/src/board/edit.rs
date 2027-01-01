use super::{Board, HashSet, Kind, Read, Result, Vault, err, fs};
use serde_json::Value;
mod replace;
pub use replace::CanvasTextPatch;
mod arrange;
pub use arrange::{Arrangement, ArrangementDraft, ArrangementImpact};
mod background;
mod fields;
use fields::Field;
mod clip_refs;
mod connection;
mod duplicate;
mod fragment;
mod groups;
pub use fragment::{CanvasFragment, CanvasFragmentIndex};
mod objects;
mod style;
mod target;
pub use background::{BackgroundDraft, BackgroundMode};
pub use objects::{NewCard, ObjectDraft};
pub use style::StyleDraft;
pub use target::TargetDraft;
mod history;
pub use connection::Connection;
pub use history::{
    CanvasHistory, CanvasObjectCounts, CanvasRestore, CanvasRestoreSummary, CanvasSnapshot,
    CanvasStep, CanvasTextFormat,
};

const LIMIT: usize = super::CANVAS_LIMIT;

impl Vault {
    pub(crate) fn check_canvas_move(&self, path: &str, raw: &str) -> Result<()> {
        self.decode_board(path, raw.as_bytes())?;
        let (cursor, json) = Cursor::parse(raw, "nodes", HashSet::new())?;
        if let Some(field) = cursor.extra.first() {
            return Err(format!(
                "Проверьте неизвестное поле Canvas · {}",
                field.label
            ));
        }
        let nodes = json["nodes"]
            .as_array()
            .ok_or("Нет списка карточек Canvas")?;
        if nodes.iter().any(|node| {
            !matches!(
                node["type"].as_str(),
                Some("text" | "file" | "link" | "group")
            )
        }) {
            return Err("Неизвестный тип карточки Canvas".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl Geometry {
    pub fn contains(self, other: Self) -> bool {
        let end = |x: i32, w: u32| i64::from(x) + i64::from(w);
        self.x <= other.x
            && self.y <= other.y
            && end(self.x, self.width) >= end(other.x, other.width)
            && end(self.y, self.height) >= end(other.y, other.height)
    }
    pub fn overlaps(self, other: Self) -> bool {
        let axis = |a: i32, w: u32, b: i32, v: u32| {
            let (a, b) = (i64::from(a), i64::from(b));
            a.max(b) < (a + i64::from(w)).min(b + i64::from(v))
        };
        axis(self.x, self.width, other.x, other.width)
            && axis(self.y, self.height, other.y, other.height)
    }

    fn translated(self, dx: i64, dy: i64) -> Option<Self> {
        let shift = |v: i32, d: i64| {
            i32::try_from(i64::from(v) + d)
                .ok()
                .filter(|v| v.unsigned_abs() <= 8_000_000)
        };
        Some(Self {
            x: shift(self.x, dx)?,
            y: shift(self.y, dy)?,
            ..self
        })
    }
}
struct Member {
    index: usize,
    id: String,
    original: Geometry,
}
impl From<&super::Node> for Geometry {
    fn from(n: &super::Node) -> Self {
        Self {
            x: n.x,
            y: n.y,
            width: n.width,
            height: n.height,
        }
    }
}
impl std::fmt::Display for Geometry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "x = {}   y = {}   ·   {} × {}",
            self.x, self.y, self.width, self.height
        )
    }
}
pub type EdgeDraft = CardDraft<()>;
#[derive(Clone)]
struct MentionTarget {
    path: String,
    revision: String,
    address: String,
}

impl MentionTarget {
    fn check(&self, vault: &Vault, source: &str) -> Result<()> {
        let fresh = vault.rescan(&[])?;
        let current = fresh.as_ref().unwrap_or(vault);
        if current.resolve(source, &self.address).as_ref() != Some(&self.path)
            || current.attachment_target(source, &self.address).is_some()
            || current.changed(&self.path, &self.revision)
        {
            return Err(format!(
                "Цель ссылки изменилась · {} · скопируйте правки и обновите упоминания",
                self.path
            ));
        }
        Ok(())
    }

    fn count(&self, text: &str) -> usize {
        crate::defined_links::occurrences(text)
            .filter(|(_, _, raw)| crate::references::address(raw) == self.address)
            .count()
    }
}

pub struct CardDraft<G = Geometry> {
    mention: Option<MentionTarget>,
    members: Vec<Member>,
    group: bool,
    geometry: G,
    path: String,
    rev: String,
    index: usize,
    id: String,
    text: String,
}
#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacementImpact {
    pub overlapping_cards: usize,
    pub crossed_groups: usize,
    pub containing_groups: usize,
    pub overlap_examples: Vec<String>,
}

impl PlacementImpact {
    pub fn has_overlap(&self) -> bool {
        self.overlapping_cards > 0 || self.crossed_groups > 0
    }
}

pub struct CardPlan {
    mention: Option<MentionTarget>,
    extract: Option<Box<extract::NewNote>>,
    inline: Option<Box<extract::InlineNote>>,
    cut: Option<String>,
    clip_refs: clip_refs::References,
    targets: Vec<crate::CanvasMatch>,
    duplicates: std::collections::HashMap<String, String>,
    image: Option<(String, String)>,
    target_file: Option<String>,
    file_columns: usize,
    file_placements: Vec<(String, Geometry)>,
    impacts: Vec<PlacementImpact>,
    arrangement: Option<Box<ArrangementImpact>>,
    fragment: Option<fragment::Fragment>,
    path: String,
    rev: String,
    replacement: String,
    extra: Vec<String>,
    removed_fields: usize,
    copied_fields: usize,
    field_pages: Vec<fields::Page>,
    token: String,
}
mod dependencies;
mod extract;
mod tasks;
pub use tasks::{CardTask, CardTasks};
impl CardPlan {
    fn grid_columns(count: usize) -> usize {
        (count as f64).sqrt().ceil() as usize
    }

    pub fn arrangement_impact(&self) -> Option<&ArrangementImpact> {
        self.arrangement.as_deref()
    }

    pub fn file_impacts(&self) -> &[PlacementImpact] {
        &self.impacts
    }

    pub fn file_columns(&self) -> usize {
        self.file_columns
    }

    pub fn file_column_options(&self) -> Option<(usize, usize, usize)> {
        let count = self.file_placements.len();
        let (_, g) = self.file_placements.first()?;
        let (min, max) = objects::column_limits(*g, count)?;
        Some((min, max, Self::grid_columns(count).clamp(min, max)))
    }

    /// File batch entries in the same order as the new node IDs in selection_targets.
    pub fn file_placements(&self) -> &[(String, Geometry)] {
        &self.file_placements
    }

    pub fn cut_fragment(&self) -> Option<&str> {
        self.cut.as_deref()
    }
    /// Stable IDs for reselecting created cards or an edited connection.
    /// When a card and an edge are created together the card takes priority.
    pub fn selection_targets(&self) -> &[crate::CanvasMatch] {
        &self.targets
    }
    pub fn duplicate_id(&self, id: &str) -> Option<&str> {
        self.duplicates.get(id).map(String::as_str)
    }
    pub fn removed_fields(&self) -> usize {
        self.removed_fields
    }
    pub fn copied_fields(&self) -> usize {
        self.copied_fields
    }
    pub fn preserved_fields(&self) -> usize {
        self.extra.len() - self.removed_fields - self.copied_fields
    }
    pub fn field_pages(&self) -> usize {
        self.field_pages.len()
    }
    /// Index, action, byte offset, fragment of the review line and continuation flag.
    pub fn field_page(
        &self,
        page: usize,
    ) -> impl Iterator<Item = (usize, &'static str, usize, &str, bool)> {
        self.field_pages
            .get(page)
            .into_iter()
            .flatten()
            .map(|(index, range)| {
                let action = if *index < self.removed_fields {
                    "removed"
                } else if *index < self.extra.len() - self.copied_fields {
                    "preserved"
                } else {
                    "copied"
                };
                let line = &self.extra[*index];
                (
                    *index,
                    action,
                    range.start,
                    &line[range.clone()],
                    range.end < line.len(),
                )
            })
    }
    pub fn fields(&self) -> &[String] {
        &self.extra
    }
    pub fn token(&self) -> &str {
        &self.token
    }
}
impl Board {
    pub fn edge_draft(&self, path: &str, id: &str) -> Option<EdgeDraft> {
        let (index, edge) = self.edges.iter().enumerate().find(|(_, e)| e.id == id)?;
        Some(EdgeDraft {
            mention: None,
            group: false,
            geometry: (),
            members: vec![],
            path: path.into(),
            rev: self.revision.clone(),
            index,
            id: id.into(),
            text: edge.label.clone().unwrap_or_default(),
        })
    }
    pub fn card_draft(&self, path: &str, id: &str) -> Option<CardDraft> {
        let index = *self.index.get(id)?;
        let text = match &self.nodes.get(index)?.kind {
            Kind::Text { text } => text.as_str(),
            Kind::Group { label, .. } => label.as_deref().unwrap_or_default(),
            _ => return None,
        };
        let mut draft = self.geometry_draft(path, id)?;
        draft.text = text.to_owned();
        Some(draft)
    }
    pub fn geometry_draft(&self, path: &str, id: &str) -> Option<CardDraft> {
        self.frame_draft(path, id, true)
    }

    /// Moving the top or left border changes the group origin, not its contents.
    pub fn resize_draft(&self, path: &str, id: &str) -> Option<CardDraft> {
        self.frame_draft(path, id, false)
    }

    fn frame_draft(&self, path: &str, id: &str, include_members: bool) -> Option<CardDraft> {
        let index = *self.index.get(id)?;
        let n = self.nodes.get(index)?;
        let geometry = Geometry::from(n);
        let mut members = Vec::new();
        if include_members && matches!(n.kind, Kind::Group { .. }) {
            for (i, node) in self.nodes.iter().enumerate() {
                let original = Geometry::from(node);
                if i != index && geometry.contains(original) {
                    members.push(Member {
                        index: i,
                        id: node.id.clone(),
                        original,
                    })
                }
            }
        }
        Some(CardDraft {
            mention: None,
            group: matches!(n.kind, Kind::Group { .. }),
            geometry,
            members,
            path: path.into(),
            rev: self.revision.clone(),
            index,
            id: id.into(),
            text: String::new(),
        })
    }
}
impl CardDraft {
    pub(crate) fn bind_mention(&mut self, path: &str, revision: &str, address: &str) {
        self.mention = Some(MentionTarget {
            path: path.into(),
            revision: revision.into(),
            address: address.into(),
        });
    }

    pub fn mention_target(&self) -> Option<(&str, &str, &str)> {
        self.mention
            .as_ref()
            .map(|m| (m.path.as_str(), m.revision.as_str(), m.address.as_str()))
    }

    pub fn is_group(&self) -> bool {
        self.group
    }
    /// Clip the translation of the entire selection, never an individual child.
    pub fn moved(&self, dx: i32, dy: i32) -> Geometry {
        let (mut dx, mut dy) = (i64::from(dx), i64::from(dy));
        for g in std::iter::once(self.geometry).chain(self.members.iter().map(|m| m.original)) {
            let clamp =
                |v: i32, d: i64| d.clamp(-8_000_000 - i64::from(v), 8_000_000 - i64::from(v));
            dx = clamp(g.x, dx);
            dy = clamp(g.y, dy);
        }
        self.geometry.translated(dx, dy).unwrap_or(self.geometry)
    }
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }
}
impl<G> CardDraft<G> {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn id(&self) -> &str {
        &self.id
    }
}

// Walk only already validated JSON. serde_json determines scalar boundaries,
// including escaped quotes and Unicode. Preserve raw spans instead of emitting a tree.
struct Cursor<'a> {
    raw: &'a str,
    pos: usize,
    extra: Vec<Field<'a>>,
    collection: &'static str,
    objects: [Vec<std::ops::Range<usize>>; 2],
    copies: std::collections::HashMap<(usize, usize), Vec<(String, String)>>,
    root_end: Option<usize>,
    nodes_end: Option<usize>,
    edges_end: Option<usize>,
    targets: HashSet<usize>,
    ends: std::collections::HashMap<usize, usize>,
    members: Vec<(bool, std::ops::Range<usize>)>,
    color_keys: std::collections::HashMap<usize, usize>,
    spans: std::collections::HashMap<(usize, String), std::ops::Range<usize>>,
    content_key: Option<std::ops::Range<usize>>,
    side_keys: std::collections::HashMap<(usize, String), std::ops::Range<usize>>,
}
#[derive(Clone, Copy)]
enum Scope<'a> {
    Root,
    Array(&'a str),
    Item(&'a str, usize),
    Other,
}
impl Cursor<'_> {
    fn peek(&mut self) -> Result<u8> {
        let rest = self
            .raw
            .get(self.pos..)
            .ok_or("Граница JSON")?
            .trim_start_matches([' ', '\n', '\r', '\t']);
        self.pos = self.raw.len() - rest.len();
        rest.as_bytes()
            .first()
            .copied()
            .ok_or_else(|| "Конец JSON".into())
    }
    fn scalar<T: serde::de::DeserializeOwned>(&mut self) -> Result<T> {
        let mut stream = serde_json::Deserializer::from_str(&self.raw[self.pos..]).into_iter::<T>();
        let value = stream.next().ok_or("Нет значения")?.map_err(err)?;
        self.pos += stream.byte_offset();
        Ok(value)
    }
    fn value(&mut self, scope: Scope<'_>, v: &Value, depth: usize) -> Result<()> {
        if depth > 64 {
            return Err("Слишком глубокий JSON для правки".into());
        }
        match self.peek()? {
            b'{' => {
                self.pos += 1;
                let mut keys = HashSet::new();
                let mut owner_id: Option<std::sync::Arc<str>> = None;
                while self.peek()? != b'}' {
                    let key_start = self.pos;
                    let key = self.scalar::<String>()?;
                    if let Scope::Item("nodes", index) = scope
                        && self.collection == "nodes"
                        && self.targets.contains(&index)
                        && self.targets.len() == 1
                        && matches!(
                            (v["type"].as_str(), key.as_str()),
                            (Some("text"), "text") | (Some("file"), "file")
                        )
                    {
                        self.content_key = Some(key_start..self.pos);
                    }
                    if let Scope::Item("edges", index) = scope
                        && self.collection == "edges"
                        && self.targets.contains(&index)
                        && matches!(key.as_str(), "fromSide" | "toSide")
                    {
                        self.side_keys
                            .insert((index, key.clone()), key_start..self.pos);
                    }
                    if !keys.insert(key.clone()) {
                        return Err(format!("Повтор ключа JSON · {key:?}"));
                    }
                    if self.peek()? != b':' {
                        return Err("Нет разделителя".into());
                    }
                    self.pos += 1;
                    self.peek()?;
                    let start = self.pos;
                    let child = match (scope, key.as_str()) {
                        (Scope::Root, "nodes" | "edges") => Scope::Array(key.as_str()),
                        _ => Scope::Other,
                    };
                    self.value(child, &v[&key], depth + 1)?;
                    let label = match scope {
                        Scope::Root if !matches!(key.as_str(), "nodes" | "edges") => {
                            Some(format!("$[{key:?}]"))
                        }
                        Scope::Item(group, i) => {
                            let k = key.as_str();
                            if group == "nodes"
                                && self.collection == group
                                && self.targets.len() == 1
                                && self.targets.contains(&i)
                                && matches!(v["type"].as_str(), Some("group" | "file"))
                            {
                                self.members.push((
                                    if v["type"] == "file" {
                                        k == "subpath"
                                    } else {
                                        matches!(k, "background" | "backgroundStyle")
                                    },
                                    key_start..self.pos,
                                ));
                            }
                            if self.collection == "replace" && matches!(k, "label" | "text") {
                                let key_index = i * 2 + usize::from(group == "edges");
                                self.spans.insert((key_index, key.clone()), start..self.pos);
                            }
                            if self.collection == "duplicate"
                                && matches!(k, "id" | "x" | "y" | "fromNode" | "toNode")
                            {
                                let key_index = i * 2 + usize::from(group == "edges");
                                self.spans.insert((key_index, key.clone()), start..self.pos);
                            }
                            if group == self.collection
                                && self.targets.contains(&i)
                                && matches!(
                                    k,
                                    "color"
                                        | "type"
                                        | "background"
                                        | "backgroundStyle"
                                        | "url"
                                        | "file"
                                        | "subpath"
                                        | "fromEnd"
                                        | "toEnd"
                                        | "fromNode"
                                        | "toNode"
                                        | "fromSide"
                                        | "toSide"
                                        | "label"
                                        | "text"
                                        | "x"
                                        | "y"
                                        | "width"
                                        | "height"
                                )
                            {
                                if k == "color" {
                                    self.color_keys.insert(i, key_start);
                                }
                                self.spans.insert((i, key.clone()), start..self.pos);
                            }
                            let known = if group == "edges" {
                                matches!(
                                    k,
                                    "id" | "fromNode"
                                        | "fromSide"
                                        | "fromEnd"
                                        | "toNode"
                                        | "toSide"
                                        | "toEnd"
                                        | "color"
                                        | "label"
                                )
                            } else {
                                matches!(
                                    k,
                                    "id" | "type" | "x" | "y" | "width" | "height" | "color"
                                ) || matches!(
                                    (v["type"].as_str(), k),
                                    (Some("text"), "text")
                                        | (Some("link"), "url")
                                        | (Some("file"), "file" | "subpath")
                                        | (
                                            Some("group"),
                                            "label" | "background" | "backgroundStyle"
                                        )
                                )
                            };
                            (!known).then(|| format!("{group}[{i}][{key:?}]"))
                        }
                        _ => None,
                    };
                    if let Some(label) = label {
                        if self.extra.len() >= 1024 {
                            return Err("Слишком много дополнительных полей для проверки".into());
                        }
                        let owner = if let Scope::Item(group, i) = scope {
                            if owner_id.is_none() {
                                owner_id =
                                    Some(v["id"].as_str().ok_or("Не найден ID объекта")?.into());
                            }
                            Some((usize::from(group == "edges"), i))
                        } else {
                            None
                        };
                        self.extra.push(Field {
                            label,
                            owner,
                            id: owner_id.clone(),
                            key,
                            member: &self.raw[key_start..self.pos],
                        });
                    }
                    if self.peek()? == b',' {
                        self.pos += 1
                    }
                }
                if matches!(scope, Scope::Root) {
                    self.root_end = Some(self.raw[..self.pos].trim_end().len())
                }
                if let Scope::Item(group, i) = scope
                    && group == self.collection
                    && self.targets.contains(&i)
                {
                    self.ends.insert(i, self.raw[..self.pos].trim_end().len());
                }
                self.pos += 1
            }
            b'[' => {
                self.pos += 1;
                let mut i = 0;
                while self.peek()? != b']' {
                    let child = if let Scope::Array(group) = scope {
                        Scope::Item(group, i)
                    } else {
                        Scope::Other
                    };
                    let start = self.pos;
                    self.value(child, &v[i], depth + 1)?;
                    if matches!(self.collection, "history" | "objects" | "duplicate")
                        && let Scope::Array(group) = scope
                    {
                        self.objects[usize::from(group == "edges")].push(start..self.pos)
                    }
                    i += 1;
                    if self.peek()? == b',' {
                        self.pos += 1
                    }
                }
                if matches!(scope, Scope::Array("nodes")) {
                    self.nodes_end = Some(self.raw[..self.pos].trim_end().len())
                }
                if matches!(scope, Scope::Array("edges")) {
                    self.edges_end = Some(self.raw[..self.pos].trim_end().len())
                }
                self.pos += 1
            }
            _ => {
                self.scalar::<serde::de::IgnoredAny>()?;
            }
        }
        Ok(())
    }
}
impl Vault {
    pub fn plan_edge_label(&self, draft: &EdgeDraft, name: &str) -> Result<CardPlan> {
        let label = name.trim();
        if label == draft.text || label.chars().count() > 256 || name.chars().any(char::is_control)
        {
            return Err("Введите новую подпись в одну строку до 256 символов".into());
        }
        self.plan_card_patch(
            draft,
            "edges",
            vec![("label", draft.text.clone().into(), label.into())],
            serde_json::to_string(label).map_err(err)?,
        )
    }
    pub fn plan_card_text(&self, draft: &CardDraft, text: &str) -> Result<CardPlan> {
        if !self.is_board(&draft.path) || text.len() > LIMIT || text.contains('\0') {
            return Err("Неподдерживаемая правка карточки".into());
        }
        if draft.is_group() {
            let name = text.trim();
            if name.is_empty()
                || name.chars().count() > 256
                || text.chars().any(char::is_control)
                || name == draft.text
            {
                return Err("Введите новое название группы в одну строку до 256 символов".into());
            }
            return self.plan_card_patch(
                draft,
                "nodes",
                vec![("label", draft.text.clone().into(), name.into())],
                serde_json::to_string(name).map_err(err)?,
            );
        }
        let old = draft.text.replace("\r\n", "\n");
        if old.contains('\r')
            || (draft.text.contains("\r\n")
                && draft.text.matches("\r\n").count() != draft.text.matches('\n').count())
        {
            return Err("Неоднородные окончания строк карточки".into());
        }
        let mut text = text.replace("\r\n", "\n");
        if text.contains('\r') || old == text {
            return Err("Требуется новый текст с едиными окончаниями строк".into());
        }
        if draft.text.contains("\r\n") {
            text = text.replace('\n', "\r\n")
        }
        if let Some(target) = &draft.mention {
            if target.count(&text) <= target.count(&draft.text) {
                return Err("Новая ссылка отсутствует или изменён её адрес. Для другой правки откройте карточку отдельно".into());
            }
            target.check(self, &draft.path)?;
        }
        let token = serde_json::to_string(&text).map_err(err)?;
        let mut plan = self.plan_card_patch(
            draft,
            "nodes",
            vec![(
                "text",
                Value::String(draft.text.clone()),
                Value::String(text),
            )],
            token,
        )?;
        plan.mention = draft.mention.clone();
        Ok(plan)
    }
    pub fn plan_card_geometry(&self, draft: &CardDraft, next: Geometry) -> Result<CardPlan> {
        if next.x.unsigned_abs() > 8_000_000
            || next.y.unsigned_abs() > 8_000_000
            || !(1..=1_000_000).contains(&next.width)
            || !(1..=1_000_000).contains(&next.height)
        {
            return Err("Координаты или размер выходят за пределы холста".into());
        }
        let old = draft.geometry;
        let changes = vec![
            ("x", Value::from(old.x), Value::from(next.x)),
            ("y", old.y.into(), next.y.into()),
            ("width", old.width.into(), next.width.into()),
            ("height", old.height.into(), next.height.into()),
        ];
        self.plan_card_patch(draft, "nodes", changes, next.to_string())
    }
    fn plan_card_patch<G>(
        &self,
        draft: &CardDraft<G>,
        collection: &'static str,
        changes: Vec<(&str, Value, Value)>,
        mut token: String,
    ) -> Result<CardPlan> {
        let raw = self.read_canvas_revision(&draft.path, &draft.rev)?;
        let targets = std::iter::once(draft.index)
            .chain(draft.members.iter().map(|m| m.index))
            .collect();
        let (mut cursor, mut expected) = Cursor::parse(&raw, collection, targets)?;
        let original = changes
            .iter()
            .any(|(key, _, _)| matches!(*key, "x" | "y" | "width" | "height"))
            .then(|| arrange::geometry_snapshot(&expected))
            .transpose()?;
        let node = expected[collection]
            .get_mut(draft.index)
            .ok_or("Нет карточки")?;
        if node["id"] != draft.id {
            return Err("Объект холста изменился".into());
        }
        let mut edits = Vec::new();
        let mut delta = (0i64, 0i64);
        for (key, before, after) in changes {
            if key == "label" {
                if collection == "nodes" && node["type"] != "group" {
                    return Err("Нет группы".into());
                }
                if node.get(key).is_none() && before == "" {
                    let end = *cursor.ends.get(&draft.index).ok_or("Нет границы объекта")?;
                    edits.push((
                        end..end,
                        format!(",\"label\":{}", serde_json::to_string(&after).map_err(err)?),
                    ));
                    node[key] = after;
                    continue;
                }
            }
            if node[key] != before || (key == "text" && node["type"] != "text") {
                return Err("Объект холста изменился".into());
            }
            if before != after {
                if matches!(key, "x" | "y") {
                    let shift = after.as_i64().ok_or("Нет координаты")?
                        - before.as_i64().ok_or("Нет координаты")?;
                    if key == "x" {
                        delta.0 = shift
                    } else {
                        delta.1 = shift
                    }
                }
                let span = cursor
                    .spans
                    .remove(&(draft.index, key.into()))
                    .ok_or("Нет поля карточки")?;
                edits.push((span, serde_json::to_string(&after).map_err(err)?));
                node[key] = after;
            }
        }
        if delta != (0, 0) && !draft.members.is_empty() {
            use std::fmt::Write;
            let _ = write!(
                token,
                "\nДополнительно перемещаются · {}",
                draft.members.len()
            );
            for member in &draft.members {
                let old = member.original;
                let next = old
                    .translated(delta.0, delta.1)
                    .ok_or("Узел группы выходит за границы холста")?;
                cursor.move_member(member, next, &mut expected, &mut edits, &mut token)?;
            }
        }
        let impact = original
            .as_deref()
            .map(|before| arrange::arrangement_impact(before, &expected))
            .transpose()?;
        let mut plan = cursor.finish(&draft.path, &draft.rev, edits, expected, token)?;
        plan.arrangement = impact.map(Box::new);
        Ok(plan)
    }
    fn read_canvas_revision(&self, path: &str, rev: &str) -> Result<String> {
        if !self.is_board(path) {
            return Err("Нет холста".into());
        }
        let bytes = self.structured_bytes(path, LIMIT as u64, "Конфликт · перечитайте холст")?;
        let raw = String::from_utf8(bytes).map_err(err)?;
        if self.revision(path, raw.as_bytes()) != rev {
            return Err("Конфликт · перечитайте холст".into());
        }
        Ok(raw)
    }
}
impl<'a> Cursor<'a> {
    fn parse(
        raw: &'a str,
        collection: &'static str,
        targets: HashSet<usize>,
    ) -> Result<(Self, Value)> {
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let expected: Value = serde_json::from_str(source).map_err(err)?;
        let mut cursor = Cursor {
            raw,
            pos: raw.len() - source.len(),
            collection,
            targets,
            objects: Default::default(),
            copies: Default::default(),
            root_end: None,
            nodes_end: None,
            edges_end: None,
            members: vec![],
            color_keys: Default::default(),
            spans: Default::default(),
            content_key: None,
            side_keys: Default::default(),
            ends: Default::default(),
            extra: Vec::new(),
        };
        cursor.value(Scope::Root, &expected, 0)?;
        Ok((cursor, expected))
    }
    fn finish(
        self,
        path: &str,
        rev: &str,
        mut edits: Vec<(std::ops::Range<usize>, String)>,
        expected: Value,
        token: String,
    ) -> Result<CardPlan> {
        if edits.is_empty() {
            return Err("Нет изменений".into());
        }
        let removed = self.removed_owners(&edits);
        let raw = self.raw;
        // Splice in source order so a large group only copies untouched bytes once.
        edits.sort_unstable_by_key(|(span, _)| span.start);
        let mut replacement = String::with_capacity(raw.len());
        let mut offset = 0;
        for (span, value) in edits {
            replacement.push_str(raw.get(offset..span.start).ok_or("Пересечение правок")?);
            replacement.push_str(&value);
            offset = span.end;
        }
        replacement.push_str(&raw[offset..]);
        let raw = replacement;
        if raw.len() > LIMIT {
            return Err("Холст больше 8 МиБ".into());
        }
        let (after, actual) = Cursor::parse(&raw, "verify", HashSet::new())?;
        if actual != expected {
            return Err("Нельзя записать правку холста".into());
        }
        let (extra, removed_fields, copied_fields) = self.check_fields(&after, &removed)?;
        Ok(CardPlan {
            mention: None,
            extract: None,
            inline: None,
            cut: None,
            clip_refs: Default::default(),
            targets: vec![],
            duplicates: Default::default(),
            image: None,
            target_file: None,
            file_columns: 0,
            file_placements: Vec::new(),
            impacts: Vec::new(),
            arrangement: None,
            fragment: None,
            path: path.into(),
            rev: rev.into(),
            replacement: raw,
            field_pages: fields::pages(&extra),
            extra,
            removed_fields,
            copied_fields,
            token,
        })
    }
}
impl Vault {
    pub fn apply_card_text(&self, plan: &CardPlan, reviewed: bool) -> Result<()> {
        self.apply_card(plan, reviewed)
    }
    pub fn apply_card(&self, plan: &CardPlan, reviewed: bool) -> Result<()> {
        self.apply_card_with_undo(plan, reviewed).map(drop)
    }
    pub fn apply_card_with_undo(
        &self,
        plan: &CardPlan,
        reviewed: bool,
    ) -> Result<Option<CanvasStep>> {
        if !reviewed {
            return Err("Проверьте изменения и дополнительные поля JSON".into());
        }
        if plan.extract.is_some() {
            return Err("Создание заметки требует отдельного подтверждения".into());
        }
        let _references = plan.clip_refs.hold(self)?;
        let _inline = plan.check_inline_source(self)?;
        // Files can disappear or be redirected while the review is open.
        // Validate the entire batch before history or Canvas writes begin.
        let mut held = std::collections::BTreeMap::new();
        for file in plan
            .file_placements
            .iter()
            .map(|(file, _)| file)
            .chain(plan.target_file.iter())
            .chain(plan.image.iter().map(|(path, _)| path))
        {
            if !held.contains_key(file) {
                let input = self
                    .check_card_file(&plan.path, file)
                    .and_then(|_| self.pin_canvas_input(file))
                    .map_err(|e| format!("Проверьте файл карточки · {file} · {e}"))?;
                held.insert(file, input);
            }
        }
        if let Some(file) = &plan.target_file {
            plan.check_fragment_snapshot(self, file)?;
        }
        if let Some((path, revision)) = &plan.image
            && self.image_snapshot(path)?.0 != *revision
        {
            return Err("Изображение изменилось. Проверьте фон заново".into());
        }
        self.write_canvas_step_checked(
            &plan.path,
            &plan.rev,
            &plan.replacement,
            None,
            plan.mention.as_ref(),
        )
    }
}

impl Cursor<'_> {
    fn remove_members(&self, edits: &mut Vec<(std::ops::Range<usize>, String)>) -> Result<()> {
        let mut retained = false;
        for (i, (remove, span)) in self.members.iter().enumerate() {
            // Keep one separator before every retained member except the first.
            if i > 0 && (*remove || !retained) {
                let start = self.members[i - 1].1.end;
                let comma = start
                    + self.raw[start..span.start]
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
        Ok(())
    }
}

#[test]
fn canvas_write_failures_and_snapshot_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = "A.canvas";
    let raw = r#"{"nodes":[{"type":"text","id":"a","text":"old","x":0,"y":0,"width":200,"height":120,"custom":42}]}"#;
    let file = dir.path().join(path);
    fs::write(&file, raw).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let draft = v.board(path).unwrap().card_draft(path, "a").unwrap();
    let plan = v.plan_card_text(&draft, "new").unwrap();
    let history = v
        .state_dir("canvas-history", &v.checked_entry(path).unwrap())
        .unwrap();
    for (limit, sync) in [
        (1, None),
        (raw.len() + 1, None),
        (usize::MAX, Some(0)),
        (usize::MAX, Some(1)),
    ] {
        crate::WRITE_LIMIT.set(limit);
        crate::FAIL_SYNC.set(sync);
        let result = v.apply_card_text(&plan, true);
        crate::WRITE_LIMIT.set(usize::MAX);
        crate::FAIL_SYNC.set(None);
        assert!(result.is_err());
        assert_eq!(fs::read(&file).unwrap(), raw.as_bytes());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    v.apply_card_text(&plan, true).unwrap();
    let copies = fs::read_dir(history)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|s| s == "canvas"))
        .collect::<Vec<_>>();
    assert_eq!(copies.len(), 1);
    assert_eq!(fs::read(&copies[0]).unwrap(), raw.as_bytes());
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        raw.replace("old", "new")
    );
    assert!(v.save(path, "", "bad").is_err());
}

impl Cursor<'_> {
    fn move_member(
        &mut self,
        member: &Member,
        next: Geometry,
        expected: &mut Value,
        edits: &mut Vec<(std::ops::Range<usize>, String)>,
        token: &mut String,
    ) -> Result<()> {
        use std::fmt::Write;
        let node = expected["nodes"]
            .get_mut(member.index)
            .ok_or("Нет узла группы")?;
        let old = member.original;
        if node["id"] != member.id || node["width"] != old.width || node["height"] != old.height {
            return Err("Состав группы изменился".into());
        }
        if old.width != next.width || old.height != next.height {
            if !(1..=1_000_000).contains(&next.width) || !(1..=1_000_000).contains(&next.height) {
                return Err("Размер выходит за границы холста".into());
            }
            let _ = write!(token, "\n{:?} · {old} → {next}", member.id);
        } else {
            let _ = write!(
                token,
                "\n{:?} · ({}, {}) → ({}, {})",
                member.id, old.x, old.y, next.x, next.y
            );
        }
        for (key, before, after) in [
            ("x", i64::from(old.x), i64::from(next.x)),
            ("y", i64::from(old.y), i64::from(next.y)),
            ("width", i64::from(old.width), i64::from(next.width)),
            ("height", i64::from(old.height), i64::from(next.height)),
        ] {
            if node[key] != before {
                return Err("Узел группы изменился".into());
            }
            if before != after {
                let span = self
                    .spans
                    .remove(&(member.index, key.into()))
                    .ok_or("Нет координаты узла")?;
                edits.push((span, after.to_string()));
                node[key] = after.into();
            }
        }
        Ok(())
    }
}
