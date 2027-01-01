//! Read-only PDF and Bases objects below the source line in a Canvas card.
use super::*;
use crate::bases::compact::{EmptyLanes, Grid};
use std::sync::Weak;
use vault::{
    bases::{Embed, Presentation, RowWatch},
    board::CardObject,
};

mod cells;
mod views;
const LABEL_LIMIT: usize = 128;
const LIMIT: usize = 4;
const ROWS: usize = 5;
const COLS: usize = 4;

#[derive(Default)]
pub(super) struct Tiles {
    source: Weak<Vault>,
    generation: Arc<()>,
    wanted: Vec<CardObject>,
    values: Vec<vault::Result<Arc<Sample>>>,
    busy: bool,
    switch_error: Option<(u64, String)>,
    choices: Vec<views::Choice>,
    writes: Arc<vault::bases::RowWrites>,
    updated: Option<std::time::Instant>,
}

#[derive(Clone)]
pub(super) struct SavedViews {
    source: Weak<Vault>,
    choices: Vec<views::Choice>,
}

impl Tiles {
    pub(super) fn save_views(&self) -> Option<SavedViews> {
        (!self.choices.is_empty()).then(|| SavedViews {
            source: self.source.clone(),
            choices: self.choices.clone(),
        })
    }

    pub(super) fn restore_views(&mut self, saved: Option<SavedViews>) {
        if let Some(SavedViews { source, choices }) = saved {
            // Row watches, request identities and rendered contents are local
            // to a single live view. A restored selection must reload them.
            *self = Self {
                source,
                choices,
                ..Default::default()
            };
        }
    }
}

struct Sample {
    id: u64,
    paths: Vec<String>,
    widths: Vec<f32>,
    covers: Vec<Option<vault::bases::Cover>>,
    images: std::sync::Mutex<Arc<Vec<String>>>,
    empty_lanes: EmptyLanes,
    group_label: Option<String>,
    groups: Vec<Option<(String, usize)>>,
    summaries: std::collections::BTreeMap<usize, Vec<String>>,
    data: Arc<Dataset>,
    offset: Offset,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    cells: Vec<Vec<cells::Cell>>,
    total: usize,
    columns: usize,
    skipped: usize,
}

// A page is a projection of one query, including volatile formulas and sorting.
struct Dataset {
    table: Result<Arc<vault::bases::Table>, vault::bases::ViewIssue>,
    path: String,
    inline: bool,
    revision: String,
    watch: Arc<RowWatch>,
    name: String,
    index: Option<usize>,
    views: Vec<(String, bool)>,
    kind: Option<String>,
}

impl std::ops::Deref for Sample {
    type Target = Dataset;
    fn deref(&self) -> &Dataset {
        &self.data
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Offset {
    row: usize,
    column: usize,
}

impl Offset {
    fn valid(self, rows: usize, columns: usize) -> bool {
        self.row.is_multiple_of(ROWS)
            && self.column.is_multiple_of(COLS)
            && self.row < rows.max(1)
            && self.column < columns.max(1)
    }
}

fn compact(s: &str) -> String {
    let mut chars = s.chars();
    let mut text = chars
        .by_ref()
        .take(LABEL_LIMIT)
        .collect::<String>()
        .replace(['\r', '\n', '\t'], " ");
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

impl Sample {
    fn changed(&self, v: &Vault) -> bool {
        if !self.inline {
            v.base_changed(&self.path, &self.revision)
        } else if v.is_board(&self.path) {
            !v.board_revision_matches(&self.path, &self.revision)
        } else {
            v.changed(&self.path, &self.revision)
        }
    }

    fn reload(
        v: &Vault,
        object: &CardObject,
        selection: Option<&views::Choice>,
        cancelled: impl Fn() -> bool,
    ) -> vault::Result<Arc<Self>> {
        if let Some(choice) = selection
            && &choice.object == object
        {
            let selected = Self::load(
                v,
                object,
                Some((choice.index, &choice.path, &choice.revision)),
                choice.offset,
                &cancelled,
            );
            if selected.as_ref().is_ok_and(|s| choice.matches(s)) {
                return selected;
            }
        }
        Self::load(v, object, None, Offset::default(), cancelled)
    }

    fn load(
        v: &Vault,
        object: &CardObject,
        selected: Option<(usize, &str, &str)>,
        offset: Offset,
        cancelled: impl Fn() -> bool,
    ) -> vault::Result<Arc<Self>> {
        let def = object.base_definition().ok_or("Missing base definition")?;
        use vault::bases::EmbedPreview;
        let preview = match selected {
            Some((index, path, revision)) if matches!(def, Embed::File { .. }) => {
                def.preview_choice(v, path, revision, index, &cancelled)?
            }
            _ => def.preview(v, selected.map(|(i, ..)| i), &cancelled)?,
        };
        let (file, index, doc) = match preview {
            EmbedPreview::Loaded(file, index, doc) => (file, index, *doc),
            EmbedPreview::Unresolved {
                path,
                revision,
                requested,
                issue,
                views,
            } => {
                if cancelled() || !matches!(object, CardObject::Base(_)) {
                    return Err("Источник базы изменился".into());
                }
                let data = Dataset {
                    table: Err(issue),
                    path,
                    revision,
                    inline: false,
                    watch: Default::default(),
                    name: compact(&requested),
                    index: None,
                    views: views
                        .into_iter()
                        .map(|view| {
                            (
                                compact(view.name.as_deref().unwrap_or("—")),
                                view.issue.is_none(),
                            )
                        })
                        .collect(),
                    kind: None,
                };
                return Ok(Self::project(Arc::new(data), Offset::default()));
            }
        };
        let (path, revision, inline) = match (file, object) {
            (Some(path), CardObject::Base(_)) => (
                path,
                doc.file_revision()
                    .ok_or("Missing base revision")?
                    .to_owned(),
                false,
            ),
            (
                None,
                CardObject::InlineBase {
                    definition: Embed::Block { from, .. },
                    revision,
                },
            ) => (from.clone(), revision.clone(), true),
            _ => return Err("Missing base source".into()),
        };
        let name = doc.views.get(index).ok_or("Missing base view")?.clone();
        let views = doc
            .views
            .iter()
            .enumerate()
            .map(|(i, name)| (compact(name), doc.view_issue(i).is_none()))
            .collect();
        let kind = doc.view_kind(index).map(compact);
        let issue = doc.view_issue(index).cloned();
        // Keep the catalog for an incompatible initial view. A failed
        // explicit switch must leave the previous projection in place.
        let table = match (doc.table, issue) {
            (Ok(table), _) => Ok(Arc::new(table)),
            (Err(_), Some(issue)) if selected.is_none() => Err(issue),
            (Err(message), _) => return Err(message),
        };
        let data = Arc::new(Dataset {
            path,
            inline,
            revision,
            watch: doc.rows_watch,
            name,
            index: Some(index),
            views,
            kind,
            table,
        });
        let offset = if data
            .table
            .as_ref()
            .is_ok_and(|t| offset.valid(t.rows.len(), t.headers.len()))
        {
            offset
        } else {
            Offset::default()
        };
        let sample = Self::project(data, offset);
        if cancelled() || (inline && sample.changed(v)) {
            return Err("Источник блока Bases изменился".into());
        }
        Ok(sample)
    }

    fn project(data: Arc<Dataset>, offset: Offset) -> Arc<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(table) = &data.table else {
            return Arc::new(Self {
                id,
                data,
                offset: Offset::default(),
                paths: vec![],
                widths: vec![],
                covers: vec![],
                images: Default::default(),
                group_label: None,
                empty_lanes: Default::default(),
                groups: vec![],
                summaries: Default::default(),
                headers: vec![],
                rows: vec![],
                cells: vec![],
                total: 0,
                columns: 0,
                skipped: 0,
            });
        };
        let cells = Self::styles(table, offset);
        let rows = &table.rows[offset.row..table.rows.len().min(offset.row + ROWS)];
        let columns = |values: &[String]| {
            values
                .iter()
                .skip(offset.column)
                .take(COLS)
                .map(|s| compact(s))
                .collect::<Vec<_>>()
        };
        let mut summaries = std::collections::BTreeMap::new();
        if (table.group_label.is_none() || rows.is_empty())
            && let Some(values) = table.summaries.get(&0)
        {
            summaries.insert(0, columns(values));
        }
        let groups = rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let range = table.group_range(i + offset.row)?;
                let value = row.group.as_deref()?;
                if i != 0 && range.start != i + offset.row {
                    return None;
                }
                if let Some(values) = table.summaries.get(&range.start) {
                    summaries.insert(i, columns(values));
                }
                Some((compact(value), range.len()))
            })
            .collect();
        let page = Arc::new(Self {
            id,
            offset,
            paths: rows.iter().map(|r| r.path.clone()).collect(),
            widths: table
                .widths
                .iter()
                .copied()
                .skip(offset.column)
                .take(COLS)
                .collect(),
            covers: rows.iter().map(|r| r.cover.clone()).collect(),
            cells,
            images: Default::default(),
            empty_lanes: EmptyLanes::capture(table, offset.row, offset.row + rows.len()),
            group_label: table.group_label.as_deref().map(compact),
            summaries,
            groups,
            columns: table.headers.len(),
            total: table.rows.len(),
            skipped: table.skipped,
            headers: columns(&table.headers),
            rows: rows.iter().map(|r| columns(&r.cells)).collect(),
            data,
        });
        page.queue_images(None);
        page
    }
}

#[derive(Clone, Copy, Debug)]
enum Part {
    File,
    Cover,
    Image(usize, usize),
    Link(usize, usize),
    LinkPage(usize, usize, usize),
    ImagePage(usize, usize, usize),
}

impl Sample {
    // External thumbnails must never enter the vault destination resolver.
    fn remote_for(&self, row: usize, part: Part) -> Option<&str> {
        match part {
            Part::Cover
                if matches!(
                    self.table.as_ref().ok()?.presentation,
                    Presentation::Cards { .. }
                ) =>
            {
                match self.covers.get(row)?.as_ref()? {
                    vault::bases::Cover::Remote(url) => Some(url),
                    _ => None,
                }
            }
            Part::Image(column, index) => {
                let cell = self.cells.get(row)?.get(column)?;
                cell.image_range()
                    .contains(&index)
                    .then(|| cell.images()[index].as_str())
                    .filter(|url| crate::bases::remote_image(url))
            }
            _ => None,
        }
    }

    fn path_for(&self, row: usize, part: Part) -> Option<&str> {
        match part {
            Part::LinkPage(..) | Part::ImagePage(..) => None,
            Part::File => self.paths.get(row).map(String::as_str),
            Part::Cover => match self.covers.get(row)?.as_ref()? {
                vault::bases::Cover::Image(path)
                    if matches!(
                        self.table.as_ref().ok()?.presentation,
                        Presentation::Cards { .. }
                    ) =>
                {
                    Some(path)
                }
                _ => None,
            },
            Part::Link(column, index) => {
                let cell = self.cells.get(row)?.get(column)?;
                cell.link_range()
                    .contains(&index)
                    .then(|| cell.links[index].path.as_str())
            }
            Part::Image(column, index) => {
                let cell = self.cells.get(row)?.get(column)?;
                cell.image_range()
                    .contains(&index)
                    .then(|| cell.images()[index].as_str())
                    .filter(|path| !crate::bases::remote_image(path))
            }
        }
    }

    fn destination(&self, v: &Vault, row: usize, part: Part) -> Option<open::Destination> {
        use open::Destination::*;
        let path = self.path_for(row, part)?;
        let Part::Link(column, index) = part else {
            return row_destination(v, path);
        };
        let link = &self.cells[row][column].links[index];
        if !link.available {
            return None;
        }
        if link.web {
            return vault::web::address(path).ok().map(Web);
        }
        let fragment = &link.fragment;
        Some(match row_destination(v, path)? {
            Note(path, _) => Note(path, fragment.clone()),
            Base(path, _) => Base(path, fragment.clone()),
            Pdf(target) => Pdf(target.fragment(fragment).ok()?),
            Audio(path, _) => Audio(
                path,
                vault::MediaTime::has_fragment(fragment)
                    .then(|| vault::MediaTime::parse(fragment))
                    .transpose()
                    .ok()?,
            ),
            Video(path, _) => Video(path, vault::MediaTime::parse(fragment).ok()?),
            target => target,
        })
    }

    fn parts(&self, row: usize) -> impl Iterator<Item = Part> + '_ {
        std::iter::once(Part::File)
            .chain(self.path_for(row, Part::Cover).map(|_| Part::Cover))
            .chain(
                self.cells[row]
                    .iter()
                    .enumerate()
                    .flat_map(|(column, cell)| {
                        cell.image_range()
                            .filter(move |&i| !crate::bases::remote_image(&cell.images()[i]))
                            .map(move |index| Part::Image(column, index))
                            .chain(
                                cell.link_range()
                                    .map(move |index| Part::Link(column, index)),
                            )
                    }),
            )
    }
}

pub(super) struct BaseRow<'a> {
    part: Part,
    block: usize,
    slot: usize,
    sample_id: u64,
    row: usize,
    base: &'a str,
    inline: bool,
    view: &'a str,
    revision: &'a str,
}

impl BaseRow<'_> {
    pub(super) fn describe(&self) -> serde_json::Value {
        let mut info = serde_json::json!({
            "block":self.block, "slot":self.slot, "sampleId":self.sample_id,
            "row":self.row, "base":self.base, "inline":self.inline, "view":self.view, "revision":self.revision
        });
        info["part"] = match self.part {
            Part::LinkPage(..) | Part::ImagePage(..) => {
                unreachable!("Navigation controls are not target actions")
            }
            Part::File => serde_json::json!("file"),
            Part::Cover => serde_json::json!("cover"),
            Part::Link(col, n) => {
                info["column"] = serde_json::json!(col);
                info["link"] = serde_json::json!(n);
                serde_json::json!("link")
            }
            Part::Image(col, n) => {
                info["column"] = serde_json::json!(col);
                info["image"] = serde_json::json!(n);
                serde_json::json!("image")
            }
        };
        info
    }
}

fn row_destination(v: &Vault, path: &str) -> Option<open::Destination> {
    use open::Destination::*;
    use vault::LocalMedia;
    // Paths in Bases results are literal index keys, including # and %.
    if v.contains_note(path) {
        return Some(Note(path.into(), String::new()));
    }
    if v.is_board(path) {
        return Some(Canvas(path.into()));
    }
    if v.is_base(path) {
        return Some(Base(path.into(), String::new()));
    }
    Some(match v.local_media(path)? {
        LocalMedia::Picture => Picture(path.into()),
        LocalMedia::Pdf => Pdf(vault::PdfTarget::new(path.into())),
        LocalMedia::Audio => Audio(path.into(), Default::default()),
        LocalMedia::Video => Video(path.into(), Default::default()),
    })
}

impl View {
    pub(crate) fn base_cover_images(&self) -> impl Iterator<Item = Arc<Vec<String>>> {
        self.base_tiles.values.iter().filter_map(|s| {
            let paths = s
                .as_ref()
                .ok()?
                .images
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (!paths.is_empty()).then(|| paths.clone())
        })
    }

    fn sample(&self, def: &CardObject) -> Option<&Arc<Sample>> {
        let i = self.base_tiles.wanted.iter().position(|key| key == def)?;
        self.base_tiles.values.get(i)?.as_ref().ok()
    }

    pub(super) fn inline_base_ready(&self, block: &vault::board::CardBlock) -> bool {
        block.visible_objects().iter().any(|o| {
            matches!(o, CardObject::InlineBase { .. })
                && self.sample(o).is_some_and(|s| s.table.is_ok())
        })
    }

    pub(super) fn checked_row(&self, vault: &Arc<Vault>, sample_id: u64, row: usize) -> Option<()> {
        if self.base_tiles.writes.pending()
            || !self.base_tiles.source.ptr_eq(&Arc::downgrade(vault))
        {
            return None;
        }
        let sample = self
            .base_tiles
            .values
            .iter()
            .filter_map(|s| s.as_ref().ok())
            .find(|s| s.id == sample_id)?;
        let path = sample.paths.get(row)?;
        if sample.changed(vault) || sample.watch.navigation_changed(vault, path) {
            return None;
        }
        Some(())
    }

    pub(super) fn base_actions<'a>(
        &'a self,
        card: &'a vault::board::CardPreview,
        vault: &'a Arc<Vault>,
        workspace: &vault::Workspace,
    ) -> impl Iterator<Item = (open::Destination, BaseRow<'a>)> + 'a {
        let ready = workspace.bases
            && !self.base_tiles.writes.pending()
            && self.base_tiles.source.ptr_eq(&Arc::downgrade(vault));
        let web = workspace.web;
        card.visible_blocks().flat_map(move |(block, line)| {
            line.visible_objects()
                .iter()
                .enumerate()
                .flat_map(move |(slot, obj)| {
                    let sample = if ready { self.sample(obj) } else { None };
                    sample.into_iter().flat_map(move |s| {
                        (0..s.paths.len()).flat_map(move |row| {
                            s.parts(row).filter_map(move |part| {
                                let target = s.destination(vault, row, part)?;
                                if !web && matches!(target, open::Destination::Web(_)) {
                                    return None;
                                }
                                Some((
                                    target,
                                    BaseRow {
                                        block,
                                        slot,
                                        sample_id: s.id,
                                        part,
                                        row,
                                        base: &s.path,
                                        inline: s.inline,
                                        view: &s.name,
                                        revision: &s.revision,
                                    },
                                ))
                            })
                        })
                    })
                })
        })
    }

    pub(super) fn document_report(&self, card: &vault::board::CardPreview) -> serde_json::Value {
        use serde_json::json;
        let mut objects = Vec::new();
        let mut samples = serde_json::Map::new();
        for (block, line) in card.visible_blocks() {
            for (slot, object) in line.visible_objects().iter().enumerate() {
                let column = match &line.style {
                    vault::board::CardStyle::Table { object_columns, .. } => {
                        object_columns.get(slot)
                    }
                    _ => None,
                };
                let mut value = match object {
                    CardObject::Pdf(t) => open::Destination::Pdf(t.clone()).describe(),
                    CardObject::Base(def)
                    | CardObject::InlineBase {
                        definition: def, ..
                    } => {
                        let Some(i) = self.base_tiles.wanted.iter().position(|key| key == object)
                        else {
                            objects.push(json!({"block":block,"slot":slot,"column":column,"kind":"base","state":"linkOnly"}));
                            continue;
                        };
                        let (from, link) = match def {
                            Embed::File { from, link } => (from, Some(link)),
                            Embed::Block { from, .. } => (from, None),
                        };
                        samples.entry(i.to_string()).or_insert_with(|| {
                            match self.base_tiles.values.get(i) {
                                None => json!({"state":"loading"}),
                                Some(Err(message)) => {
                                    json!({"state":"error","message":compact(message)})
                                }
                                Some(Ok(sample)) => {
                                    use vault::bases::Cover;
                                    let views = sample.views.iter().enumerate().map(|(index,(name,available))|
                                        json!({"index":index,"name":name,"available":available})).collect::<Vec<_>>();
                                    let switch_error = self.base_tiles.switch_error.as_ref().filter(|(id,_)| *id==sample.id).map(|(_,e)|e);
                                    let Ok(table) = &sample.table else {
                                        return json!({"state":"error","message":sample.table.as_ref().err().map(|issue|compact(&issue.message)),
                                            "sample":{"path":sample.path,"revision":sample.revision,"inline":sample.inline,
                                                "sampleId":sample.id,"name":sample.name,"kind":sample.kind,"viewIndex":sample.index,
                                                "views":views,"viewIssue":sample.table.as_ref().err(),"viewError":switch_error}});
                                    };
                                    let covers = sample.covers.iter().map(|cover| match cover {
                                        Some(Cover::Image(path)) => json!({"kind":"image","path":path}),
                                        Some(Cover::Color(c)) => json!({"kind":"color","color":format!("#{c:06x}")}),
                                        Some(Cover::Remote(url)) => json!({"kind":"remote","url":url}),
                                        Some(Cover::Unavailable) => json!({"kind":"unavailable"}),
                                        None => serde_json::Value::Null,
                                    }).collect::<Vec<_>>();
                                    json!({"state":"ready","sample":{
                                        "path":sample.path,"revision":sample.revision,"inline":sample.inline,
                                        "sampleId":sample.id,"rowPaths":sample.paths,
                                        "rowStart":sample.offset.row,"columnStart":sample.offset.column,
                                        "pageRows":ROWS,"pageColumns":COLS,"randomSample":table.random_sample,
                                        "widths":sample.widths, "covers":covers,
                                        "groupLabel":sample.group_label, "groupStarts":sample.groups,"emptyLanes":sample.empty_lanes,
                                        "summaries":sample.summaries,
                                        "name":sample.name,"kind":sample.kind,"viewIndex":sample.index,
                                        "views":views,"viewError":switch_error,
                                        "headers":sample.headers,"rows":sample.rows,"cellStyles":sample.cell_report(),
                                        "total":sample.total,"columns":sample.columns,"skipped":sample.skipped
                                    }})
                                }
                            }
                        });
                        json!({"kind":"base","from":from,"link":link,"inline":link.is_none(),"sampleKey":i.to_string()})
                    }
                };
                value["block"] = json!(block);
                value["slot"] = json!(slot);
                if let Some(col) = column {
                    value["column"] = json!(col);
                }
                objects.push(value);
            }
        }
        json!({"objects":objects,"samples":samples})
    }

    pub(super) fn base_rows_pending(&self) -> bool {
        self.base_tiles.writes.pending() || self.base_tiles.busy
    }

    fn requested_bases(&self) -> Vec<CardObject> {
        let mut wanted = Vec::new();
        for card in self.visible_cards() {
            for (_, block) in card.visible_blocks() {
                for object in block.visible_objects() {
                    if object.base_definition().is_some() && !wanted.contains(object) {
                        wanted.push(object.clone());
                        if wanted.len() == LIMIT {
                            return wanted;
                        }
                    }
                }
            }
        }
        wanted
    }
}

impl Desk {
    pub(crate) fn invalidate_canvas_bases(
        &mut self,
        paths: &SourceChanges,
        cx: &mut Context<Self>,
    ) {
        for view in self.watched_boards() {
            let tiles = &mut view.base_tiles;
            if tiles.wanted.is_empty() {
                continue;
            }
            paths.enqueue(&mut tiles.writes);
            tiles.updated = None;
        }
        self.sync_canvas_bases(true, cx);
    }

    pub(crate) fn sync_canvas_bases(&mut self, probe: bool, cx: &mut Context<Self>) {
        let enabled = self.workspace.bases && self.workspace.canvas;
        let vault = self.v.clone();
        for view in self.watched_boards() {
            if !enabled {
                if !view.base_tiles.wanted.is_empty() || !view.base_tiles.choices.is_empty() {
                    view.base_tiles = Tiles::default();
                }
                continue;
            }
            let wanted = view.requested_bases();
            let tiles = &mut view.base_tiles;
            let source = Arc::downgrade(&vault);
            let same_vault = tiles.source.ptr_eq(&source);
            let fresh = wanted != tiles.wanted || !same_vault;
            if fresh {
                let choices = if same_vault {
                    std::mem::take(&mut tiles.choices)
                } else {
                    Vec::new()
                };
                *tiles = Tiles {
                    source,
                    wanted: wanted.clone(),
                    choices,
                    ..Default::default()
                };
            }
            if wanted.is_empty()
                || tiles.busy
                || (!fresh && !probe && !tiles.writes.pending())
                || tiles.updated.is_some_and(|t| t.elapsed().as_secs() < 3)
            {
                continue;
            }
            tiles.busy = true;
            let old = tiles.values.clone();
            let selections: Vec<_> = wanted
                .iter()
                .map(|def| tiles.choices.iter().find(|c| &c.object == def).cloned())
                .collect();
            let writes = tiles.writes.clone();
            let identity = Arc::downgrade(&tiles.generation);
            let tree = vault.clone();
            cx.spawn(async move |this, cx| {
                let cancel = identity.clone();
                let batch = writes.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let cancelled = || cancel.strong_count() == 0;
                        let mut values = Vec::new();
                        for (i, def) in wanted.iter().enumerate() {
                            if cancelled() {
                                return None;
                            }
                            let current = old
                                .get(i)
                                .and_then(|entry| entry.as_ref().ok())
                                .filter(|s| !s.changed(&tree));
                            if let Some(sample) = current
                                && !sample.watch.changed_after_writes(&tree, &batch, cancelled)
                            {
                                values.push(Ok(sample.clone()));
                            } else {
                                values.push(Sample::reload(
                                    &tree,
                                    def,
                                    selections[i].as_ref(),
                                    cancelled,
                                ));
                            }
                        }
                        Some(values)
                    })
                    .await;
                let Some(values) = result else { return };
                let _ = this.update(cx, |desk, cx| {
                    let current = Arc::downgrade(&desk.v);
                    if let Some(view) = desk
                        .watched_boards()
                        .find(|v| identity.ptr_eq(&Arc::downgrade(&v.base_tiles.generation)))
                    {
                        let tiles = &mut view.base_tiles;
                        tiles.busy = false;
                        if !tiles.source.ptr_eq(&current) {
                            return;
                        }
                        if !Arc::ptr_eq(&tiles.writes, &writes) {
                            cx.notify();
                            return;
                        }
                        tiles.writes = Arc::default();
                        tiles.updated = Some(std::time::Instant::now());
                        tiles.values = values;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn document_button(
        &self,
        view: &View,
        node: &Node,
        block: usize,
        slot: usize,
        object: &CardObject,
        child: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.document_target(view, node, block, slot, object, None, child, cx)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn document_target(
        &self,
        view: &View,
        node: &Node,
        block: usize,
        slot: usize,
        object: &CardObject,
        row: Option<(u64, usize, Part)>,
        child: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = match (row, object) {
            (Some((_, _, Part::ImagePage(_, from, to))), _) => {
                let lang = self.appearance.language;
                if to < from {
                    lang.text("Предыдущие изображения", "Previous images")
                } else {
                    lang.text("Следующие изображения", "Next images")
                }
                .to_owned()
            }
            (Some((_, _, Part::LinkPage(_, from, to))), _) => {
                let lang = self.appearance.language;
                if to < from {
                    lang.text("Предыдущие ссылки", "Previous links")
                } else {
                    lang.text("Следующие ссылки", "Next links")
                }
                .to_owned()
            }
            (Some((_, r, part)), _) if object.base_definition().is_some() => {
                let Some(sample) = view.sample(object) else {
                    return child;
                };
                if let Some(url) = sample.remote_for(r, part) {
                    if !self.can_load_image(url) {
                        return child;
                    }
                    format!(
                        "{} · {url}",
                        self.appearance
                            .language
                            .text("Загрузить изображение", "Load image")
                    )
                } else {
                    let Some(path) = sample.path_for(r, part) else {
                        return child;
                    };
                    if let Part::Link(c, i) = part
                        && !sample.cells[r][c].links[i].fragment.is_empty()
                    {
                        format!("{}  ›  {}", path, sample.cells[r][c].links[i].fragment)
                    } else {
                        path.to_owned()
                    }
                }
            }
            (_, CardObject::Pdf(t)) => format!("{} · {}", t.path, t.page),
            (_, CardObject::Base(Embed::File { link, .. })) => link.clone(),
            _ => return child,
        };
        let object = object.clone();
        let id = node.id.clone();
        let generation = Arc::downgrade(&view.generation);
        let source = Arc::downgrade(&self.v);
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let painted = bounds.clone();
        div()
            .id(SharedString::from(format!(
                "canvas-doc-{block}-{slot}-{row:?}-{id}"
            )))
            .role(Role::Button)
            .aria_label(label.clone())
            .when(
                matches!(
                    row,
                    Some((
                        _,
                        _,
                        Part::Link(..) | Part::LinkPage(..) | Part::Image(..) | Part::ImagePage(..)
                    ))
                ),
                |el| {
                    el.tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                    })
                },
            )
            .when(row.is_some(), |el| {
                el.hover(|style| {
                    style.bg(Rgba {
                        a: 0.12,
                        ..self.accent()
                    })
                })
            })
            .relative()
            .w_full()
            .flex_none()
            .cursor_pointer()
            .child(child)
            .child(
                canvas(move |b, _, _| painted.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, w, cx| {
                    let Some(v) = s.board.as_mut().filter(|v| {
                        generation.ptr_eq(&Arc::downgrade(&v.generation))
                            && source.ptr_eq(&Arc::downgrade(&s.v))
                    }) else {
                        return;
                    };
                    let Some((origin, _)) = v.drag else { return };
                    let delta = e.position - origin;
                    if delta.x.abs() + delta.y.abs() >= px(5.) || !bounds.get().contains(&origin) {
                        return;
                    }
                    let Some(i) = v.layer_at(e.position - v.bounds.get().origin, false) else {
                        return;
                    };
                    let node = &v.data.nodes[i];
                    if node.id != id {
                        return;
                    }
                    v.drag = None;
                    v.gesture = None;
                    cx.stop_propagation();
                    if !v.previews.get(&id).is_some_and(|p| {
                        p.visible_blocks().any(|(i, b)| {
                            i == block && b.visible_objects().get(slot) == Some(&object)
                        })
                    }) {
                        return;
                    }
                    if v.stale_card(node, &s.v) {
                        s.poll_boards(cx);
                        return;
                    }
                    if let Some((sample_id, index, part)) = row {
                        if !matches!(
                            s.v.board_if_changed(&v.path, v.data.file_revision()),
                            Ok(None)
                        ) {
                            s.poll_boards(cx);
                            return;
                        }
                        let lang = s.appearance.language;
                        let current =
                            s.workspace.bases && v.checked_row(&s.v, sample_id, index).is_some();
                        let sample = v
                            .sample(&object)
                            .filter(|sample| current && sample.id == sample_id);
                        if let Part::ImagePage(col, from, to) = part {
                            if !sample.is_some_and(|s| s.turn_images(index, col, from, to)) {
                                s.status = lang
                                    .text("Список изображений изменился", "Image list changed")
                                    .into();
                            }
                            cx.notify();
                            return;
                        }
                        if let Part::LinkPage(col, from, to) = part {
                            if !sample
                                .and_then(|sample| sample.cells.get(index)?.get(col))
                                .is_some_and(|cell| cell.turn(from, to))
                            {
                                s.status = lang
                                    .text("Список ссылок изменился", "Link list changed")
                                    .into();
                            }
                            cx.notify();
                            return;
                        }
                        if let Some(url) = sample
                            .and_then(|sample| sample.remote_for(index, part))
                            .map(str::to_owned)
                        {
                            if s.can_load_image(&url) {
                                let _ = s.request_remote_cover(&url, cx);
                            }
                            return;
                        }
                        match sample.map(|sample| sample.destination(&s.v, index, part)) {
                            Some(Some(target)) => target.click(s, e.modifiers, w, cx),
                            Some(None) => {
                                s.status = lang
                                    .text("Цель ссылки недоступна", "Link target unavailable")
                                    .into();
                                cx.notify();
                            }
                            None => {
                                s.status = lang
                                    .text(
                                        "Строка базы изменилась. Обновите холст",
                                        "Base row changed. Refresh Canvas",
                                    )
                                    .into();
                                cx.notify();
                            }
                        }
                        return;
                    }
                    let destination = match &object {
                        CardObject::Pdf(t) => open::Destination::Pdf(t.clone()),
                        CardObject::Base(Embed::File { from, link }) if s.workspace.bases => {
                            open::Destination::Link(from.clone(), link.clone())
                        }
                        _ => return,
                    };
                    destination.click(s, e.modifiers, w, cx);
                }),
            )
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn canvas_document(
        &self,
        view: &View,
        node: &Node,
        block: usize,
        slot: usize,
        object: &CardObject,
        scale: f32,
        cx: &Context<Self>,
    ) -> Option<(AnyElement, f32)> {
        let stroke = rgb(if self.appearance.light {
            0xd6d2df
        } else {
            0x47454f
        });
        let shade = rgb(if self.appearance.light {
            0xf0edf6
        } else {
            0x2d2b34
        });
        let frame = div()
            .flex_none()
            .w_full()
            .overflow_hidden()
            .rounded_sm()
            .border_1()
            .border_color(stroke);
        let lang = self.appearance.language;
        match object {
            CardObject::Pdf(t) => {
                let h = t.height.unwrap_or(200).clamp(72, 600) as f32 * scale;
                let page = frame
                    .h(px(h))
                    .when_some(t.width, |d, w| d.max_w(px(w as f32 * scale)))
                    .child(self.pdf.page_content(t, false, true));
                Some((page.into_any_element(), h))
            }
            CardObject::Base(_) | CardObject::InlineBase { .. } if self.workspace.bases => {
                let i = view
                    .base_tiles
                    .wanted
                    .iter()
                    .position(|key| key == object)?;
                let line = 23. * scale;
                let mut panel = frame
                    .flex()
                    .flex_col()
                    .text_size(px(13. * scale))
                    .line_height(px(line));
                let mut height = line;
                match view.base_tiles.values.get(i) {
                    None => panel = panel.child(lang.text("Загрузка базы…", "Loading base…")),
                    Some(Err(message)) => {
                        panel = panel.child(div().truncate().child(compact(message)))
                    }
                    Some(Ok(sample)) => {
                        let row_button = |index: usize, element: Div| {
                            self.document_target(
                                view,
                                node,
                                block,
                                slot,
                                object,
                                Some((sample.id, index, Part::File)),
                                element.into_any_element(),
                                cx,
                            )
                        };
                        let render_cell = |row: usize, col: usize| {
                            sample.cells[row][col].render(
                                self,
                                &sample.rows[row][col],
                                scale,
                                col,
                                |part, image| {
                                    self.document_target(
                                        view,
                                        node,
                                        block,
                                        slot,
                                        object,
                                        Some((sample.id, row, part)),
                                        image,
                                        cx,
                                    )
                                },
                            )
                        };
                        let group_header = |row: usize| {
                            let (value, count) = sample.groups.get(row)?.as_ref()?;
                            let name = sample.group_label.as_deref().unwrap_or_default();
                            let value = if value.is_empty() {
                                lang.text("Без значения", "No value")
                            } else {
                                value.as_str()
                            };
                            Some(
                                div()
                                    .flex_none()
                                    .w_full()
                                    .h(px(line))
                                    .truncate()
                                    .px_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(shade)
                                    .child(if sample.kind.as_deref() == Some("kanban") {
                                        format!("{value} ({count})")
                                    } else {
                                        format!("{name} · {value} ({count})")
                                    }),
                            )
                        };
                        let label =
                            match sample.index {
                                Some(i)
                                    if sample.views.iter().enumerate().any(|(j, (name, _))| {
                                        i != j && *name == sample.views[i].0
                                    }) =>
                                {
                                    format!("#{} {}", i + 1, sample.name)
                                }
                                _ => sample.name.clone(),
                            };
                        let summary = if sample.table.is_err() {
                            format!(
                                "{} · {}",
                                label,
                                lang.text("Вид недоступен", "View unavailable")
                            )
                        } else {
                            format!(
                                "{} · {}{}",
                                label,
                                sample.total,
                                if sample.skipped > 0 { " …" } else { "" }
                            )
                        };
                        panel = panel.child(
                            self.sample_header(sample, summary, (&node.id, block, slot), cx)
                                .bg(shade),
                        );
                        if sample.total > ROWS || sample.columns > COLS {
                            panel = panel.child(
                                self.sample_pager(sample, (&node.id, block, slot), cx)
                                    .h(px(line))
                                    .bg(shade),
                            );
                            height += line;
                        }
                        if let Some((_, message)) = view
                            .base_tiles
                            .switch_error
                            .as_ref()
                            .filter(|(id, _)| *id == sample.id)
                        {
                            panel = panel
                                .child(div().h(px(line)).truncate().px_1().child(message.clone()));
                            height += line;
                        }
                        let table = match &sample.table {
                            Ok(table) => table,
                            Err(issue) => {
                                let detail = crate::bases::view_issue_text(
                                    issue,
                                    sample.kind.as_deref(),
                                    lang,
                                );
                                panel = panel.child(
                                    div()
                                        .h(px(line))
                                        .truncate()
                                        .px_1()
                                        .child(detail.clone())
                                        .id(SharedString::from(format!(
                                            "base-issue-{}-{block}-{slot}-{}",
                                            node.id, sample.id
                                        )))
                                        .tooltip(move |w, cx| {
                                            gpui_component::tooltip::Tooltip::new(detail.clone())
                                                .build(w, cx)
                                        }),
                                );
                                return Some((panel.into_any_element(), height + line + 2.));
                            }
                        };
                        if let Presentation::List {
                            marker,
                            separator,
                            indent,
                        } = &table.presentation
                        {
                            for (i, cells) in sample.rows.iter().enumerate() {
                                if let Some(header) = group_header(i) {
                                    panel = panel.child(header);
                                    height += line;
                                }
                                let prefix = match marker {
                                    vault::bases::Marker::Bullet => "• ".to_owned(),
                                    vault::bases::Marker::Number => {
                                        format!("{}. ", sample.offset.row + i + 1)
                                    }
                                    vault::bases::Marker::None => String::new(),
                                };
                                let mut first = div()
                                    .flex()
                                    .items_center()
                                    .h(px(line))
                                    .min_w_0()
                                    .px_1()
                                    .overflow_hidden()
                                    .child(div().flex_none().child(prefix));
                                for col in 0..cells.len().min(if *indent { 1 } else { COLS }) {
                                    if col > 0 {
                                        first =
                                            first.child(div().flex_none().child(separator.clone()));
                                    }
                                    first = first.child(render_cell(i, col));
                                }
                                let mut entry = div().w_full().child(first);
                                height += line;
                                if *indent {
                                    for (col, cell) in cells.iter().enumerate().skip(1) {
                                        if cell.is_empty()
                                            && sample.cells[i][col].images().is_empty()
                                        {
                                            continue;
                                        }
                                        entry = entry.child(
                                            div()
                                                .h(px(line))
                                                .pl(px(16. * scale))
                                                .overflow_hidden()
                                                .child(render_cell(i, col)),
                                        );
                                        height += line;
                                    }
                                }
                                panel = panel.child(row_button(i, entry));
                            }
                            return Some((panel.into_any_element(), height + 2.));
                        }
                        if let Presentation::Cards {
                            width,
                            aspect,
                            contain,
                        } = &table.presentation
                        {
                            let gap = if table.kanban { 4. * scale } else { 0. };
                            let root = div()
                                .flex()
                                .flex_none()
                                .when(!table.kanban, |d| d.flex_col().w_full());
                            let mut grid = Grid::new(
                                root,
                                table.kanban.then_some(*width * scale),
                                gap,
                                &sample.empty_lanes,
                            );
                            let mut tallest = if sample.empty_lanes.is_empty() {
                                0.
                            } else {
                                line
                            };
                            let mut lane_height = 0.;
                            for (row, cells) in sample.rows.iter().enumerate() {
                                if let Some(header) = group_header(row) {
                                    if table.kanban {
                                        tallest = tallest.max(lane_height);
                                        lane_height = 0.;
                                    }
                                    grid = grid
                                        .boundary(sample.offset.row + row, self, line)
                                        .child(header);
                                    lane_height += line;
                                    if table.kanban
                                        && let Some(values) = sample.summaries.get(&row)
                                    {
                                        let summary = values
                                            .iter()
                                            .zip(&sample.headers)
                                            .filter(|(cell, _)| !cell.is_empty())
                                            .map(|(value, key)| {
                                                format!(
                                                    "{key} · {}",
                                                    crate::bases::summary_text(value, lang)
                                                )
                                            })
                                            .collect::<Vec<_>>();
                                        if !summary.is_empty() {
                                            grid = grid.child(
                                                div()
                                                    .flex_none()
                                                    .h(px(line))
                                                    .truncate()
                                                    .px_1()
                                                    .bg(shade)
                                                    .child(summary.join("   ")),
                                            );
                                            lane_height += gap + line;
                                        }
                                    }
                                }
                                if lane_height > 0. {
                                    lane_height += gap;
                                }
                                let mut tile = div()
                                    .flex_none()
                                    .rounded_sm()
                                    .px_1()
                                    .border_1()
                                    .border_color(stroke);
                                if let Some(cover) = sample.covers.get(row).and_then(Option::as_ref)
                                {
                                    use vault::bases::Cover;
                                    let h = (width / aspect).clamp(36., 112.) * scale;
                                    let frame = div()
                                        .w_full()
                                        .h(px(h))
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(shade);
                                    let cover = match cover {
                                        Cover::Color(color) => frame.bg(rgb(*color)),
                                        Cover::Remote(url) => {
                                            self.remote_cover_frame(frame, url, *contain)
                                        }
                                        Cover::Unavailable => frame.child(
                                            lang.text("Нет локальной обложки", "No local cover"),
                                        ),
                                        Cover::Image(path) => {
                                            if let Some((image, _)) =
                                                self.pictures.board_image(path)
                                            {
                                                frame.child(img(image).size_full().object_fit(
                                                    if *contain {
                                                        ObjectFit::Contain
                                                    } else {
                                                        ObjectFit::Cover
                                                    },
                                                ))
                                            } else {
                                                frame.child(
                                                    div().truncate().child(
                                                        self.pictures
                                                            .board_error(path)
                                                            .unwrap_or(
                                                                lang.text("Загрузка…", "Loading…"),
                                                            )
                                                            .to_owned(),
                                                    ),
                                                )
                                            }
                                        }
                                    };
                                    tile = if sample.path_for(row, Part::Cover).is_some()
                                        || sample.remote_for(row, Part::Cover).is_some()
                                    {
                                        tile.child(self.document_target(
                                            view,
                                            node,
                                            block,
                                            slot,
                                            object,
                                            Some((sample.id, row, Part::Cover)),
                                            cover.into_any_element(),
                                            cx,
                                        ))
                                    } else {
                                        tile.child(cover)
                                    };
                                    lane_height += h;
                                }
                                for (i, cell) in cells.iter().enumerate() {
                                    if i == 0 && sample.offset.column == 0 {
                                        tile = tile.child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .h(px(line))
                                                .child(render_cell(row, i)),
                                        );
                                    } else if !cell.is_empty()
                                        || !sample.cells[row][i].images().is_empty()
                                    {
                                        let header =
                                            sample.headers.get(i).map_or("", String::as_str);
                                        tile = tile.child(
                                            div()
                                                .flex()
                                                .min_w_0()
                                                .items_center()
                                                .overflow_hidden()
                                                .h(px(line))
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .max_w(gpui::relative(0.45))
                                                        .child(format!("{header}  ")),
                                                )
                                                .child(render_cell(row, i)),
                                        );
                                    } else {
                                        continue;
                                    }
                                    lane_height += line;
                                }
                                lane_height += 2.;
                                grid = grid.child(row_button(row, tile));
                            }
                            if sample.offset.row + sample.rows.len() == sample.total {
                                grid = grid.boundary(sample.total, self, line);
                            }
                            let (grid, full_width) = grid.finish();
                            height += tallest.max(lane_height);
                            if full_width.is_some() {
                                panel = panel.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "canvas-kanban-{block}-{slot}-{}-{}",
                                            node.id, sample.id
                                        )))
                                        .w_full()
                                        .min_w_0()
                                        .flex_none()
                                        .overflow_x_scroll()
                                        .child(grid),
                                );
                            } else {
                                panel = panel.child(grid);
                            }
                            return Some((panel.into_any_element(), height + 2.));
                        }
                        let width = sample.widths.iter().sum::<f32>();
                        let portion = |col: usize, count: usize| {
                            sample
                                .widths
                                .get(col)
                                .filter(|_| width > 0. && sample.widths.len() == count)
                                .map_or_else(|| 1. / count as f32, |w| w / width)
                        };
                        let subtotal = |values: &[String]| {
                            div()
                                .flex()
                                .flex_none()
                                .w_full()
                                .h(px(line))
                                .bg(shade)
                                .children(values.iter().enumerate().map(|(col, cell)| {
                                    div()
                                        .w(gpui::relative(portion(col, values.len())))
                                        .min_w_0()
                                        .flex_none()
                                        .px_1()
                                        .truncate()
                                        .child(crate::bases::summary_text(cell, lang))
                                }))
                        };
                        for (row, cells) in std::iter::once(&sample.headers)
                            .chain(sample.rows.iter())
                            .enumerate()
                        {
                            let mut entry = div()
                                .flex()
                                .flex_none()
                                .w_full()
                                .h(px(line))
                                .border_t_1()
                                .border_color(stroke);
                            if row == 0 {
                                entry = entry.font_weight(FontWeight::SEMIBOLD);
                            }
                            if row > 0
                                && let Some(header) = group_header(row - 1)
                            {
                                panel = panel.child(header);
                                height += line;
                                if let Some(values) = sample.summaries.get(&(row - 1)) {
                                    panel = panel.child(subtotal(values));
                                    height += line;
                                }
                            }
                            for (col, cell) in cells.iter().enumerate() {
                                let fraction = portion(col, cells.len());
                                entry = entry.child(
                                    div()
                                        .w(gpui::relative(fraction))
                                        .flex_none()
                                        .min_w_0()
                                        .px_1()
                                        .overflow_hidden()
                                        .child(if row == 0 {
                                            div().truncate().child(cell.clone()).into_any_element()
                                        } else {
                                            render_cell(row - 1, col)
                                        }),
                                );
                            }
                            panel = if row == 0 {
                                panel.child(entry)
                            } else {
                                panel.child(row_button(row - 1, entry))
                            };
                            height += line;
                        }
                        if (sample.group_label.is_none() || sample.total == 0)
                            && let Some(values) = sample.summaries.get(&0)
                        {
                            panel = panel.child(subtotal(values));
                            height += line;
                        }
                    }
                }
                Some((panel.into_any_element(), height + 2.))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use std::fs;

    #[test]
    fn canvas_unresolved_view_requires_explicit_selection_even_for_slot_zero() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Row.md"), "text").unwrap();
        let file = dir.path().join("Views.base");
        let source = r#"filters: 'file.ext == "md"'
views:
  - type: table
    name: My files
    order: [file.name]
  - type: map
    name: Custom
  - type: list
    name: My files
    order: [file.name]
"#;
        fs::write(&file, source).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        for (fragment, code) in [("My%20files", "ambiguousView"), ("Old", "missingView")] {
            let object = CardObject::Base(Embed::File {
                from: "Row.md".into(),
                link: format!("Views.base#{fragment}"),
            });
            let initial = Sample::reload(&v, &object, None, || false).unwrap();
            assert_eq!(initial.table.as_ref().err().unwrap().code, code);
            assert_eq!(initial.index, None);
            assert_eq!(initial.adjacent_view(true), Some(0));
            assert_eq!(initial.adjacent_view(false), Some(2));
            assert!(initial.paths.is_empty() && initial.headers.is_empty());
            for index in [0, 2] {
                let chosen = Sample::load(
                    &v,
                    &object,
                    Some((index, &initial.path, &initial.revision)),
                    Offset::default(),
                    || false,
                )
                .unwrap();
                assert_eq!(chosen.index, Some(index));
                assert_eq!(chosen.revision, initial.revision);
                assert_eq!(chosen.paths, ["Row.md"]);
                assert_eq!(chosen.adjacent_view(true), Some(2 - index));
            }
        }
        let one = source.replace("type: list", "type: custom");
        fs::write(&file, &one).unwrap();
        let object = CardObject::Base(Embed::File {
            from: "Row.md".into(),
            link: "Views.base#Old".into(),
        });
        let initial = Sample::reload(&v, &object, None, || false).unwrap();
        assert_eq!(initial.adjacent_view(true), Some(0));
        assert_eq!(initial.adjacent_view(false), Some(0));
        assert_eq!(fs::read_to_string(&file).unwrap(), one);
        fs::write(&file, one.replace("My files", "Replacement")).unwrap();
        assert!(
            Sample::load(
                &v,
                &object,
                Some((0, &initial.path, &initial.revision)),
                Offset::default(),
                || false
            )
            .is_err()
        );
    }

    #[test]
    fn unavailable_canvas_base_keeps_choices_without_selecting_another_view() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Row.md"), "text").unwrap();
        let file = dir.path().join("Views.base");
        let source = r#"filters: 'file.ext == "md"'
views:
  - type: map
    name: Location
    plugin: {zoom: 8}
  - type: table
    name: Files
    order: [file.name]
  - type: cards
    name: Broken
    cardSize: -1
"#;
        fs::write(&file, source).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let object = CardObject::Base(Embed::File {
            from: "Row.md".into(),
            link: "Views.base#Location".into(),
        });
        let initial = Sample::reload(&v, &object, None, || false).unwrap();
        assert_eq!(initial.index, Some(0));
        let issue = initial.table.as_ref().err().unwrap();
        assert_eq!(issue.code, "unsupportedType");
        assert_eq!(issue.path, "views[0].type");
        assert_eq!(
            initial.views,
            [
                ("Location".into(), false),
                ("Files".into(), true),
                ("Broken".into(), false)
            ]
        );
        assert!(initial.paths.is_empty() && initial.cells.is_empty());
        assert!(
            Sample::load(
                &v,
                &object,
                Some((2, &initial.path, &initial.revision)),
                Offset::default(),
                || false
            )
            .is_err()
        );
        let next = Sample::load(
            &v,
            &object,
            Some((1, &initial.path, &initial.revision)),
            Offset::default(),
            || false,
        )
        .unwrap();
        assert_ne!(initial.id, next.id);
        assert_eq!(initial.revision, next.revision);
        assert_eq!(next.paths, ["Row.md"]);
        assert_eq!(fs::read_to_string(file).unwrap(), source);
    }

    #[test]
    fn canvas_image_pages_queue_visible_paths_and_reject_hidden_actions() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Row.md"), "text").unwrap();
        let gallery = (0..9)
            .map(|i| {
                if i == 5 {
                    return r#"image("https://example.org/photo.png")"#.to_owned();
                }
                fs::write(dir.path().join(format!("photo{i}.svg")), "<svg/>").unwrap();
                format!(r#"image("photo{i}.svg")"#)
            })
            .collect::<Vec<_>>()
            .join(", ");
        fs::write(
            dir.path().join("Images.base"),
            format!(
                r#"filters: 'file.basename == "Row"'
formulas:
  gallery: '[{gallery}]'
views:
  - type: table
    name: Gallery
    order: [formula.gallery]
"#
            ),
        )
        .unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let object = CardObject::Base(Embed::File {
            from: "Row.md".into(),
            link: "Images.base".into(),
        });
        let page = Sample::load(&v, &object, None, Offset::default(), || false).unwrap();
        assert_eq!(page.path_for(0, Part::Image(0, 0)), Some("photo0.svg"));
        assert_eq!(page.path_for(0, Part::Image(0, 4)), None);
        assert!(!page.turn_images(0, 0, 0, 3));
        assert!(page.turn_images(0, 0, 0, 4));
        assert!(!page.turn_images(0, 0, 0, 8));
        assert_eq!(page.path_for(0, Part::Image(0, 0)), None);
        assert_eq!(page.path_for(0, Part::Image(0, 4)), Some("photo4.svg"));
        let remote = Part::Image(0, 5);
        assert_eq!(
            page.remote_for(0, remote),
            Some("https://example.org/photo.png")
        );
        assert!(page.path_for(0, remote).is_none());
        assert!(page.destination(&v, 0, remote).is_none());
        assert_eq!(
            page.images.lock().unwrap().as_slice(),
            ["photo4.svg", "photo6.svg", "photo7.svg"]
        );
        assert!(page.turn_images(0, 0, 4, 8));
        assert!(page.remote_for(0, remote).is_none());
        let report = &page.cell_report()[0];
        assert_eq!(report["imageStart"], 8);
        assert_eq!(report["imageTotal"], 9);
        assert_eq!(report["moreImages"], 0);
        assert_eq!(report["images"], serde_json::json!(["photo8.svg"]));
        assert_eq!(page.images.lock().unwrap().as_slice(), ["photo8.svg"]);
        assert!(page.turn_images(0, 0, 8, 0));
    }

    #[test]
    fn canvas_kanban_keeps_empty_lanes_at_page_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..=ROWS {
            let state = if n == ROWS { "Done" } else { "Inbox" };
            fs::write(
                dir.path().join(format!("Row{n}.md")),
                format!("---\nstate: {state}\n---\nBody"),
            )
            .unwrap();
        }
        fs::write(
            dir.path().join("Board.base"),
            r#"filters: 'file.ext == "md"'
views:
  - type: kanban
    name: Board
    groupBy: {property: note.state}
    groupOrder: [First, Inbox, Middle, Done, Last]
    order: [file.name]
"#,
        )
        .unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let object = CardObject::Base(Embed::File {
            from: "Row0.md".into(),
            link: "Board.base".into(),
        });
        let first = Sample::load(&v, &object, None, Offset::default(), || false).unwrap();
        assert_eq!(first.kind.as_deref(), Some("kanban"));
        assert_eq!(first.groups[0], Some(("Inbox".into(), ROWS)));
        let head = first.empty_lanes.page(0, ROWS, first.total);
        assert_eq!(head["labels"]["0"][0], "First");
        assert_eq!(head["labels"].as_object().unwrap().len(), 1);
        let page = Sample::project(
            first.data.clone(),
            Offset {
                row: ROWS,
                column: 0,
            },
        );
        assert_eq!(page.groups[0], Some(("Done".into(), 1)));
        let tail = page.empty_lanes.page(ROWS, page.total, page.total);
        assert_eq!(tail["labels"][ROWS.to_string()][0], "Middle");
        assert_eq!(tail["labels"][page.total.to_string()][0], "Last");
        assert_eq!(page.paths[0], format!("Row{ROWS}.md"));
    }

    #[test]
    fn canvas_base_projects_one_snapshot_across_both_axes() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..7 {
            fs::write(dir.path().join(format!("Row{n}.md")), "text").unwrap();
        }
        fs::write(
            dir.path().join("Pages.base"),
            r#"filters: 'file.ext == "md"'
formulas:
  own: 'link(file, "open")'
  seed: 'random()'
views:
  - type: table
    name: Pages
    order: [file.name, file.basename, file.path, file.ext, formula.own, formula.seed]
"#,
        )
        .unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let object = CardObject::Base(Embed::File {
            from: "Row0.md".into(),
            link: "Pages.base".into(),
        });
        let first = Sample::load(&v, &object, None, Offset::default(), || false).unwrap();
        assert_eq!((first.total, first.columns), (7, 6));
        let offset = Offset {
            row: ROWS,
            column: COLS,
        };
        assert!(offset.valid(first.total, first.columns));
        assert!(!offset.valid(ROWS, 6));
        assert!(!offset.valid(7, COLS));
        assert!(!(Offset { row: 1, column: 0 }).valid(7, 6));
        let page = Sample::project(first.data.clone(), offset);
        assert_ne!(page.id, first.id);
        assert_eq!((page.rows.len(), page.headers.len()), (2, 2));
        for (i, source) in first
            .data
            .table
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .skip(ROWS)
            .enumerate()
        {
            assert_eq!(page.paths[i], source.path);
            assert_eq!(page.cells[i][0].links[0].path, source.path);
            assert_eq!(page.rows[i][1], source.cells[5]);
        }
        let restored = Sample::project(page.data.clone(), Offset::default());
        assert_eq!(first.rows, restored.rows);
    }
}
