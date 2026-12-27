use super::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Region {
    area: Bounds<Pixels>,
    page: std::sync::Weak<vault::LiveNotes>,
    card: usize,
    row: usize,
    item: Item,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Page(usize),
    Task,
    Link(usize),
    Marker(usize),
}
type Images = std::collections::HashMap<vault::LiveAsset, live_media::Tile>;
type Placed = (Bounds<Pixels>, live_media::Tile);
struct Block {
    images: Vec<Placed>,
    regions: Vec<Region>,
    height: Pixels,
    lines: Vec<(Point<Pixels>, WrappedLine)>,
}
pub(super) enum Action {
    Page { card: usize, from: usize, to: usize },
    Task(vault::Task),
    Marker(vault::LiveMarker, bool),
    Link(String, String, Modifiers),
}

fn runs(row: &vault::LiveRow, base: TextStyle, light: bool) -> Vec<TextRun> {
    let formats = row
        .formats
        .iter()
        .map(|(r, f)| (r.clone(), reading::format_style(*f, light)));
    let link_style = HighlightStyle {
        color: Some(rgb(if light { 0x6034a0 } else { 0xc4a7ff }).into()),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        ..Default::default()
    };
    let links = row
        .links
        .iter()
        .map(|link| (link.range.clone(), link_style));
    let markers = row.markers.iter().map(|m| {
        let style = if matches!(m.kind, vault::LiveMarkerKind::Tag(_)) {
            HighlightStyle {
                background_color: Some(rgba(if light { 0x8866dd22 } else { 0xb899ff33 }).into()),
                underline: None,
                ..link_style
            }
        } else {
            link_style
        };
        (m.range.clone(), style)
    });
    let links = combine_highlights(links, markers);
    let mut runs = Vec::new();
    let mut start = 0;
    for (range, style) in combine_highlights(formats, links) {
        if start < range.start {
            runs.push(base.to_run(range.start - start));
        }
        runs.push(base.clone().highlight(style).to_run(range.len()));
        start = range.end;
    }
    if start < row.text.len() {
        runs.push(base.to_run(row.text.len() - start));
    }
    runs
}

// A byte at a wrap belongs to the next visual row. Intersect each caption
// with each visual row before translating its unwrapped x coordinates.
fn link_areas(
    line: &WrappedLine,
    origin: Point<Pixels>,
    lh: Pixels,
    row: &vault::LiveRow,
) -> Vec<(Item, Bounds<Pixels>)> {
    let mut areas = vec![];
    if row.links.is_empty() && row.markers.is_empty() {
        return areas;
    }
    let layout = &line.unwrapped_layout;
    let mut start = 0;
    let mut y = origin.y;
    for end in line
        .wrap_boundaries()
        .iter()
        .map(|b| line.runs()[b.run_ix].glyphs[b.glyph_ix].index)
        .chain([line.len()])
    {
        let base = layout.x_for_index(start);
        let items = row
            .links
            .iter()
            .enumerate()
            .map(|(i, l)| (Item::Link(i), &l.range))
            .chain(
                row.markers
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (Item::Marker(i), &m.range)),
            );
        for (i, range) in items {
            let l = range.start.max(start);
            let r = range.end.min(end);
            if l >= r {
                continue;
            }
            let left = layout.x_for_index(l);
            let right = layout.x_for_index(r);
            if right > left {
                areas.push((
                    i,
                    Bounds::new(point(origin.x + left - base, y), size(right - left, lh)),
                ));
            }
        }
        start = end;
        y += lh;
    }
    areas
}

// Use the editor's byte-preserving projection for the card too. Recompute
// visual breaks after substituting measured advances so links keep their boxes.
fn place_inline(
    line: &mut WrappedLine,
    runs: &[TextRun],
    row: &vault::LiveRow,
    images: &Images,
    area: Bounds<Pixels>,
    w: &mut Window,
    out: &mut Vec<Placed>,
) {
    let lh = area.size.height;
    let width = area.size.width;
    let inline: Vec<_> = row
        .assets
        .iter()
        .filter_map(|(range, key)| {
            let tile = images.get(key)?;
            let img = live_media::InlineImage::fit_inline(range.clone(), tile.clone());
            (!matches!(key,vault::LiveAsset::Formula(f) if f.kind!=vault::FigureKind::Inline)
                && img.advance <= width
                && img.tile.height <= f32::from(lh))
            .then_some(img)
        })
        .collect();
    if inline.is_empty() {
        return;
    }
    let mut shaped = w
        .text_system()
        .shape_line(line.text.clone(), lh * 0.6, runs, None);
    projection::project(&[], &inline, None, 0, &mut shaped, w);
    if !inline.iter().all(|i| i.projected.get()) {
        return;
    }
    let mut boundaries = Vec::new();
    let mut glyphs = shaped
        .runs
        .iter()
        .enumerate()
        .flat_map(|(run_ix, run)| {
            run.glyphs
                .iter()
                .enumerate()
                .map(move |(glyph_ix, g)| (WrapBoundary { run_ix, glyph_ix }, g))
        })
        .peekable();
    let mut word = None;
    let mut left = px(0.);
    while let Some((at, g)) = glyphs.next() {
        let x = g.position.x;
        if x > left && row.text[..g.index].ends_with(char::is_whitespace) {
            word = Some((at, x));
        }
        let right = glyphs.peek().map_or(shaped.width, |(_, n)| n.position.x);
        if right - left > width && x > left {
            let (boundary, base) = word
                .take()
                .filter(|(_, p)| right - *p <= width)
                .unwrap_or((at, x));
            boundaries.push(boundary);
            left = base;
        }
    }
    **line = Arc::new(WrappedLineLayout {
        unwrapped_layout: (*shaped).clone(),
        wrap_boundaries: boundaries.into_iter().collect(),
        wrap_width: Some(width),
    });
    let mut breaks = line
        .wrap_boundaries()
        .iter()
        .map(|b| line.runs()[b.run_ix].glyphs[b.glyph_ix].index)
        .peekable();
    let mut origin = area.origin;
    for i in inline {
        while let Some(index) = breaks.next_if(|&b| b <= i.range.start) {
            origin.y += lh;
            origin.x = area.origin.x - line.unwrapped_layout.x_for_index(index);
        }
        let sz = size(px(i.tile.width), px(i.tile.height));
        let p = origin
            + point(
                line.unwrapped_layout.x_for_index(i.range.start) + px(3.),
                (lh - sz.height) / 2.,
            );
        out.push((Bounds::new(p, sz), i.tile));
    }
}

type Source = (Arc<vault::LiveNotes>, usize, usize);

#[derive(Default)]
pub(super) struct Cards {
    pub pictures: live_media::PictureHits,
    source: RefCell<Vec<Source>>,
    images: RefCell<Images>,
    #[cfg(test)]
    pub(super) painted_images: Cell<usize>,
    hits: RefCell<Vec<Region>>,
    held: RefCell<Option<(Point<Pixels>, Modifiers, Region)>>,
    light: Cell<bool>,
    ready: Cell<bool>,
    blocks: RefCell<BTreeMap<usize, Vec<Block>>>,
    #[cfg(test)]
    pub(super) painted: Cell<bool>,
}
impl Cards {
    pub(super) fn replace(
        &self,
        source: Vec<Source>,
        light: bool,
        cache: &figures::Cache,
        pictures: &pictures::Cache,
    ) -> bool {
        let mut images = Images::new();
        for (page, index, sheet) in &source {
            for (_, key) in page.cards[*index]
                .page_rows(*sheet)
                .iter()
                .flat_map(|r| &r.assets)
            {
                if !images.contains_key(key)
                    && let Some(tile) = (match key {
                        vault::LiveAsset::Formula(f) => cache.tile(f, 0),
                        vault::LiveAsset::Picture(p) => live_media::Tile::new(0, p, pictures),
                    })
                {
                    images.insert(key.clone(), tile);
                }
            }
        }
        let mut current = self.images.borrow_mut();
        let mut old = self.source.borrow_mut();
        if current.len() == images.len()
            && images
                .iter()
                .all(|(f, t)| current.get(f).is_some_and(|c| t.image.ptr_eq(&c.image)))
            && self.light.get() == light
            && old.len() == source.len()
            && old
                .iter()
                .zip(&source)
                .all(|((a, i, p), (b, j, q))| i == j && p == q && Arc::ptr_eq(a, b))
        {
            return false;
        }
        self.hits.borrow_mut().clear();
        self.held.borrow_mut().take();
        self.light.set(light);
        *current = images;
        *old = source;
        self.ready.set(false);
        #[cfg(test)]
        self.painted.set(false);
        true
    }
    pub(super) fn prepare(&self, resized: bool, width: Pixels, lh: Pixels, w: &mut Window) -> bool {
        #[cfg(test)]
        self.painted_images.set(0);
        self.pictures.areas.borrow_mut().clear();
        // A prepaint can move or clip a spacer without changing its measured size.
        self.hits.borrow_mut().clear();
        if self.ready.replace(true) && !resized {
            return false;
        }
        let mut blocks = self.blocks.borrow_mut();
        blocks.clear();
        let style = w.text_style();
        let light = self.light.get();
        for (page, index, sheet) in self.source.borrow().iter() {
            let card = &page.cards[*index];
            let mut y = px(6.);
            let mut placed = vec![];
            let mut lines = vec![];
            let mut regions = vec![];
            let controls = |w: &Window,
                            y: Pixels,
                            lines: &mut Vec<(Point<Pixels>, WrappedLine)>,
                            regions: &mut Vec<Region>| {
                let count = card.page_count();
                if count < 2 {
                    return y;
                }
                let compact = width < px(248.);
                let mut label = style.clone();
                let button = (width * 0.32).min(px(82.));
                let middle = (width - button * 2.).max(px(1.));
                let current = *sheet;
                let entries = [
                    (
                        px(0.),
                        button,
                        if compact { "‹" } else { "‹ Назад" }.to_owned(),
                        current.checked_sub(1),
                    ),
                    (button, middle, format!("{} / {}", current + 1, count), None),
                    (
                        button + middle,
                        button,
                        if compact { "›" } else { "Далее ›" }.to_owned(),
                        (current + 1 < count).then_some(current + 1),
                    ),
                ];
                for (x, space, text, destination) in entries {
                    let enabled = destination.is_some();
                    label.color = rgb(match (light, enabled) {
                        (true, true) => 0x653893,
                        (true, false) => 0x867f90,
                        (false, true) => 0xc9adff,
                        (false, false) => 0x98939e,
                    })
                    .into();
                    let run = label.to_run(text.len());
                    let font = (lh * 0.55)
                        .min(space / (text.chars().count() as f32 * 0.63))
                        .max(px(1.));
                    if let Ok(shaped) =
                        w.text_system()
                            .shape_text(text.into(), font, &[run], None, None)
                    {
                        for line in shaped {
                            let dx = ((space - line.size(lh).width) * 0.5).max(px(0.));
                            lines.push((point(x + dx, y), line));
                        }
                    }
                    if let Some(to) = destination {
                        regions.push(Region {
                            area: Bounds::new(point(x, y), size(space, lh)),
                            page: Arc::downgrade(page),
                            card: *index,
                            row: card.page_start(current),
                            item: Item::Page(to),
                        });
                    }
                }
                y + lh + px(4.)
            };
            y = controls(w, y, &mut lines, &mut regions);
            for (relative, row) in card.page_rows(*sheet).iter().enumerate() {
                let row_index = card.page_start(*sheet) + relative;
                let x = px(12. + row.depth as f32 * 10.).min(width * 0.4);
                let available = (width - x - px(8.)).max(px(1.));
                let images = self.images.borrow();
                if let [(r, f)] = row.assets.as_slice()
                    && !matches!(f,vault::LiveAsset::Formula(fig) if fig.kind==vault::FigureKind::Inline)
                    && r.start == 0
                    && r.end == row.text.len()
                    && let Some(tile) = images.get(f)
                {
                    let scale = (f32::from(available) / tile.width)
                        .min(1.)
                        .min(480. / tile.height);
                    let sz = size(px(tile.width * scale), px(tile.height * scale));
                    let dest = Bounds::new(point(x + (available - sz.width) / 2., y + px(3.)), sz);
                    placed.push((dest, tile.clone()));
                    y += sz.height + px(6.);
                    continue;
                }
                let mut run = style.clone();
                run.color = rgb(match (light, row.heading) {
                    (true, true) => 0x653893,
                    (true, false) => 0x403e47,
                    (false, true) => 0xc9adff,
                    (false, false) => 0xd2d0d7,
                })
                .into();
                if row.heading {
                    run.font_weight = FontWeight::BOLD;
                }
                let runs = runs(row, run, light);
                if let Ok(shaped) = w.text_system().shape_text(
                    row.text.clone().into(),
                    lh * 0.6,
                    &runs,
                    Some(available),
                    None,
                ) {
                    if row.task.is_some() && !shaped.is_empty() {
                        regions.push(Region {
                            area: Bounds::new(point(x - px(3.), y), size(lh * 0.8, lh)),
                            page: Arc::downgrade(page),
                            card: *index,
                            row: row_index,
                            item: Item::Task,
                        });
                    }
                    for mut l in shaped {
                        if !row.assets.is_empty() && l.len() == row.text.len() {
                            place_inline(
                                &mut l,
                                &runs,
                                row,
                                &images,
                                Bounds::new(point(x, y), size(available, lh)),
                                w,
                                &mut placed,
                            );
                        }
                        for (item, area) in link_areas(&l, point(x, y), lh, row) {
                            regions.push(Region {
                                area,
                                page: Arc::downgrade(page),
                                card: *index,
                                row: row_index,
                                item,
                            });
                        }
                        let h = l.size(lh).height;
                        lines.push((point(x, y), l));
                        y += h;
                    }
                }
            }
            if y > lh * 8. {
                y = controls(w, y, &mut lines, &mut regions);
            }
            blocks.entry(card.line).or_default().push(Block {
                images: placed,
                regions,
                height: y + px(6.),
                lines,
            });
        }
        true
    }
    #[cfg(test)]
    pub(super) fn figures_verified(&self, light: bool) -> bool {
        let blocks = self.blocks.borrow();
        self.light.get() == light
            && blocks.values().flatten().any(|b| {
                b.images.len() == 6
                    && b.images[..4]
                        .windows(2)
                        .all(|pair| pair[0].0.bottom() <= pair[1].0.top())
                    && b.images[4].0.size == size(px(80.), px(56.))
                    && b.images[5].0.size.height <= px(18.)
            })
    }
    #[cfg(test)]
    pub(super) fn first_task(&self) -> Option<Point<Pixels>> {
        self.hits
            .borrow()
            .iter()
            .find(|h| h.item == Item::Task)
            .map(|h| h.area.center())
    }
    #[cfg(test)]
    pub(super) fn last_link(&self) -> Option<Point<Pixels>> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|h| matches!(h.item, Item::Link(_)))
            .map(|h| h.area.center())
    }
    pub(super) fn link_at(
        &self,
        position: Point<Pixels>,
    ) -> Option<(vault::PreviewTarget, preview::CardAnchor)> {
        let hits = self.hits.borrow();
        let hit = hits.iter().find(|h| h.area.contains(&position))?;
        let Item::Link(index) = hit.item else {
            return None;
        };
        let page = hit.page.upgrade()?;
        let link = page
            .cards
            .get(hit.card)?
            .rows
            .get(hit.row)?
            .links
            .get(index)?;
        Some((
            vault::PreviewTarget::Link(link.from.clone(), link.target.clone()),
            (
                hit.page.clone(),
                hit.card,
                page.cards[hit.card].row_page(hit.row)?,
            ),
        ))
    }

    pub(super) fn press(&self, ev: &MouseDownEvent) -> bool {
        self.held.borrow_mut().take();
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || (ev.modifiers.alt || ev.modifiers.shift)
                && !(ev.modifiers.shift && (ev.modifiers.control || ev.modifiers.platform))
        {
            return false;
        }
        let hits = self.hits.borrow();
        let Some(hit) = hits.iter().find(|h| h.area.contains(&ev.position)) else {
            return false;
        };
        if matches!(hit.item, Item::Task | Item::Page(_)) && ev.modifiers != Modifiers::default() {
            return false;
        }
        self.held
            .replace(Some((ev.position, ev.modifiers, hit.clone())));
        true
    }
    pub(super) fn release(&self, ev: &MouseUpEvent) -> Option<(Arc<vault::LiveNotes>, Action)> {
        let (point, modifiers, down) = self.held.borrow_mut().take()?;
        if ev.button != MouseButton::Left
            || ev.modifiers != modifiers
            || (ev.position.x - point.x).abs() > px(3.)
            || (ev.position.y - point.y).abs() > px(3.)
        {
            return None;
        }
        if !self.hits.borrow().iter().any(|up| {
            up.card == down.card
                && up.item == down.item
                && up.row == down.row
                && up.page.ptr_eq(&down.page)
                && up.area == down.area
                && up.area.contains(&ev.position)
        }) {
            return None;
        }
        let page = down.page.upgrade()?;
        let row = &page.cards[down.card].rows[down.row];
        let action = match down.item {
            Item::Page(to) => Action::Page {
                card: down.card,
                from: page.cards[down.card].row_page(down.row)?,
                to,
            },
            Item::Link(i) => {
                let link = &row.links[i];
                Action::Link(link.from.clone(), link.target.clone(), modifiers)
            }
            Item::Task => Action::Task(row.task.clone()?),
            Item::Marker(i) => Action::Marker(
                row.markers.get(i)?.clone(),
                modifiers.control || modifiers.platform,
            ),
        };
        Some((page, action))
    }
    pub(super) fn heights(&self, heights: &mut BTreeMap<usize, f32>) {
        for (&line, blocks) in self.blocks.borrow().iter() {
            for block in blocks {
                *heights.entry(line).or_default() += f32::from(block.height) + 4.;
            }
        }
    }
    pub(super) fn paint(
        &self,
        line: usize,
        mut at: Point<Pixels>,
        width: Pixels,
        lh: Pixels,
        w: &mut Window,
        cx: &mut App,
    ) {
        let blocks = self.blocks.borrow();
        let Some(blocks) = blocks.get(&line) else {
            return;
        };
        let light = self.light.get();
        for block in blocks {
            let bounds = Bounds::new(at, size(width, block.height));
            w.with_content_mask(Some(ContentMask { bounds }), |w| {
                w.paint_quad(
                    fill(bounds, rgb(if light { 0xf6f5f9 } else { 0x28272d })).corner_radii(px(4.)),
                );
                w.paint_quad(fill(
                    Bounds::new(at, size(px(3.), block.height)),
                    rgb(if light { 0x8364b2 } else { 0x9476c6 }),
                ));
                for (offset, shaped) in &block.lines {
                    let _ = shaped.paint_background(at + *offset, lh, TextAlign::Left, None, w, cx);
                }
                for (relative, tile) in &block.images {
                    let dest = Bounds::new(at + relative.origin, relative.size);
                    if let Some(image) = tile.image.upgrade()
                        && w.paint_image(bounds, dest, Default::default(), image, 0, false)
                            .is_ok()
                    {
                        #[cfg(test)]
                        self.painted_images.set(self.painted_images.get() + 1);
                        self.pictures.record(tile, dest, w);
                    }
                }
                for region in &block.regions {
                    let mut visible = region.clone();
                    visible.area.origin += at;
                    visible.area = visible.area.intersect(&w.content_mask().bounds);
                    if visible.area.size.width > px(0.) && visible.area.size.height > px(0.) {
                        if visible.area.contains(&w.mouse_position()) {
                            w.paint_quad(fill(visible.area, rgba(0x9e81ef44)).corner_radii(px(3.)));
                        }
                        self.hits.borrow_mut().push(visible);
                    }
                }
                for (offset, shaped) in &block.lines {
                    if shaped
                        .paint(at + *offset, lh, TextAlign::Left, None, w, cx)
                        .is_ok()
                    {
                        #[cfg(test)]
                        self.painted.set(true);
                    }
                }
            });
            at.y += block.height + px(4.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::runs;
    use gpui::{FontStyle, FontWeight, TextStyle, rgb};

    #[test]
    fn link_style_composes_with_markdown_in_both_themes() {
        let row = vault::LiveRow {
            continuation: false,
            markers: vec![],
            assets: vec![],
            text: "Ж ссылка!".into(),
            heading: false,
            depth: 0,
            task: None,
            links: vec![vault::LiveLink {
                range: 3..15,
                from: "A.md".into(),
                target: "B".into(),
            }],
            formats: vec![
                (0..15, vault::Format::Strong),
                (3..15, vault::Format::Emphasis),
                (3..15, vault::Format::Highlight),
                (3..15, vault::Format::Strike),
                (15..16, vault::Format::Code),
            ],
        };
        for light in [false, true] {
            let runs = runs(&row, TextStyle::default(), light);
            assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), [3, 12, 1]);
            assert!(runs[0].underline.is_none());
            let link = &runs[1];
            assert_eq!(link.font.weight, FontWeight::BOLD);
            assert_eq!(link.font.style, FontStyle::Italic);
            assert!(link.underline.is_some() && link.strikethrough.is_some());
            assert_eq!(
                link.background_color,
                Some(rgb(if light { 0xffec94 } else { 0x65521b }).into())
            );
            assert!(runs[2].underline.is_none() && runs[2].background_color.is_some());
            assert_ne!(runs[2].background_color, link.background_color);
        }
    }
}
