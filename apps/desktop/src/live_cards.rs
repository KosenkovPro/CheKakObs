#[path = "live_card_table.rs"]
mod table;
use super::*;
use crate::reading::colors;
use crate::reading::source::Action as SourceAction;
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
    Source,
    Text {
        block: usize,
        line: usize,
        start: usize,
        end: usize,
        clipped: Pixels,
    },
    Edit,
    MediaContext,
    Cell(usize),
    CopyCode,
    Fold,
}
type Images = std::collections::HashMap<vault::LiveAsset, live_media::Tile>;
type Placed = (Bounds<Pixels>, live_media::Tile);
struct Block {
    patterns: Vec<(Bounds<Pixels>, colors::Pattern)>,
    tasks: Vec<(Bounds<Pixels>, bool)>,
    table_bands: Vec<table::Band>,
    table_rules: Vec<(Bounds<Pixels>, Rgba)>,
    code_bands: Vec<Bounds<Pixels>>,
    rules: Vec<Bounds<Pixels>>,
    bullets: Vec<(Bounds<Pixels>, reading::lists::Bullet, Rgba)>,
    dividers: Vec<Bounds<Pixels>>,
    panels: Vec<(Bounds<Pixels>, Rgba, colors::CalloutBorder)>,
    images: Vec<Placed>,
    icons: Vec<(Bounds<Pixels>, vault::theme_colors::CalloutIcon, Rgba)>,
    regions: Vec<Region>,
    height: Pixels,
    lines: Vec<(Point<Pixels>, WrappedLine, Pixels)>,
}
pub(crate) enum Destination {
    Tag(String),
    Source(u32, SourceAction),
}

pub(crate) struct Target {
    pub origin: Arc<vault::ReadingOrigin>,
    pub kind: Destination,
    pub code: Option<Arc<str>>,
    pub table: Option<(std::ops::Range<usize>, Arc<str>)>,
}

impl Target {
    pub fn source(line: &vault::LiveRow, action: SourceAction) -> Option<Self> {
        let (origin, row) = line.source.as_ref()?;
        Some(Self {
            origin: origin.clone(),
            table: line
                .table
                .as_ref()
                .map(|t| (t.original.source.clone(), t.raw.clone())),
            code: match action {
                SourceAction::CopyFormula(i) => Some(
                    crate::reading::source::card_formulas(line)
                        .nth(i)?
                        .source
                        .clone(),
                ),
                _ => line.code.as_ref().map(|c| c.contents.clone()),
            },
            kind: Destination::Source(*row, action),
        })
    }
}

impl From<&vault::LiveMarker> for Target {
    fn from(marker: &vault::LiveMarker) -> Self {
        let kind = match &marker.kind {
            vault::LiveMarkerKind::Tag(tag) => Destination::Tag(tag.clone()),
            vault::LiveMarkerKind::Footnote { row, .. } => {
                Destination::Source(*row, SourceAction::Jump)
            }
        };
        Self {
            origin: marker.origin.clone(),
            code: None,
            table: None,
            kind,
        }
    }
}

pub(super) enum Action {
    Fold {
        card: usize,
        row: usize,
        collapsed: bool,
        nested: bool,
    },
    Page {
        card: usize,
        from: usize,
        to: usize,
    },
    Picture(String),
    Task(vault::Task),
    Marker(Target, bool),
    Link(String, String, Modifiers),
}

fn runs(
    row: &vault::LiveRow,
    base: TextStyle,
    light: bool,
    index: Option<&Vault>,
    em: f32,
    patterns: &mut Vec<Option<colors::Pattern>>,
) -> Vec<TextRun> {
    let formats = row.formats.iter().map(|(r, f)| {
        (
            r.clone(),
            reading::format_with_weight(*f, light, base.font_weight),
        )
    });
    let link_style = HighlightStyle {
        color: Some(rgb(if light { 0x6034a0 } else { 0xc4a7ff }).into()),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        ..Default::default()
    };
    let links = row.links.iter().map(|link| {
        let (style, pattern) = colors::link_style(
            light,
            &link.target,
            index.map(|v| (v, link.from.as_str())),
            rgb(if light { 0x6034a0 } else { 0xc4a7ff }),
            false,
            true,
            em,
        );
        patterns.push(pattern);
        (link.range.clone(), style)
    });
    let markers = row.markers.iter().map(|m| {
        let style = if matches!(m.kind, vault::LiveMarkerKind::Tag(_)) {
            HighlightStyle {
                color: colors::get(light, "--tag-color")
                    .map(Into::into)
                    .or(link_style.color),
                background_color: Some(
                    colors::color(
                        light,
                        "--tag-background",
                        rgba(if light { 0x8866dd22 } else { 0xb899ff33 }),
                    )
                    .into(),
                ),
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
    let code = syntax::styles(row.code.as_ref(), &row.text, 0, light);
    for (range, style) in combine_highlights(code, combine_highlights(formats, links)) {
        if start < range.start {
            runs.push(base.to_run(range.start - start));
        }
        runs.push(base.clone().highlight(style).to_run(range.len()));
        start = range.end;
    }
    if start < row.text.len() {
        runs.push(base.to_run(row.text.len() - start));
    }
    reading::inline_code::apply(&mut runs, &row.formats, row.text.len());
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
    let mut shaped = w.text_system().shape_line(
        line.text.clone(),
        line.unwrapped_layout.font_size,
        runs,
        None,
    );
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
    has_tasks: Cell<bool>,
    pub(crate) hover_surface: Cell<Option<HitboxId>>,
    source: RefCell<Vec<Source>>,
    images: RefCell<Images>,
    #[cfg(test)]
    pub(super) painted_images: Cell<usize>,
    hits: RefCell<Vec<Region>>,
    held: RefCell<Option<(Point<Pixels>, Modifiers, Region)>>,
    light: Cell<bool>,
    guides: Cell<bool>,
    palette_version: Cell<u64>,
    link_index: RefCell<std::sync::Weak<Vault>>,
    ready: Cell<bool>,
    blocks: RefCell<BTreeMap<usize, Vec<Block>>>,
    #[cfg(test)]
    pub(super) painted: Cell<bool>,
}
impl Cards {
    pub(super) fn has_task_boxes(&self) -> bool {
        self.has_tasks.get()
    }

    pub(super) fn replace(
        &self,
        source: Vec<Source>,
        index: &Arc<Vault>,
        light: bool,
        guides: bool,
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
        let links = if colors::styles_missing(light) {
            Arc::downgrade(index)
        } else {
            std::sync::Weak::new()
        };
        let mut current = self.images.borrow_mut();
        let mut old = self.source.borrow_mut();
        if current.len() == images.len()
            && images
                .iter()
                .all(|(f, t)| current.get(f).is_some_and(|c| t.image.ptr_eq(&c.image)))
            && self.light.get() == light
            && self.guides.get() == guides
            && self.palette_version.get() == colors::version()
            && self.link_index.borrow().ptr_eq(&links)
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
        self.guides.set(guides);
        self.palette_version.set(colors::version());
        self.link_index.replace(links);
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
        self.pictures.clear();
        // A prepaint can move or clip a spacer without changing its measured size.
        self.hits.borrow_mut().clear();
        if self.ready.replace(true) && !resized {
            return false;
        }
        let link_index = self.link_index.borrow().upgrade();
        let mut blocks = self.blocks.borrow_mut();
        blocks.clear();
        self.has_tasks.set(false);
        let style = w.text_style();
        // Keep the original card scale (90% of the editor font) independent
        // of the user-selected vertical distance between baselines.
        let unit = style.font_size.to_pixels(w.rem_size()) * 1.5;
        let light = self.light.get();
        for (page, index, sheet) in self.source.borrow().iter() {
            let card = &page.cards[*index];
            let mut y = px(6.);
            let mut placed = vec![];
            let mut icons = vec![];
            let mut panels = vec![];
            let mut tasks = Vec::new();
            let mut table_bands = vec![];
            let mut table_rules = vec![];
            let mut code_bands = vec![];
            let mut rules = vec![];
            let mut patterns = Vec::new();
            let mut bullets = vec![];
            let mut dividers = vec![];
            let mut lines = vec![];
            let mut regions = vec![];
            let controls = |w: &Window,
                            y: Pixels,
                            lines: &mut Vec<(Point<Pixels>, WrappedLine, Pixels)>,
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
                    let font = (unit * 0.55)
                        .min(space / (text.chars().count() as f32 * 0.63))
                        .max(px(1.));
                    if let Ok(shaped) =
                        w.text_system()
                            .shape_text(text.into(), font, &[run], None, None)
                    {
                        for line in shaped {
                            let dx = ((space - line.size(lh).width) * 0.5).max(px(0.));
                            lines.push((point(x + dx, y), line, lh));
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
            let rows = card.page_rows(*sheet);
            let mut columns = table::Columns::default();
            for (relative, row) in rows.iter().enumerate() {
                let row_index = card.page_start(*sheet) + relative;
                let scale = if row.heading {
                    let em = f32::from(unit) * 0.6;
                    if !row.continuation
                        && row.layout.heading_rows.is_none_or(|(first, _)| {
                            row.source
                                .as_ref()
                                .is_none_or(|(_, source)| *source == first)
                        })
                    {
                        y +=
                            px(reading::lists::heading_gap(colors::tasks(light), em).unwrap_or(5.));
                    }
                    colors::tasks(light)
                        .heading_size(row.heading_level, em)
                        .map_or_else(
                            || reading::lists::heading_scale(row.heading_level),
                            |size| size / em,
                        )
                } else {
                    1.
                };
                let unit = unit * scale;
                let layout = row.layout;
                let list_style = colors::tasks(light);
                let lh = if row.heading {
                    let font = unit * 0.6;
                    list_style
                        .heading_line_height(row.heading_level, f32::from(font))
                        .map_or(lh * scale, |ratio| font * ratio)
                } else {
                    lh
                };
                let em = f32::from(unit) * 0.58;
                if layout.marker.is_some() && !row.continuation {
                    y += px(reading::lists::spacing(list_style, em));
                }
                let stride = reading::lists::step(list_style, em, 18.);
                let custom_fold = list_style.folding_offset(em).map(px);
                let fold_width = custom_fold.unwrap_or(lh * 0.72);
                let guide_shift = fold_width - lh * 0.72;
                let list_indent = layout.list_depth.saturating_sub(1).min(12) as f32 * stride;
                let plain_indent = lh * (layout.indent_columns.unwrap_or(0).min(48) as f32 * 0.29);
                let mut x = (px(12. + row.depth as f32 * 10. + list_indent) + plain_indent)
                    .min(width * 0.4);
                let top = y;
                let guide_start = rules.len();
                let panel_start = panels.len();
                if self.guides.get() {
                    let origin = px(12. + row.depth as f32 * 10.) + guide_shift;
                    let mut columns = layout.plain_guides;
                    while columns != 0 {
                        let at = columns.trailing_zeros();
                        columns &= columns - 1;
                        let left = origin + lh * (0.32 + at as f32 * 0.29);
                        if left < x + guide_shift {
                            rules.push(Bounds::new(point(left, top), size(px(1.), px(0.))));
                        }
                    }
                    for level in 0..layout.list_depth.saturating_sub(1).min(12) {
                        let left = origin + px(stride * level as f32) + lh * 0.86;
                        if stride > 0. && left < x + guide_shift {
                            rules.push(Bounds::new(point(left, top), size(px(1.), px(0.))));
                        }
                    }
                }
                let quotes = layout
                    .quotes
                    .saturating_sub(row.callout.as_ref().map_or(0, |p| p.level + 1));
                let guide = rgb(if light { 0xb4a8cc } else { 0x685b80 });
                let quote = (quotes > 0 && row.callout.is_none()).then(|| {
                    colors::quote(light, em, colors::color(light, "--text-accent", guide))
                });
                for level in 0..quotes.min(8) {
                    if x >= width * 0.48 {
                        break;
                    }
                    // Callouts own their typography and background. Keep nested
                    // guides separate from list rules, even for one-pixel borders.
                    let thickness = quote.map_or(2., |q| q.width);
                    panels.push((
                        Bounds::new(
                            point(x, top),
                            size((width - x - px(4.)).max(px(0.)), px(0.)),
                        ),
                        quote
                            .filter(|_| level == 0)
                            .map_or(rgba(0), |q| q.background),
                        colors::CalloutBorder {
                            widths: [0., 0., 0., thickness],
                            color: quote.map_or(guide, |q| q.border),
                        },
                    ));
                    x += px(thickness + 8.);
                }
                let mut title = None;
                let mut inset_right = px(0.);
                let mut inset_bottom = px(0.);
                if let Some(panel) = &row.callout {
                    x = (x + px(14.) * panel.level.min(8) as f32).min(width * 0.4);
                    let color = reading::callout_color(panel.kind, &panel.identifier, light);
                    let same = |index: usize| {
                        rows.get(index)
                            .and_then(|r| r.callout.as_ref())
                            .is_some_and(|other| other.same_block(panel))
                    };
                    let border = colors::callout_border(
                        light,
                        &panel.identifier,
                        color,
                        f32::from(lh) * 0.6,
                    )
                    .row(relative == 0 || !same(relative - 1), !same(relative + 1));
                    panels.push((
                        Bounds::new(
                            point(x, top),
                            size((width - x - px(4.)).max(px(0.)), px(0.)),
                        ),
                        Rgba { a: 0.105, ..color },
                        border,
                    ));
                    y += px(border.widths[0]);
                    inset_right = px(border.widths[1]);
                    inset_bottom = px(border.widths[2]);
                    x += px(9.).max(px(border.widths[3] + 3.));
                    if panel.header {
                        title = Some(color);
                        if !row.continuation {
                            let arrow = match card.collapsed(row_index) {
                                Some(true) => " ▸",
                                Some(false) => " ▾",
                                None => "",
                            };
                            let icon_start = x;
                            let side = lh * 0.66;
                            let asset = colors::callout_icon(light, &panel.identifier, panel.kind);
                            icons.push((
                                Bounds::new(point(x, y + (lh - side) * 0.5), size(side, side)),
                                asset,
                                color,
                            ));
                            x += side + px(5.);
                            let label = arrow.to_owned();
                            let mut icon = style.clone();
                            icon.color = color.into();
                            let run = icon.to_run(label.len());
                            if !arrow.is_empty()
                                && let Ok(shaped) = w.text_system().shape_text(
                                    label.into(),
                                    unit * 0.61,
                                    &[run],
                                    None,
                                    None,
                                )
                            {
                                for l in shaped {
                                    let span = l.size(lh).width + px(6.);
                                    regions.push(Region {
                                        area: Bounds::new(
                                            point(icon_start, y),
                                            size(x - icon_start + span, lh),
                                        ),
                                        page: Arc::downgrade(page),
                                        card: *index,
                                        row: row_index,
                                        item: Item::Fold,
                                    });
                                    lines.push((point(x, y), l, lh));
                                    x += span;
                                }
                            }
                        }
                    }
                }
                if layout.list_depth > 0 || layout.indent_columns.is_some() || row.heading {
                    let mut style = style.clone();
                    style.color = if layout.list_depth > 0 {
                        colors::list_marker(light, card.collapsed(row_index).unwrap_or(false))
                            .into()
                    } else {
                        rgb(if light { 0x656571 } else { 0xaaaab4 }).into()
                    };
                    let shape = |text: String| {
                        let run = style.to_run(text.len());
                        w.text_system()
                            .shape_text(text.into(), unit * 0.58, &[run], None, None)
                            .ok()?
                            .into_iter()
                            .next()
                    };
                    if layout.fold_end.is_some()
                        && let Some(closed) = card.collapsed(row_index)
                        && let Some(arrow) = shape(if closed { "▸".into() } else { "▾".into() })
                    {
                        let inset = custom_fold.map_or(px(0.), |width| {
                            ((width - arrow.size(lh).width) * 0.5).max(px(0.))
                        });
                        lines.push((point(x + inset, y), arrow, lh));
                        regions.push(Region {
                            area: Bounds::new(point(x, y), size(fold_width, lh)),
                            page: Arc::downgrade(page),
                            card: *index,
                            row: row_index,
                            item: Item::Fold,
                        });
                    }
                    x += fold_width;
                    if layout.list_depth > 0 && !row.heading && row.task.is_none() {
                        let marker = reading::lists::marker_label(layout, light);
                        let mut span = lh * 0.9;
                        if matches!(layout.marker, Some(vault::ListMarker::Bullet))
                            && let Some(dot) = reading::lists::bullet(list_style, em)
                        {
                            span = span.max(dot.side + dot.pad);
                            let origin =
                                point(x + span - dot.pad - dot.side, y + (lh - dot.side) * 0.5);
                            let color = colors::list_marker(
                                light,
                                card.collapsed(row_index).unwrap_or(false),
                            );
                            self.has_tasks.set(true);
                            bullets.push((
                                Bounds::new(origin, size(dot.side, dot.side)),
                                dot,
                                color,
                            ));
                        } else if !marker.is_empty()
                            && let Some(label) = shape(marker)
                        {
                            span = span.max(label.size(lh).width + px(5.));
                            lines.push((point(x, y), label, lh));
                        }
                        x += span;
                    }
                }
                let width = (width - inset_right).max(px(0.));
                let finish_panel =
                    |panels: &mut Vec<(Bounds<Pixels>, Rgba, colors::CalloutBorder)>,
                     rules: &mut Vec<Bounds<Pixels>>,
                     bottom: Pixels| {
                        for bar in &mut rules[guide_start..] {
                            bar.size.height = bottom - top;
                        }
                        for (area, _, _) in &mut panels[panel_start..] {
                            area.size.height = bottom - top;
                        }
                    };
                let top = top
                    + row
                        .callout
                        .as_ref()
                        .and_then(|_| panels.last())
                        .map_or(px(0.), |(_, _, border)| px(border.widths[0]));
                // A standalone image consumes the whole row. Keep its source
                // control beside the image even in narrow split panes.
                let media_only = matches!(row.assets.as_slice(), [(span, asset)]
                    if span.start == 0 && span.end == row.text.len()
                        && !matches!(asset, vault::LiveAsset::Formula(f) if f.kind == vault::FigureKind::Inline));
                let gutter = if row.source.is_none() {
                    px(0.)
                } else if width >= lh * 4. {
                    lh
                } else if media_only && width - x - px(8.) >= lh * 1.8 {
                    lh * 0.8
                } else {
                    px(0.)
                };
                let band_x = x;
                if row.code.is_some() {
                    x += px(7.);
                }
                let available = (width - x - px(8.) - gutter).max(px(1.));
                if let Some(code) = &row.code
                    && (code.first || relative == 0)
                {
                    let mut label = style.clone();
                    label.color = rgb(if light { 0x653893 } else { 0xc9adff }).into();
                    label.font_weight = FontWeight::MEDIUM;
                    let font = unit * 0.52;
                    let shape = |text: String| {
                        let run = label.to_run(text.len());
                        w.text_system()
                            .shape_text(text.into(), font, &[run], None, None)
                            .ok()?
                            .into_iter()
                            .next()
                    };
                    let mut room = available;
                    y += px(3.);
                    if row.source.is_some() {
                        for button in ["Копировать", "⧉"] {
                            let Some(line) = shape(button.into()) else {
                                continue;
                            };
                            let span = line.size(lh).width + px(10.);
                            if span > available
                                || (button == "Копировать" && available - span < lh * 2.)
                            {
                                continue;
                            }
                            room = available - span;
                            let left = x + room;
                            regions.push(Region {
                                area: Bounds::new(point(left, y), size(span, lh)),
                                page: Arc::downgrade(page),
                                card: *index,
                                row: row_index,
                                item: Item::CopyCode,
                            });
                            lines.push((point(left + px(5.), y), line, lh));
                            break;
                        }
                    }
                    let name = if code.language.is_empty() {
                        "Код"
                    } else {
                        code.language.as_ref()
                    };
                    let mut text = name
                        .chars()
                        .take(48)
                        .filter(|c| !c.is_control())
                        .collect::<String>();
                    if !code.first {
                        text.push_str(" · …");
                    }
                    while !text.is_empty() {
                        let Some(line) = shape(text.clone()) else {
                            break;
                        };
                        if line.size(lh).width <= room {
                            lines.push((point(x, y), line, lh));
                            break;
                        }
                        if text.ends_with('…') {
                            text.pop();
                        }
                        text.pop();
                        if !text.is_empty() {
                            text.push('…');
                        }
                    }
                    y += lh;
                }
                let body_y = y;
                let finish_code = |bands: &mut Vec<Bounds<Pixels>>, y: &mut Pixels| {
                    if let Some(code) = &row.code {
                        *y = (*y).max(body_y + lh);
                        if code.last {
                            *y += px(4.);
                        }
                        bands.push(Bounds::new(
                            point(band_x, top),
                            size((width - band_x - px(4.)).max(px(0.)), *y - top),
                        ));
                    }
                };
                let source_hits = |regions: &mut Vec<Region>, bottom: Pixels, text: bool| {
                    if row.source.is_none() || bottom <= top {
                        return;
                    }
                    let right = width - gutter - px(4.);
                    let region = |item, left, span| Region {
                        area: Bounds::new(point(left, top), size(span, bottom - top)),
                        page: Arc::downgrade(page),
                        card: *index,
                        row: row_index,
                        item,
                    };
                    if gutter > px(0.) {
                        regions.push(region(Item::Edit, right, gutter));
                    }
                    // More specific text controls have already registered their hits.
                    if right > x {
                        let item = if text {
                            Item::Source
                        } else {
                            Item::MediaContext
                        };
                        regions.push(region(item, x, right - x));
                    }
                };
                if let Some(height) = reading::lists::paragraph_row(layout, list_style, em) {
                    y += height;
                    finish_panel(&mut panels, &mut rules, y);
                    source_hits(&mut regions, y, true);
                    continue;
                }
                if layout.rule || (row.text.is_empty() && row.code.is_none() && row.table.is_none())
                {
                    if layout.rule {
                        dividers.push(Bounds::new(point(x, y + lh * 0.5), size(available, px(1.))));
                    }
                    y += lh;
                    y += inset_bottom;
                    finish_panel(&mut panels, &mut rules, y);
                    source_hits(&mut regions, y, true);
                    continue;
                }
                let images = self.images.borrow();
                if let Some(table) = &row.table {
                    let anchor = Region {
                        area: Bounds::new(point(x, y), size(available, lh)),
                        page: Arc::downgrade(page),
                        card: *index,
                        row: row_index,
                        item: Item::Cell(0),
                    };
                    if relative >= columns.end {
                        columns =
                            table::Columns::measure(rows, relative, table, unit, &style, light, w);
                    }
                    y = table::layout(
                        row,
                        table,
                        &columns,
                        unit,
                        anchor,
                        light,
                        link_index.as_deref(),
                        &style,
                        &images,
                        w,
                        &mut lines,
                        &mut regions,
                        &mut placed,
                        &mut table_rules,
                        &mut table_bands,
                        &mut patterns,
                    );
                    y += inset_bottom;
                    finish_panel(&mut panels, &mut rules, y);
                    source_hits(&mut regions, y, true);
                    continue;
                }
                if media_only && let Some(tile) = images.get(&row.assets[0].1) {
                    let scale = (f32::from(available) / tile.width)
                        .min(1.)
                        .min(480. / tile.height);
                    let sz = size(px(tile.width * scale), px(tile.height * scale));
                    let dest = Bounds::new(point(x + (available - sz.width) / 2., y + px(3.)), sz);
                    if tile.link.is_some()
                        && let Some(i) = row
                            .links
                            .iter()
                            .position(|link| link.range == row.assets[0].0)
                    {
                        regions.push(Region {
                            area: dest,
                            page: Arc::downgrade(page),
                            card: *index,
                            row: row_index,
                            item: Item::Link(i),
                        });
                    }
                    placed.push((dest, tile.clone()));
                    y += (sz.height + px(6.)).max(gutter);
                    finish_code(&mut code_bands, &mut y);
                    y += inset_bottom;
                    finish_panel(&mut panels, &mut rules, y);
                    source_hits(&mut regions, y, false);
                    continue;
                }
                let mut run = style.clone();
                run.font_weight = FontWeight(colors::tasks(light).body_weight());
                run.color = rgb(match (light, row.heading) {
                    (true, true) => 0x653893,
                    (true, false) => 0x403e47,
                    (false, true) => 0xc9adff,
                    (false, false) => 0xd2d0d7,
                })
                .into();
                if row.heading {
                    run.color = colors::heading(light, row.heading_level, run.color.into()).into();
                } else if let Some(color) = colors::get(light, "--text-normal") {
                    run.color = color.into();
                }
                if let Some(q) = quote
                    && !row.heading
                    && row.code.is_none()
                {
                    if let Some(color) = q.text {
                        run.color = color.into();
                    }
                    if q.italic {
                        run.font_style = FontStyle::Italic;
                    }
                }
                if row.code.is_some()
                    && let Some(color) = colors::get(light, "--code-normal")
                {
                    run.color = color.into();
                }
                if row.task.as_ref().is_some_and(|task| task.done) {
                    run.color = colors::completed_task(light).into();
                    if let Some(strike) = colors::task_strike(light) {
                        run.strikethrough = Some(strike);
                    }
                }
                if let Some(color) = title {
                    run.color = color.into();
                }
                if row.heading {
                    let style = colors::tasks(light);
                    if let Some((name, fallbacks)) = crate::fonts::heading(row.heading_level) {
                        run.font_family = name.into();
                        run.font_fallbacks = Some(fallbacks);
                    }
                    run.font_weight = style
                        .heading_weight(row.heading_level)
                        .map(FontWeight)
                        .unwrap_or_else(|| FontWeight(style.semibold_weight()));
                    if style.heading_italic(row.heading_level) == Some(true) {
                        run.font_style = FontStyle::Italic;
                    }
                } else if title.is_some() {
                    run.font_weight = FontWeight(colors::tasks(light).semibold_weight());
                }
                if row.code.is_some() {
                    run.font_family = crate::fonts::mono().into();
                    run.font_fallbacks = Some(crate::fonts::Family::Code.fallbacks());
                }
                if row.code.is_some() && row.text.trim().is_empty() {
                    finish_code(&mut code_bands, &mut y);
                    y += inset_bottom;
                    finish_panel(&mut panels, &mut rules, y);
                    source_hits(&mut regions, y, true);
                    continue;
                }
                let mut row_patterns = Vec::new();
                let runs = runs(
                    row,
                    run,
                    light,
                    link_index.as_deref(),
                    f32::from(unit * 0.6),
                    &mut row_patterns,
                );
                let mut display = row.text.clone();
                let vector = row
                    .task
                    .as_ref()
                    .filter(|_| display.starts_with(['☐', '☑']));
                if vector.is_some() {
                    // Both symbols and the em space occupy exactly three UTF-8 bytes.
                    display.replace_range(0.."☐".len(), "\u{2003}");
                }
                if let Ok(shaped) = w.text_system().shape_text(
                    display.into(),
                    unit * 0.6,
                    &runs,
                    Some(available),
                    None,
                ) {
                    if row.task.is_some() && !shaped.is_empty() {
                        if let Some(task) = vector {
                            self.has_tasks.set(true);
                            tasks.push((Bounds::new(point(x, y), size(lh * 0.6, lh)), task.done));
                        }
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
                            if let Item::Link(index) = item
                                && let Some(Some(pattern)) = row_patterns.get(index)
                            {
                                patterns.push((area, *pattern));
                            }
                            regions.push(Region {
                                area,
                                page: Arc::downgrade(page),
                                card: *index,
                                row: row_index,
                                item,
                            });
                        }
                        // Register wrapped text after links and markers but before
                        // the row fallback. Keep the shaped line for glyph hit testing.
                        if row.source.is_some()
                            && !row.source_map.is_empty()
                            && l.len() == row.text.len()
                        {
                            let mut start = 0;
                            let mut top = y;
                            for end in l
                                .wrap_boundaries()
                                .iter()
                                .map(|b| l.runs()[b.run_ix].glyphs[b.glyph_ix].index)
                                .chain([l.len()])
                            {
                                let span = l.unwrapped_layout.x_for_index(end)
                                    - l.unwrapped_layout.x_for_index(start);
                                if span > px(0.) && start < end {
                                    regions.push(Region {
                                        area: Bounds::new(
                                            point(x, top),
                                            size(span.min(available), lh),
                                        ),
                                        page: Arc::downgrade(page),
                                        card: *index,
                                        row: row_index,
                                        item: Item::Text {
                                            block: blocks.get(&card.line).map_or(0, Vec::len),
                                            line: lines.len(),
                                            start,
                                            end,
                                            clipped: px(0.),
                                        },
                                    });
                                }
                                top += lh;
                                start = end;
                            }
                        }
                        let h = l.size(lh).height;
                        lines.push((point(x, y), l, lh));
                        y += h;
                    }
                    finish_code(&mut code_bands, &mut y);
                    y += inset_bottom;
                    finish_panel(&mut panels, &mut rules, y);
                    source_hits(&mut regions, y, true);
                }
            }
            if y > lh * 8. {
                y = controls(w, y, &mut lines, &mut regions);
            }
            blocks.entry(card.line).or_default().push(Block {
                patterns,
                panels,
                rules,
                bullets,
                dividers,
                code_bands,
                tasks,
                table_bands,
                table_rules,
                images: placed,
                icons,
                regions,
                height: y + px(6.),
                lines,
            });
        }
        true
    }
    #[cfg(all(test, windows))]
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
    #[cfg(all(test, windows))]
    pub(super) fn last_link(&self) -> Option<Point<Pixels>> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|h| matches!(h.item, Item::Link(_)))
            .map(|h| h.area.center())
    }
    pub(super) fn menu_cards(
        &self,
        page: &Arc<vault::LiveNotes>,
    ) -> BTreeMap<usize, Point<Pixels>> {
        let mut cards = BTreeMap::new();
        let weak = Arc::downgrade(page);
        for hit in self.hits.borrow().iter() {
            if hit.page.ptr_eq(&weak) {
                cards.entry(hit.card).or_insert(hit.area.center());
            }
        }
        cards
    }
    pub(super) fn menu_hit(
        &self,
        position: Point<Pixels>,
    ) -> Option<(Arc<vault::LiveNotes>, usize, usize)> {
        let hits = self.hits.borrow();
        let hit = hits
            .iter()
            .find(|h| !matches!(h.item, Item::Page(_)) && h.area.contains(&position))?;
        let page = hit.page.upgrade()?;
        page.cards
            .get(hit.card)?
            .rows
            .get(hit.row)?
            .source
            .as_ref()?;
        Some((page, hit.card, hit.row))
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
        if ev.button != MouseButton::Left || !(1..=2).contains(&ev.click_count) || ev.modifiers.alt
        {
            return false;
        }
        let hits = self.hits.borrow();
        let Some(hit) = hits.iter().find(|h| h.area.contains(&ev.position)) else {
            return false;
        };
        let shift_fold = hit.item == Item::Fold
            && ev.modifiers
                == Modifiers {
                    shift: true,
                    ..Default::default()
                };
        if ev.modifiers.shift && !shift_fold && !crate::hotkeys::primary(ev.modifiers) {
            return false;
        }
        if hit.item == Item::MediaContext {
            return false;
        }
        if matches!(hit.item, Item::Source | Item::Text { .. } | Item::Cell(_)) {
            if ev.modifiers != Modifiers::default() {
                return false;
            }
            // Keep the embed rendered until the second press.
            if ev.click_count == 1 {
                return true;
            }
        } else if ev.click_count != 1 {
            return false;
        }
        if matches!(
            hit.item,
            Item::Task | Item::Page(_) | Item::Edit | Item::Fold | Item::CopyCode
        ) && !shift_fold
            && ev.modifiers != Modifiers::default()
        {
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
            Item::MediaContext => return None,
            Item::Cell(column) => {
                let action = reading::source::cell_action(row.table.as_ref()?, column, false)?;
                Action::Marker(Target::source(row, action)?, false)
            }
            Item::CopyCode => Action::Marker(Target::source(row, SourceAction::CopyCode)?, false),
            Item::Fold => Action::Fold {
                card: down.card,
                row: down.row,
                collapsed: !page.cards[down.card].collapsed(down.row)?,
                nested: modifiers.shift,
            },
            Item::Page(to) => Action::Page {
                card: down.card,
                from: page.cards[down.card].row_page(down.row)?,
                to,
            },
            Item::Link(i) => {
                let link = &row.links[i];
                Action::Link(link.from.clone(), link.target.clone(), modifiers)
            }
            Item::Text {
                block,
                line,
                start,
                end,
                clipped,
            } => {
                let blocks = self.blocks.borrow();
                let shaped = &blocks
                    .get(&page.cards[down.card].line)?
                    .get(block)?
                    .lines
                    .get(line)?
                    .1;
                let layout = &shaped.unwrapped_layout;
                let x = point.x - down.area.left() + clipped + layout.x_for_index(start);
                let mut byte = layout.closest_index_for_x(x).clamp(start, end);
                if byte == end {
                    byte = row.text.get(start..end)?.char_indices().next_back()?.0 + start;
                }
                let action = row
                    .literal_cursor(byte)
                    .map(|(at, ch)| SourceAction::Literal(at, ch))
                    .unwrap_or(SourceAction::Jump);
                Action::Marker(Target::source(row, action)?, false)
            }
            Item::Edit | Item::Source => {
                Action::Marker(Target::source(row, SourceAction::Jump)?, false)
            }
            Item::Task => Action::Task(row.task.clone()?),
            Item::Marker(i) => Action::Marker(
                row.markers.get(i)?.into(),
                crate::hotkeys::primary(modifiers),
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
                for (relative, color, border) in &block.panels {
                    let origin = at + relative.origin;
                    if color.a > 0. {
                        w.paint_quad(fill(Bounds::new(origin, relative.size), *color));
                    }
                    border.paint(Bounds::new(origin, relative.size), w);
                }
                for divider in &block.dividers {
                    w.paint_quad(fill(
                        Bounds::new(at + divider.origin, divider.size),
                        reading::rule_color(light),
                    ));
                }
                for (area, (pattern, thickness, color)) in &block.patterns {
                    let height = (*thickness).min(area.size.height);
                    let pos = at + area.origin + point(px(0.), area.size.height - height);
                    pattern.paint(Bounds::new(pos, size(area.size.width, height)), *color, w);
                }
                for rule in &block.rules {
                    w.paint_quad(fill(
                        Bounds::new(at + rule.origin, rule.size),
                        colors::color(
                            light,
                            "--indentation-guide-color",
                            rgba(if light { 0x00000022 } else { 0xffffff24 }),
                        ),
                    ));
                }
                let mut rows = crate::live::hover_regions::Rows::default();
                for band in &block.table_bands {
                    if band.hover.is_some() {
                        let area = Bounds::new(at + band.area.origin, band.area.size);
                        rows.add(band.row, area.intersect(&w.content_mask().bounds));
                    }
                }
                let hovered = rows.watch(self.hover_surface.get(), w);
                for band in &block.table_bands {
                    let color = if hovered == Some(band.row) {
                        band.hover.or(band.base)
                    } else {
                        band.base
                    };
                    if let Some(color) = color {
                        let rect = band.area;
                        let origin = at + rect.origin + point(px(1.), px(1.));
                        let inner = size(
                            (rect.size.width - px(1.)).max(px(0.)),
                            (rect.size.height - px(2.)).max(px(0.)),
                        );
                        w.paint_quad(fill(Bounds::new(origin, inner), color));
                    }
                }
                for (rect, color) in &block.table_rules {
                    w.paint_quad(fill(Bounds::new(at + rect.origin, rect.size), *color));
                }
                let mut dots = crate::live::hover_regions::Rows::default();
                for (i, (rect, dot, _)) in block.bullets.iter().enumerate() {
                    let area = dot.ink_bounds(Bounds::new(at + rect.origin, rect.size));
                    dots.add(i, area.intersect(&w.content_mask().bounds));
                }
                let hovered = dots.watch(self.hover_surface.get(), w);
                for (i, (rect, dot, color)) in block.bullets.iter().enumerate() {
                    let ink = if hovered == Some(i) {
                        colors::color(light, "--list-marker-color-hover", *color)
                    } else {
                        *color
                    };
                    dot.paint(Bounds::new(at + rect.origin, rect.size), ink, w);
                }
                for band in &block.code_bands {
                    w.paint_quad(fill(
                        Bounds::new(at + band.origin, band.size),
                        colors::color(
                            light,
                            "--code-background",
                            rgb(if light { 0xebeaf1 } else { 0x1e1e23 }),
                        ),
                    ));
                }
                for (offset, shaped, height) in &block.lines {
                    let _ = shaped.paint_background(
                        at + *offset,
                        *height,
                        TextAlign::Left,
                        None,
                        w,
                        cx,
                    );
                }
                let mut checks = crate::live::hover_regions::Rows::default();
                for (i, (area, _)) in block.tasks.iter().enumerate() {
                    let rect = Bounds::new(at + area.origin, area.size);
                    checks.add(i, rect.intersect(&w.content_mask().bounds));
                }
                let hovered = checks.watch(self.hover_surface.get(), w);
                for (i, (area, done)) in block.tasks.iter().enumerate() {
                    let rect = Bounds::new(at + area.origin, area.size);
                    reading::task_box::paint(
                        rect,
                        light,
                        *done,
                        hovered == Some(i),
                        f32::from(lh) * 0.6,
                        w,
                    );
                }
                for (relative, icon, color) in &block.icons {
                    let dest = Bounds::new(at + relative.origin, relative.size);
                    if let Some(image) = reading::callout_icons::image_for(icon, *color) {
                        let _ = w.paint_image(bounds, dest, Default::default(), image, 0, false);
                    }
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
                    let left = visible.area.left();
                    visible.area = visible.area.intersect(&w.content_mask().bounds);
                    if let Item::Text { clipped, .. } = &mut visible.item {
                        *clipped = visible.area.left() - left;
                    }
                    if visible.area.size.width > px(0.) && visible.area.size.height > px(0.) {
                        if !matches!(
                            visible.item,
                            Item::Source
                                | Item::Text { .. }
                                | Item::MediaContext
                                | Item::Cell(_)
                                | Item::Task
                        ) && visible.area.contains(&w.mouse_position())
                        {
                            w.paint_quad(fill(visible.area, rgba(0x9e81ef44)).corner_radii(px(3.)));
                        }
                        if visible.item == Item::Edit
                            && visible.area.size.height >= lh * 0.75
                            && Bounds::new(
                                point(at.x, visible.area.top()),
                                size(width, visible.area.size.height),
                            )
                            .contains(&w.mouse_position())
                        {
                            let mut style = w.text_style();
                            style.color = rgb(if light { 0x653893 } else { 0xc9adff }).into();
                            let arrow = "↗";
                            let glyph = w.text_system().shape_line(
                                arrow.into(),
                                lh * 0.67,
                                &[style.to_run(arrow.len())],
                                None,
                            );
                            let pos = point(
                                visible.area.center().x - glyph.width * 0.5,
                                visible.area.top(),
                            );
                            let _ = glyph.paint(pos, lh, TextAlign::Left, None, w, cx);
                        }
                        self.hits.borrow_mut().push(visible);
                    }
                }
                for (offset, shaped, height) in &block.lines {
                    if shaped
                        .paint(at + *offset, *height, TextAlign::Left, None, w, cx)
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
            source_map: vec![],
            table: None,
            source: None,
            code: None,
            callout: None,
            continuation: false,
            markers: vec![],
            assets: vec![],
            text: "Ж ссылка!".into(),
            render_index: 0,
            layout: Default::default(),
            heading_level: 0,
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
            let runs = runs(
                &row,
                TextStyle::default(),
                light,
                None,
                16.,
                &mut Vec::new(),
            );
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
