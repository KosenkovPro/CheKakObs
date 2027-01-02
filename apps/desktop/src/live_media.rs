type MediaLink = (Bounds<Pixels>, (String, String));

type FooterTarget = (usize, WeakEntity<Desk>, EntityId, u16);

use super::*;
use gpui_component::input::{Spacer, SpacerProvider};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    sync::Weak,
};

#[derive(Default)]
pub(super) struct Sources {
    pub bases: Vec<vault::bases::LiveBase>,
    pub queries: Arc<Vec<vault::bases::LiveQuery>>,
    pub(super) figures: Vec<vault::FigureSpan>,
    pub standalone: std::collections::HashSet<usize>,
    resolved_embeds: std::collections::BTreeMap<usize, String>,
    caption_targets: std::collections::BTreeMap<usize, String>,
    pub(super) embeds: Arc<Vec<(usize, Range<usize>, String)>>,
    pub(super) notes: Option<Arc<vault::LiveNotes>>,
    pub(super) notes_generation: u64,
    // Source bytes distinguish repeated embeds even within one editor line.
    pub(super) card_pages: std::collections::BTreeMap<usize, usize>,
    pub(super) checking: bool,
    pub(super) rebuild: bool,
    vault: Weak<vault::Vault>,
    from: String,
    pub(super) pdfs: Vec<(usize, Range<usize>, vault::Result<vault::PdfTarget>)>,
    pub(super) pictures: Vec<(usize, Range<usize>, vault::Picture)>,
}
impl Sources {
    pub(super) fn set_notes(&mut self, notes: Arc<vault::LiveNotes>) {
        static NEXT_PAGE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.notes_generation = NEXT_PAGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.card_pages.retain(|start, selected| {
            let Some(card) = notes.cards.iter().find(|c| c.range.start == *start) else {
                return false;
            };
            if let Some(previous) = &self.notes
                && (previous.sources.strict_line_breaks != notes.sources.strict_line_breaks
                    || previous.sources.folding != notes.sources.folding)
                && let Some(old) = previous.cards.iter().find(|old| old.range == card.range)
                && let Some(page) = card.reflow_page(old, *selected)
            {
                *selected = page;
            }
            *selected = (*selected).min(card.page_count().saturating_sub(1));
            *selected > 0
        });
        self.notes = Some(notes);
    }
    pub(super) fn card_page(&self, card: &vault::LiveCard) -> usize {
        self.card_pages
            .get(&card.range.start)
            .copied()
            .unwrap_or(0)
            .min(card.page_count().saturating_sub(1))
    }

    pub(super) fn parse(text: &str, spans: &[(Range<usize>, vault::LiveStyle)]) -> Self {
        let embeds = vault::live_embeds(text, spans);
        let hidden: Vec<_> = spans
            .iter()
            .filter_map(|(r, style)| matches!(style, vault::LiveStyle::Comment).then_some(r))
            .collect();
        let visible = |r: &Range<usize>| {
            hidden
                .get(hidden.partition_point(|c| c.end <= r.start))
                .is_none_or(|c| c.start >= r.end)
        };
        let standalone = embeds
            .iter()
            .filter(|(_, r)| {
                let before = text[..r.start].trim_end_matches([' ', '\t']);
                if !before.is_empty() && !before.ends_with('\n') {
                    return false;
                }
                let after = text[r.end..].trim_start_matches([' ', '\t', '\r']);
                if after.is_empty() || after.starts_with('\n') {
                    return true;
                }
                // A verified, inactive block ID does not turn a full-size
                // embed into inline media. Keep its bytes outside the embed.
                if !after.starts_with('^') {
                    return false;
                }
                let start = text.len() - after.len();
                let first = spans.partition_point(|(span, _)| span.start < start);
                spans[first..]
                    .iter()
                    .take_while(|(span, _)| span.start == start)
                    .any(|(span, style)| {
                        matches!(style, vault::LiveStyle::Marker)
                            && text[span.end..]
                                .lines()
                                .next()
                                .is_none_or(|tail| tail.trim().is_empty())
                    })
            })
            .map(|(_, r)| r.start)
            .collect();
        let (bases, queries) = vault::bases::live_blocks(text);
        Self {
            standalone,
            queries: Arc::new(queries.into_iter().filter(|q| visible(&q.range)).collect()),
            bases: bases.into_iter().filter(|b| visible(&b.range)).collect(),
            figures: vault::figures(text)
                .into_iter()
                .filter(|f| visible(&f.range))
                .collect(),
            caption_targets: spans
                .iter()
                .filter_map(|(r, style)| {
                    let vault::LiveStyle::Link(target) = style else {
                        return None;
                    };
                    let raw = text.get(r.clone())?;
                    (raw.starts_with('[') && raw.contains("![")).then(|| (r.start, target.clone()))
                })
                .collect(),
            resolved_embeds: if embeds.is_empty() {
                Default::default()
            } else {
                vault::reference_embeds(text)
            },
            embeds: Arc::new(
                embeds
                    .into_iter()
                    .map(|(line, r)| (line, r.clone(), text[r].to_owned()))
                    .collect(),
            ),
            ..Default::default()
        }
    }
    pub(super) fn resolve(
        &mut self,
        v: &Arc<vault::Vault>,
        from: &str,
        tables: &[vault::MarkdownRow],
    ) {
        let key = Arc::downgrade(v);
        if self.vault.ptr_eq(&key) && self.from == from {
            return;
        }
        self.notes = None;
        self.vault = key;
        self.from = from.into();
        self.pdfs = self
            .embeds
            .iter()
            .filter_map(|(row, r, raw)| {
                let table = tables
                    .binary_search_by_key(row, |t| t.row)
                    .ok()
                    .map(|i| &tables[i]);
                let raw = self.resolved_embeds.get(&r.start).unwrap_or(raw);
                Some((*row, r.clone(), v.pdf_embed_at(from, raw, r, table)?))
            })
            .collect();
        self.pictures = self
            .embeds
            .iter()
            .flat_map(|(line, r, raw)| {
                let row = tables
                    .binary_search_by_key(line, |row| row.row)
                    .ok()
                    .map(|i| &tables[i]);
                if let Some(target) = self.caption_targets.get(&r.start) {
                    return v
                        .caption_pictures(
                            from,
                            raw,
                            target,
                            |at, _| self.resolved_embeds.get(&at).cloned(),
                            r,
                            row,
                        )
                        .into_iter()
                        .map(|(span, pic)| {
                            // A lone picture replaces the whole link. Keep
                            // surrounding text for mixed captions.
                            let only = span.start == r.start + 1
                                && raw[span.end - r.start..].starts_with(']');
                            (*line, if only { r.clone() } else { span }, pic)
                        })
                        .collect::<Vec<_>>();
                }
                let embed = self.resolved_embeds.get(&r.start).unwrap_or(raw);
                v.picture_at(from, embed, r, row)
                    .or_else(|| v.canvas_picture_at(from, embed, r, row))
                    .and_then(Result::ok)
                    .map(|p| (*line, r.clone(), p))
                    .into_iter()
                    .collect()
            })
            .take(256)
            .collect();
    }
}

#[derive(Clone)]
pub(crate) enum CanvasAction {
    Open,
    Preview,
    Reveal,
}

#[derive(Clone)]
pub(super) struct Tile {
    pub(super) line: usize,
    pub path: Option<Arc<str>>,
    pub(super) link: Option<(String, String)>,
    pub(super) image: Weak<RenderImage>,
    pub(super) width: f32,
    pub(super) height: f32,
}
impl Tile {
    pub(super) fn new(line: usize, p: &vault::Picture, cache: &pictures::Cache) -> Option<Self> {
        let (image, [w, h]) = cache.board_image(&p.path)?;
        let (width, height) = p.size.unwrap_or((w, None));
        let height = height.map_or_else(|| width as f32 * h as f32 / w as f32, |h| h as f32);
        Some(Self {
            line,
            image: Arc::downgrade(&image),
            path: Some(p.path.as_str().into()),
            link: p.link.clone(),
            width: width as f32,
            height,
        })
    }
    fn fit(&self, width: f32) -> (f32, f32) {
        let scale = (width / self.width).min(1.).min(8192. / self.height);
        (self.width * scale, self.height * scale)
    }
}
pub(super) struct InlineImage {
    pub range: Range<usize>,
    pub tile: Tile,
    pub advance: Pixels,
    pub projected: Cell<bool>,
    #[cfg(test)]
    pub painted: Cell<Option<Bounds<Pixels>>>,
}
impl InlineImage {
    pub fn fit_inline(range: Range<usize>, tile: Tile) -> Self {
        Self::fit_box(range, tile, f32::INFINITY, 18.)
    }
    pub fn fit_box(range: Range<usize>, mut tile: Tile, max_width: f32, max_height: f32) -> Self {
        let scale = (max_height / tile.height)
            .min(max_width / tile.width)
            .min(1.0);
        tile.height *= scale;
        tile.width *= scale;
        Self {
            range,
            advance: px(tile.width + 6.),
            tile,
            projected: Cell::default(),
            #[cfg(test)]
            painted: Cell::default(),
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Block {
    pub header: Range<usize>,
    pub first: usize,
    pub last: usize,
    pub edit: usize,
}
#[derive(Default)]
pub(super) struct PictureHits {
    pub areas: RefCell<Vec<(Bounds<Pixels>, Arc<str>)>>,
    links: RefCell<Vec<MediaLink>>,
}
impl PictureHits {
    pub fn clear(&self) {
        self.areas.borrow_mut().clear();
        self.links.borrow_mut().clear();
    }
    pub(super) fn link_at(&self, pos: Point<Pixels>) -> Option<(String, String)> {
        self.links
            .borrow()
            .iter()
            .find(|(area, _)| area.contains(&pos))
            .map(|(_, link)| link.clone())
    }
    pub fn record(&self, tile: &Tile, dest: Bounds<Pixels>, w: &Window) {
        if let Some(path) = &tile.path {
            let area = dest.intersect(&w.content_mask().bounds);
            if area.size.width > px(0.) && area.size.height > px(0.) {
                self.areas.borrow_mut().push((area, path.clone()));
                if let Some(link) = &tile.link {
                    self.links.borrow_mut().push((area, link.clone()));
                }
            }
        }
    }
    pub(super) fn at(&self, pos: Point<Pixels>) -> Option<(Bounds<Pixels>, Arc<str>)> {
        self.areas
            .borrow()
            .iter()
            .find(|(area, _)| area.contains(&pos))
            .cloned()
    }
}
struct PicturePress {
    link: Option<(String, String)>,
    modifiers: Modifiers,
    pos: Point<Pixels>,
    target: (Bounds<Pixels>, Arc<str>),
}
#[derive(Clone, Copy)]
pub(super) enum PlayerHost {
    Pane(PaneTarget),
    Window(AnyWindowHandle),
}
#[derive(Default)]
pub(super) struct Media {
    pub(super) table_anchor: live_table::Anchor,
    pub pdfs: RefCell<Vec<std::rc::Rc<live::pdfs::Slot>>>,
    pub pdf_state: RefCell<live::pdfs::PageState>,
    pdf_offsets: RefCell<std::collections::BTreeMap<usize, f32>>,
    pub media_press: RefCell<Option<live::video::Press>>,
    pub audio_row: Cell<Option<usize>>,
    pub video: Cell<Option<(usize, u32, u32)>>,
    pub player_owner: RefCell<Option<(WeakEntity<Desk>, PlayerHost)>>,
    pub footer: RefCell<Option<FooterTarget>>,
    pub bases: RefCell<Vec<(usize, WeakEntity<Desk>, bases::Host)>>,
    pub pictures: PictureHits,
    picture_press: RefCell<Option<PicturePress>>,
    pub(super) cards: live_cards::Cards,
    pub(super) property_rows: Cell<usize>,
    pub(super) property_collapsed: Cell<bool>,
    pub(super) property_scroll: ScrollHandle,
    pub blocks: RefCell<Vec<Block>>,
    pub hits: RefCell<Vec<(Bounds<Pixels>, usize)>>,
    pub pressed: Cell<Option<(Point<Pixels>, usize)>>,
    pub inline: RefCell<Vec<InlineImage>>,
    pub panels: live::callouts::Layer,
    pub callout_icons: RefCell<Vec<live::callouts::IconSlot>>,
    pub rules: RefCell<Vec<Rule>>,
    pub tasks: RefCell<Vec<TaskBox>>,
    pub markers: RefCell<Vec<projection::ListLabel>>,
    tiles: RefCell<Vec<Tile>>,
    geometry: Cell<Option<(Pixels, Pixels)>>,
    // The spacer follows the last visual fragment, even when a row wraps.
    below: RefCell<std::collections::BTreeMap<usize, Pixels>>,
    #[cfg(test)]
    pub(super) painted: Cell<Option<(usize, Size<Pixels>)>>,
}
pub(super) struct TaskBox {
    pub row: usize,
    pub marker: usize,
    pub done: bool,
    pub light: bool,
}

pub(super) struct Rule {
    pub row: usize,
    pub line_start: usize,
    pub marker: usize,
    pub color: Rgba,
}

impl Media {
    #[cfg(all(test, windows))]
    pub(super) fn tile_rows(&self) -> Vec<usize> {
        self.tiles.borrow().iter().map(|tile| tile.line).collect()
    }
    pub(super) fn width(&self) -> Option<Pixels> {
        self.geometry.get().map(|g| g.0)
    }
    fn picture_at(&self, pos: Point<Pixels>) -> Option<(Bounds<Pixels>, Arc<str>)> {
        self.pictures
            .at(pos)
            .or_else(|| self.cards.pictures.at(pos))
    }
    pub(crate) fn cancel_picture_press(&self) {
        self.picture_press.borrow_mut().take();
    }
    pub fn press_picture(&self, ev: &MouseDownEvent) -> bool {
        self.picture_press.borrow_mut().take();
        if ev.button != MouseButton::Left || ev.click_count != 1 {
            return false;
        }
        let Some(target) = self.picture_at(ev.position) else {
            return false;
        };
        let link = self.pictures.link_at(ev.position);
        if link.is_none() {
            let linked = self.cards.link_at(ev.position).is_some();
            if ev.modifiers
                != (Modifiers {
                    alt: linked,
                    ..Default::default()
                })
            {
                return false;
            }
        }
        self.picture_press.replace(Some(PicturePress {
            link,
            modifiers: ev.modifiers,
            pos: ev.position,
            target,
        }));
        true
    }
    #[cfg(test)]
    pub fn release_picture(&self, ev: &MouseUpEvent) -> Option<String> {
        self.release_image(ev).map(|(path, _)| path)
    }
    pub fn release_image(&self, ev: &MouseUpEvent) -> Option<(String, Option<Cmd>)> {
        let down = self.picture_press.borrow_mut().take()?;
        (ev.button == MouseButton::Left
            && ev.modifiers == down.modifiers
            && down.link == self.pictures.link_at(ev.position)
            && (down.link.is_some()
                || down.modifiers.alt == self.cards.link_at(ev.position).is_some())
            && (ev.position.x - down.pos.x).abs() <= px(3.)
            && (ev.position.y - down.pos.y).abs() <= px(3.)
            && self.picture_at(ev.position).as_ref() == Some(&down.target))
        .then(|| {
            (
                down.target.1.to_string(),
                reading::linked_picture_cmd(&down.link, ev.modifiers),
            )
        })
    }
    pub fn hit(&self, pos: Point<Pixels>) -> Option<usize> {
        self.hits
            .borrow()
            .iter()
            .find(|(b, _)| b.contains(&pos))
            .map(|(_, at)| *at)
    }
    pub(super) fn has_task_boxes(&self) -> bool {
        !self.tasks.borrow().is_empty()
            || self.cards.has_task_boxes()
            || self.markers.borrow().iter().any(|m| m.dot.is_some())
    }

    pub fn reset_source(&self) {
        self.tasks.borrow_mut().clear();
        self.markers.borrow_mut().clear();
        self.rules.borrow_mut().clear();
        self.panels.clear();
        self.callout_icons.borrow_mut().clear();
        self.pdfs.borrow_mut().clear();
        self.pdf_state.take();
        self.reset_blocks();
    }
    fn reset_blocks(&self) {
        self.blocks.borrow_mut().clear();
        self.bases.borrow_mut().clear();
        self.media_press.borrow_mut().take();
        self.video.set(None);
        self.audio_row.set(None);
        self.player_owner.borrow_mut().take();
        self.hits.borrow_mut().clear();
        self.pressed.set(None);
        self.picture_press.borrow_mut().take();
    }
    pub fn replace_blocks(&self, blocks: Vec<Block>) -> bool {
        if *self.blocks.borrow() == blocks {
            return false;
        }
        self.reset_blocks();
        *self.blocks.borrow_mut() = blocks;
        true
    }
    pub fn replace_inline(&self, images: Vec<InlineImage>) -> bool {
        let mut current = self.inline.borrow_mut();
        if current.len() == images.len()
            && current.iter().zip(&images).all(|(a, b)| {
                a.range == b.range
                    && a.tile.line == b.tile.line
                    && a.advance == b.advance
                    && a.tile.height == b.tile.height
                    && a.tile.path == b.tile.path
                    && a.tile.link == b.tile.link
                    && a.tile.image.ptr_eq(&b.tile.image)
            })
        {
            return false;
        }
        *current = images;
        true
    }
    pub(super) fn replace(&self, tiles: Vec<Tile>) -> bool {
        let mut current = self.tiles.borrow_mut();
        if current.len() == tiles.len()
            && current.iter().zip(&tiles).all(|(a, b)| {
                a.line == b.line
                    && a.width == b.width
                    && a.height == b.height
                    && a.path == b.path
                    && a.link == b.link
                    && a.image.ptr_eq(&b.image)
            })
        {
            return false;
        }
        *current = tiles;
        self.geometry.set(None);
        #[cfg(test)]
        self.painted.set(None);
        true
    }
}
impl SpacerProvider for Media {
    fn has_row_backgrounds(&self, source: &ropey::Rope) -> bool {
        self.panels.current(source)
    }
    fn paint_row_background(
        &self,
        line: usize,
        next: usize,
        area: Bounds<Pixels>,
        em: Pixels,
        w: &mut Window,
    ) {
        self.panels.paint(line, next, area, em, w);
    }
    fn prepare(&self, width: Pixels, height: Pixels, w: &mut Window) -> bool {
        self.hits.borrow_mut().clear();
        self.pictures.clear();
        self.below.borrow_mut().clear();
        let resized = self.geometry.replace(Some((width, height))) != Some((width, height));
        self.cards.prepare(resized, width, height, w)
    }
    fn spacers(&self, lines: Range<usize>, _: &App) -> Vec<Spacer> {
        let Some((width, lh)) = self.geometry.get() else {
            return vec![];
        };
        let mut heights = std::collections::BTreeMap::<usize, f32>::new();
        for i in self.inline.borrow().iter() {
            let extra = i.tile.height + 4. - f32::from(lh);
            if extra > 0. && lines.contains(&i.tile.line) {
                let reserved = heights.entry(i.tile.line).or_default();
                *reserved = reserved.max(extra);
            }
        }
        for tile in self.tiles.borrow().iter() {
            *heights.entry(tile.line).or_default() += tile.fit(width.into()).1 + 4.;
        }
        if self.property_rows.get() != 0 && lines.contains(&0) {
            heights.insert(0, f32::from(lh) * self.property_rows.get() as f32);
        }
        self.cards.heights(&mut heights);
        for (row, _, _) in self.bases.borrow().iter() {
            heights.insert(*row, 374.);
        }
        if let Some(row) = self.audio_row.get() {
            heights.insert(row, 48.);
        }
        if let Some((row, w, h)) = self.video.get() {
            let available = (f32::from(width) - 16.).max(1.).min(w as f32);
            let height = (available * h as f32 / w as f32).clamp(90., 720.);
            heights.insert(row, height + 60.);
        }
        // Painted cards and inline pictures share the same below-line spacer.
        // Reserve their actual height before adding any PDF controls.
        let mut offsets = self.pdf_offsets.borrow_mut();
        offsets.clear();
        for slot in self.pdfs.borrow().iter() {
            let height = heights.entry(slot.row).or_default();
            offsets.entry(slot.row).or_insert(*height);
            *height += slot.height();
        }
        if let Some((line, _, _, height)) = self.footer.borrow().as_ref() {
            *heights.entry(*line).or_default() += f32::from(*height) + 10.;
        }
        heights
            .into_iter()
            .filter(|(line, _)| lines.contains(line))
            .map(|(line, h)| Spacer::below(line, (h / f32::from(lh).max(1.)).ceil() as usize))
            .collect()
    }
    fn element_below(&self, line: usize, cx: &mut App) -> Option<AnyElement> {
        let player = self
            .video
            .get()
            .map(|(row, _, _)| row)
            .filter(|r| *r == line)
            .or_else(|| self.audio_row.get().filter(|r| *r == line))
            .and_then(|_| {
                let (desk, host) = self.player_owner.borrow().clone()?;
                desk.update(cx, |s, cx| match host {
                    PlayerHost::Pane(pane) => s.editor_media_panel(pane, line, cx),
                    PlayerHost::Window(h) => s.window_editor_panel(h, line, cx),
                })
                .ok()
                .flatten()
            });
        let pdfs = {
            let slots = self.pdfs.borrow();
            let start = slots.partition_point(|s| s.row < line);
            let end = slots.partition_point(|s| s.row <= line);
            slots[start..end].to_vec()
        };
        let bases = self.bases.borrow();
        let base = player.or_else(|| {
            bases
                .iter()
                .find(|(r, _, _)| *r == line)
                .and_then(|(_, desk, pane)| {
                    desk.update(cx, |s, cx| s.live_panel(*pane, line, cx))
                        .ok()
                        .flatten()
                })
        });
        let base = if pdfs.is_empty() {
            base
        } else {
            let mut top = self
                .pdf_offsets
                .borrow()
                .get(&line)
                .copied()
                .unwrap_or_default();
            let mut stack = div().relative().size_full().children(base);
            for slot in pdfs {
                let height = slot.height();
                if let Some(panel) = slot.panel(cx) {
                    stack = stack.child(
                        div()
                            .absolute()
                            .top(px(top))
                            .w_full()
                            .h(px(height))
                            .child(panel),
                    );
                }
                top += height;
            }
            Some(stack.into_any_element())
        };
        if let Some((_, desk, owner, _)) = self
            .footer
            .borrow()
            .as_ref()
            .filter(|(r, _, _, _)| *r == line)
            && let Some(panel) = desk
                .update(cx, |s, cx| s.document_panel(*owner, cx))
                .ok()
                .flatten()
        {
            return Some(
                div()
                    .relative()
                    .size_full()
                    .children(base)
                    .child(div().absolute().bottom_0().w_full().child(panel))
                    .into_any_element(),
            );
        }
        base
    }
    fn paint_inline(
        &self,
        line: usize,
        locate: &dyn Fn(usize) -> Option<Bounds<Pixels>>,
        w: &mut Window,
        _cx: &mut App,
    ) {
        #[cfg(all(test, windows))]
        super::smoke::hit_latency::painted(line, locate, w);
        #[cfg(all(test, windows))]
        if line == 0 {
            super::smoke::input_bench::painted();
        }
        let tasks = self.tasks.borrow();
        if let Ok(i) = tasks.binary_search_by_key(&line, |t| t.row) {
            let task = &tasks[i];
            if let Some(start) = locate(task.marker) {
                let height = start.size.height;
                let width = locate(task.marker + 3)
                    .filter(|end| end.top() == start.top() && end.left() > start.left())
                    .map_or(height * 0.65, |end| end.left() - start.left());
                let area = Bounds::new(start.origin, size(width, height));
                let mut hit = crate::live::hover_regions::Rows::default();
                hit.add(line, area.intersect(&w.content_mask().bounds));
                let hover = hit.watch(self.cards.hover_surface.get(), w).is_some();
                reading::task_box::paint(area, task.light, task.done, hover, f32::from(width), w);
            }
        }
        let markers = self.markers.borrow();
        let first = markers.partition_point(|m| m.row < line);
        for m in markers[first..].iter().take_while(|m| m.row == line) {
            if let Some(dot) = &m.dot
                && m.projected.get()
                && let Some(start) = locate(m.range.start)
            {
                let pos = point(
                    start.left(),
                    start.top() + (start.size.height - dot.side) * 0.5,
                );
                let bounds = Bounds::new(pos, size(dot.side, dot.side));
                let area = dot.ink_bounds(bounds);
                let mut hit = crate::live::hover_regions::Rows::default();
                hit.add(line, area.intersect(&w.content_mask().bounds));
                let hover = hit.watch(self.cards.hover_surface.get(), w).is_some();
                let normal = reading::colors::list_marker(m.light, m.folded);
                let color = if hover {
                    reading::colors::color(m.light, "--list-marker-color-hover", normal)
                } else {
                    normal
                };
                dot.paint(bounds, color, w);
            }
        }
        let icons = self.callout_icons.borrow();
        if let Ok(i) = icons.binary_search_by_key(&line, |icon| icon.row) {
            icons[i].paint(locate, w);
        }
        let rules = self.rules.borrow();
        if let Ok(i) = rules.binary_search_by_key(&line, |r| r.row)
            && let Some(width) = self.width()
            && let Some(marker) = locate(rules[i].marker)
            && let Some(origin) = locate(rules[i].line_start)
        {
            let left = marker.left();
            let width = (origin.left() + width - left).max(px(0.));
            let y = marker.top() + marker.size.height * 0.5;
            w.paint_quad(fill(
                Bounds::new(point(left, y), size(width, px(1.))),
                rules[i].color,
            ));
        }
        let images = self.inline.borrow();
        let start = images.partition_point(|i| i.tile.line < line);
        for i in images[start..].iter().take_while(|i| i.tile.line == line) {
            if !i.projected.get() {
                continue;
            }
            let Some(row) = locate(i.range.start) else {
                continue;
            };
            let Some(image) = i.tile.image.upgrade() else {
                continue;
            };
            // Never extend a thumbnail through another visual line of text.
            let fits = self
                .below
                .borrow()
                .get(&line)
                .is_some_and(|top| row.bottom() + px(0.5) >= *top);
            let scale = if fits {
                1.
            } else {
                (f32::from(row.size.height) / i.tile.height).min(1.)
            };
            let sz = size(px(i.tile.width * scale), px(i.tile.height * scale));
            let dest = Bounds::new(
                row.origin
                    + point(
                        (i.advance - sz.width) / 2.,
                        ((row.size.height - sz.height) / 2.).max(px(0.)),
                    ),
                sz,
            );
            if w.paint_image(dest, dest, Default::default(), image, 0, false)
                .is_ok()
            {
                #[cfg(test)]
                i.painted.set(Some(dest));
                self.pictures.record(&i.tile, dest, w);
            }
        }
    }
    fn paint_below(&self, line: usize, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let Some((width, lh)) = self.geometry.get() else {
            return;
        };
        let tiles = self.tiles.borrow();
        let start = tiles.partition_point(|t| t.line < line);
        let mut at = bounds.origin;
        let images = self.inline.borrow();
        let first = images.partition_point(|i| i.tile.line < line);
        let extra = images[first..]
            .iter()
            .take_while(|i| i.tile.line == line)
            .map(|i| px(i.tile.height + 4.) - lh)
            .fold(px(0.), Pixels::max);
        if extra > px(0.) && extra <= bounds.size.height {
            self.below.borrow_mut().insert(line, at.y);
            at.y += extra;
        }
        for tile in tiles[start..].iter().take_while(|t| t.line == line) {
            let (x, y) = tile.fit(width.into());
            let blocks = self.blocks.borrow();
            let block = blocks
                .binary_search_by_key(&line, |b| b.first)
                .ok()
                .map(|j| &blocks[j]);
            let mut dest = Bounds::new(at, size(px(x), px(y)));
            if block.is_some() {
                dest.origin.x += (width - px(x)).max(px(0.)) / 2.;
            }
            if let Some(image) = tile.image.upgrade()
                && w.paint_image(bounds, dest, Default::default(), image, 0, false)
                    .is_ok()
            {
                #[cfg(test)]
                self.painted.set(Some((line, dest.size)));
                self.pictures.record(tile, dest, w);
                if tile.path.is_none()
                    && let Some(b) = block
                {
                    self.hits.borrow_mut().push((dest, b.edit));
                }
            }
            at.y += px(y + 4.);
        }
        self.cards.paint(line, at, width, lh, w, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Tile, Weak};
    #[test]
    fn zoom_requires_the_same_visible_image_and_a_click() {
        use gpui::{Bounds, MouseButton, MouseDownEvent, MouseUpEvent, point, px, size};
        let m = super::Media::default();
        let pos = point(px(50.), px(10.));
        let area = Bounds::new(point(px(30.), px(0.)), size(px(40.), px(20.)));
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: pos,
            click_count: 1,
            ..Default::default()
        };
        let mut up = MouseUpEvent {
            button: MouseButton::Left,
            position: pos,
            click_count: 1,
            modifiers: Default::default(),
        };
        assert!(!m.press_picture(&down));
        m.pictures.areas.borrow_mut().push((area, "А.svg".into()));
        assert!(m.press_picture(&down));
        up.position.x += px(5.);
        assert!(m.release_picture(&up).is_none());
        up.position = pos;
        assert!(m.press_picture(&down));
        m.pictures.areas.borrow_mut()[0].1 = "Б.svg".into();
        assert!(m.release_picture(&up).is_none());
        assert!(m.press_picture(&down));
        m.pictures.areas.borrow_mut()[0].0.origin.y += px(1.);
        assert!(m.release_picture(&up).is_none());
        assert!(m.press_picture(&down));
        assert_eq!(m.release_picture(&up).as_deref(), Some("Б.svg"));
        assert!(m.release_picture(&up).is_none());
    }
    #[test]
    fn fits_without_upscaling_or_distortion() {
        let tile = Tile {
            line: 0,
            image: Weak::new(),
            path: None,
            link: None,
            width: 64.,
            height: 25.6,
        };
        assert_eq!(tile.fit(500.), (64., 25.6));
        assert_eq!(tile.fit(32.), (32., 12.8));
    }
}
