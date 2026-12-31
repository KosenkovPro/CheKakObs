//! Read-only PDF and Bases objects below the source line in a Canvas card.
use super::*;
use std::sync::Weak;
use vault::{
    bases::{Embed, Presentation, RowWatch},
    board::CardObject,
};

mod cells;
const LABEL_LIMIT: usize = 128;
const LIMIT: usize = 4;
const ROWS: usize = 5;
const COLS: usize = 4;

#[derive(Default)]
pub(super) struct Tiles {
    source: Weak<Vault>,
    generation: Arc<()>,
    wanted: Vec<Embed>,
    values: Vec<vault::Result<Arc<Sample>>>,
    busy: bool,
    writes: Arc<vault::bases::RowWrites>,
    updated: Option<std::time::Instant>,
}

struct Sample {
    id: u64,
    paths: Vec<String>,
    widths: Vec<f32>,
    covers: Vec<Option<vault::bases::Cover>>,
    images: Arc<Vec<String>>,
    group_label: Option<String>,
    groups: Vec<Option<(String, usize)>>,
    path: String,
    revision: String,
    watch: Arc<RowWatch>,
    name: String,
    kind: &'static str,
    style: Presentation,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    cells: Vec<Vec<cells::Cell>>,
    total: usize,
    columns: usize,
    skipped: usize,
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
    fn load(v: &Vault, def: &Embed, cancelled: impl Fn() -> bool) -> vault::Result<Arc<Self>> {
        let (path, index, doc) = def.load(v, None, cancelled)?;
        let revision = doc
            .file_revision()
            .ok_or("Missing base revision")?
            .to_owned();
        let name = doc.views.get(index).ok_or("Missing base view")?.clone();
        let table = doc.table?;
        let kind = match table.presentation {
            Presentation::Table => "table",
            Presentation::List { .. } => "list",
            Presentation::Cards { .. } => "cards",
        };
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let (cells, images) = Self::styles(&table);
        Ok(Arc::new(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            paths: table
                .rows
                .iter()
                .take(ROWS)
                .map(|row| row.path.clone())
                .collect(),
            widths: table.widths.iter().copied().take(COLS).collect(),
            covers: table
                .rows
                .iter()
                .take(ROWS)
                .map(|row| row.cover.clone())
                .collect(),
            cells,
            images,
            group_label: table.group_label.as_deref().map(compact),
            groups: table
                .rows
                .iter()
                .take(ROWS)
                .enumerate()
                .map(|(i, row)| {
                    let range = table.group_range(i)?;
                    let value = row.group.as_deref()?;
                    (range.start == i).then(|| (compact(value), range.len()))
                })
                .collect(),
            path: path.ok_or("Missing base path")?,
            revision,
            watch: doc.rows_watch,
            name,
            kind,
            style: table.presentation,
            columns: table.headers.len(),
            total: table.rows.len(),
            skipped: table.skipped,
            headers: table
                .headers
                .iter()
                .take(COLS)
                .map(|s| compact(s))
                .collect(),
            rows: table
                .rows
                .iter()
                .take(ROWS)
                .map(|row| row.cells.iter().take(COLS).map(|s| compact(s)).collect())
                .collect(),
        }))
    }
}

#[derive(Clone, Copy, Debug)]
enum Part {
    File,
    Cover,
    Image(usize, usize),
    Link(usize, usize),
}

impl Sample {
    fn path_for(&self, row: usize, part: Part) -> Option<&str> {
        match part {
            Part::File => self.paths.get(row).map(String::as_str),
            Part::Cover => match self.covers.get(row)?.as_ref()? {
                vault::bases::Cover::Image(path)
                    if matches!(self.style, Presentation::Cards { .. }) =>
                {
                    Some(path)
                }
                _ => None,
            },
            Part::Link(column, index) => {
                Some(&self.cells.get(row)?.get(column)?.links.get(index)?.path)
            }
            Part::Image(column, index) => self
                .cells
                .get(row)?
                .get(column)?
                .images
                .get(index)
                .map(String::as_str),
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
                        (0..cell.images.len())
                            .map(move |index| Part::Image(column, index))
                            .chain(
                                (0..cell.links.len()).map(move |index| Part::Link(column, index)),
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
    view: &'a str,
    revision: &'a str,
}

impl BaseRow<'_> {
    pub(super) fn describe(&self) -> serde_json::Value {
        let mut info = serde_json::json!({
            "block":self.block, "slot":self.slot, "sampleId":self.sample_id,
            "row":self.row, "base":self.base, "view":self.view, "revision":self.revision
        });
        info["part"] = match self.part {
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
    pub(crate) fn base_cover_images(&self) -> impl Iterator<Item = &Arc<Vec<String>>> {
        self.base_tiles.values.iter().filter_map(|s| {
            let paths = &s.as_ref().ok()?.images;
            (!paths.is_empty()).then_some(paths)
        })
    }

    fn sample(&self, def: &Embed) -> Option<&Arc<Sample>> {
        let i = self.base_tiles.wanted.iter().position(|key| key == def)?;
        self.base_tiles.values.get(i)?.as_ref().ok()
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
        if vault.base_changed(&sample.path, &sample.revision)
            || sample.watch.navigation_changed(vault, path)
        {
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
                    let sample = match obj {
                        CardObject::Base(def) if ready => self.sample(def),
                        _ => None,
                    };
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
                    CardObject::Base(def) => {
                        let Some(i) = self.base_tiles.wanted.iter().position(|key| key == def)
                        else {
                            objects.push(json!({"block":block,"slot":slot,"column":column,"kind":"base","state":"linkOnly"}));
                            continue;
                        };
                        let (from, link) = match def {
                            Embed::File { from, link } => (from, link),
                            _ => continue,
                        };
                        samples.entry(i.to_string()).or_insert_with(|| {
                            match self.base_tiles.values.get(i) {
                                None => json!({"state":"loading"}),
                                Some(Err(message)) => {
                                    json!({"state":"error","message":compact(message)})
                                }
                                Some(Ok(sample)) => {
                                    use vault::bases::Cover;
                                    let covers = sample.covers.iter().map(|cover| match cover {
                                        Some(Cover::Image(path)) => json!({"kind":"image","path":path}),
                                        Some(Cover::Color(c)) => json!({"kind":"color","color":format!("#{c:06x}")}),
                                        Some(Cover::Unavailable) => json!({"kind":"unavailable"}),
                                        None => serde_json::Value::Null,
                                    }).collect::<Vec<_>>();
                                    json!({"state":"ready","sample":{
                                        "path":sample.path,"revision":sample.revision,
                                        "sampleId":sample.id,"rowPaths":sample.paths,
                                        "widths":sample.widths, "covers":covers,
                                        "groupLabel":sample.group_label, "groupStarts":sample.groups,
                                        "name":sample.name,"kind":sample.kind,
                                        "headers":sample.headers,"rows":sample.rows,"cellStyles":sample.cell_report(),
                                        "total":sample.total,"columns":sample.columns,"skipped":sample.skipped
                                    }})
                                }
                            }
                        });
                        json!({"kind":"base","from":from,"link":link,"sampleKey":i.to_string()})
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

    fn requested_bases(&self) -> Vec<Embed> {
        let mut wanted = Vec::new();
        for card in self.visible_cards() {
            for (_, block) in card.visible_blocks() {
                for object in block.visible_objects() {
                    if let CardObject::Base(def) = object
                        && !wanted.contains(def)
                    {
                        wanted.push(def.clone());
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
                if !view.base_tiles.wanted.is_empty() {
                    view.base_tiles = Tiles::default();
                }
                continue;
            }
            let wanted = view.requested_bases();
            let tiles = &mut view.base_tiles;
            if wanted.is_empty() {
                if !tiles.wanted.is_empty() {
                    *tiles = Tiles::default();
                }
                continue;
            }
            let source = Arc::downgrade(&vault);
            let fresh = wanted != tiles.wanted || !tiles.source.ptr_eq(&source);
            if fresh {
                *tiles = Tiles {
                    source,
                    wanted: wanted.clone(),
                    ..Default::default()
                };
            } else if tiles.busy
                || (!probe && !tiles.writes.pending())
                || tiles.updated.is_some_and(|t| t.elapsed().as_secs() < 3)
            {
                continue;
            }
            tiles.busy = true;
            let old = tiles.values.clone();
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
                            if let Some(Ok(sample)) = old.get(i)
                                && !tree.base_changed(&sample.path, &sample.revision)
                                && !sample.watch.changed_after_writes(&tree, &batch, cancelled)
                            {
                                values.push(Ok(sample.clone()));
                            } else {
                                values.push(Sample::load(&tree, def, cancelled));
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
        let label = match object {
            CardObject::Base(def) if row.is_some() => {
                let Some(path) = view
                    .sample(def)
                    .and_then(|sample| sample.path_for(row?.1, row?.2))
                else {
                    return child;
                };
                path.to_owned()
            }
            CardObject::Pdf(t) => format!("{} · {}", t.path, t.page),
            CardObject::Base(Embed::File { link, .. }) => link.clone(),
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
            .aria_label(label)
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
                        let sample = match &object {
                            CardObject::Base(def) if current => {
                                v.sample(def).filter(|sample| sample.id == sample_id)
                            }
                            _ => None,
                        };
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
            CardObject::Base(def) if self.workspace.bases => {
                let i = view.base_tiles.wanted.iter().position(|key| key == def)?;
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
                                    .child(format!("{name} · {value} ({count})")),
                            )
                        };
                        let summary = format!(
                            "{} · {} / {}{}",
                            sample.name,
                            sample.rows.len(),
                            sample.total,
                            if sample.skipped > 0 || sample.columns > COLS {
                                " …"
                            } else {
                                ""
                            }
                        );
                        panel = panel.child(div().truncate().bg(shade).px_1().child(summary));
                        if let Presentation::List {
                            marker,
                            separator,
                            indent,
                        } = &sample.style
                        {
                            for (i, cells) in sample.rows.iter().enumerate() {
                                if let Some(header) = group_header(i) {
                                    panel = panel.child(header);
                                    height += line;
                                }
                                let prefix = match marker {
                                    vault::bases::Marker::Bullet => "• ".to_owned(),
                                    vault::bases::Marker::Number => format!("{}. ", i + 1),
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
                                        if cell.is_empty() && sample.cells[i][col].images.is_empty()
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
                        } = &sample.style
                        {
                            for (row, cells) in sample.rows.iter().enumerate() {
                                if let Some(header) = group_header(row) {
                                    panel = panel.child(header);
                                    height += line;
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
                                    tile = if sample.path_for(row, Part::Cover).is_some() {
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
                                    height += h;
                                }
                                for (i, cell) in cells.iter().enumerate() {
                                    if i == 0 {
                                        tile = tile.child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .h(px(line))
                                                .child(render_cell(row, i)),
                                        );
                                    } else if !cell.is_empty()
                                        || !sample.cells[row][i].images.is_empty()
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
                                    height += line;
                                }
                                height += 2.;
                                panel = panel.child(row_button(row, tile));
                            }
                            return Some((panel.into_any_element(), height + 2.));
                        }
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
                            }
                            let width = sample.widths.iter().sum::<f32>();
                            for (col, cell) in cells.iter().enumerate() {
                                let fraction = sample
                                    .widths
                                    .get(col)
                                    .filter(|_| width > 0. && sample.widths.len() == cells.len())
                                    .map_or_else(|| 1. / cells.len() as f32, |w| w / width);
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
                    }
                }
                Some((panel.into_any_element(), height + 2.))
            }
            _ => None,
        }
    }
}
