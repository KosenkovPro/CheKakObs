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
    pub(super) embeds: Arc<Vec<(usize, Range<usize>, String)>>,
    pub(super) notes: Option<Arc<vault::LiveNotes>>,
    pub(super) notes_generation: u64,
    // Source bytes distinguish repeated embeds even within one editor line.
    pub(super) card_pages: std::collections::BTreeMap<usize, usize>,
    pub(super) checking: bool,
    pub(super) rebuild: bool,
    vault: Weak<vault::Vault>,
    from: String,
    pub(super) hidden_pages: std::collections::BTreeMap<usize, u32>,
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
                let after = text[r.end..].trim_start_matches([' ', '\t', '\r']);
                (before.is_empty() || before.ends_with('\n'))
                    && (after.is_empty() || after.starts_with('\n'))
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
        self.hidden_pages.clear();
        self.pdfs = self
            .embeds
            .iter()
            .filter(|(_, r, _)| self.standalone.contains(&r.start))
            .filter_map(|(row, r, raw)| {
                Some((
                    *row,
                    r.clone(),
                    v.pdf_embed(from, self.resolved_embeds.get(&r.start).unwrap_or(raw))?,
                ))
            })
            .collect();
        self.pictures = self
            .embeds
            .iter()
            .filter_map(|(line, r, raw)| {
                let row = tables
                    .binary_search_by_key(line, |row| row.row)
                    .ok()
                    .map(|i| &tables[i]);
                let picture = v
                    .picture_at(
                        from,
                        self.resolved_embeds.get(&r.start).unwrap_or(raw),
                        r,
                        row,
                    )?
                    .ok()?;
                Some((*line, r.clone(), picture))
            })
            .take(256)
            .collect();
    }
}

#[derive(Clone)]
pub(super) struct Tile {
    pub(super) line: usize,
    pub path: Option<Arc<str>>,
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
}
impl PictureHits {
    pub fn record(&self, tile: &Tile, dest: Bounds<Pixels>, w: &Window) {
        if let Some(path) = &tile.path {
            let area = dest.intersect(&w.content_mask().bounds);
            if area.size.width > px(0.) && area.size.height > px(0.) {
                self.areas.borrow_mut().push((area, path.clone()));
            }
        }
    }
    fn at(&self, pos: Point<Pixels>) -> Option<(Bounds<Pixels>, Arc<str>)> {
        self.areas
            .borrow()
            .iter()
            .find(|(area, _)| area.contains(&pos))
            .cloned()
    }
}
struct PicturePress {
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
    pub pdfs: RefCell<Vec<std::rc::Rc<live::pdfs::Slot>>>,
    pub media_press: RefCell<Option<live::video::Press>>,
    pub audio_row: Cell<Option<usize>>,
    pub video: Cell<Option<(usize, u32, u32)>>,
    pub player_owner: RefCell<Option<(WeakEntity<Desk>, PlayerHost)>>,
    pub footer: RefCell<Option<(usize, WeakEntity<Desk>, EntityId)>>,
    pub bases: RefCell<Vec<(usize, WeakEntity<Desk>, bases::Host)>>,
    pub pictures: PictureHits,
    picture_press: RefCell<Option<PicturePress>>,
    pub(super) cards: live_cards::Cards,
    pub(super) property_rows: Cell<usize>,
    pub(super) property_scroll: ScrollHandle,
    pub blocks: RefCell<Vec<Block>>,
    pub hits: RefCell<Vec<(Bounds<Pixels>, usize)>>,
    pub pressed: Cell<Option<(Point<Pixels>, usize)>>,
    pub inline: RefCell<Vec<InlineImage>>,
    tiles: RefCell<Vec<Tile>>,
    geometry: Cell<Option<(Pixels, Pixels)>>,
    // The spacer follows the last visual fragment, even when a row wraps.
    below: RefCell<std::collections::BTreeMap<usize, Pixels>>,
    #[cfg(test)]
    pub(super) painted: Cell<Option<(usize, Size<Pixels>)>>,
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
    pub fn press_picture(&self, ev: &MouseDownEvent) -> bool {
        self.picture_press.borrow_mut().take();
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || ev.modifiers != Modifiers::default()
        {
            return false;
        }
        let Some(target) = self.picture_at(ev.position) else {
            return false;
        };
        self.picture_press.replace(Some(PicturePress {
            pos: ev.position,
            target,
        }));
        true
    }
    pub fn release_picture(&self, ev: &MouseUpEvent) -> Option<String> {
        let down = self.picture_press.borrow_mut().take()?;
        (ev.button == MouseButton::Left
            && ev.modifiers == Modifiers::default()
            && (ev.position.x - down.pos.x).abs() <= px(3.)
            && (ev.position.y - down.pos.y).abs() <= px(3.)
            && self.picture_at(ev.position).as_ref() == Some(&down.target))
        .then(|| down.target.1.to_string())
    }
    pub fn hit(&self, pos: Point<Pixels>) -> Option<usize> {
        self.hits
            .borrow()
            .iter()
            .find(|(b, _)| b.contains(&pos))
            .map(|(_, at)| *at)
    }
    pub fn reset_source(&self) {
        self.pdfs.borrow_mut().clear();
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
    fn prepare(&self, width: Pixels, height: Pixels, w: &mut Window) -> bool {
        self.hits.borrow_mut().clear();
        self.pictures.areas.borrow_mut().clear();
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
        for slot in self.pdfs.borrow().iter() {
            heights.insert(slot.row, slot.height());
        }
        if let Some(row) = self.audio_row.get() {
            heights.insert(row, 48.);
        }
        if let Some((row, w, h)) = self.video.get() {
            let available = (f32::from(width) - 16.).max(1.).min(w as f32);
            let height = (available * h as f32 / w as f32).clamp(90., 720.);
            heights.insert(row, height + 60.);
        }
        if let Some((line, _, _)) = self.footer.borrow().as_ref() {
            *heights.entry(*line).or_default() += backlinks::FOOTER_HEIGHT + 10.;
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
        let pdf = {
            let slots = self.pdfs.borrow();
            slots
                .binary_search_by_key(&line, |s| s.row)
                .ok()
                .map(|i| slots[i].clone())
        };
        let bases = self.bases.borrow();
        let base = player
            .or_else(|| pdf.and_then(|slot| slot.panel(cx)))
            .or_else(|| {
                bases
                    .iter()
                    .find(|(r, _, _)| *r == line)
                    .and_then(|(_, desk, pane)| {
                        desk.update(cx, |s, cx| s.live_panel(*pane, line, cx))
                            .ok()
                            .flatten()
                    })
            });
        if let Some((_, desk, owner)) = self.footer.borrow().as_ref().filter(|(r, _, _)| *r == line)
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
            width: 64.,
            height: 25.6,
        };
        assert_eq!(tile.fit(500.), (64., 25.6));
        assert_eq!(tile.fit(32.), (32., 12.8));
    }
}
