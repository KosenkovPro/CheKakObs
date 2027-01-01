use super::*;
use resvg::{tiny_skia, usvg};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use vault::theme_colors::{StackMetrics, StackWidths};

pub(super) const EMPTY_TITLE: &str = "Новая вкладка";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TabPalette {
    pub focused: bool,
    pub stack: StackMetrics,
    pub strip: u32,
    pub selected: u32,
    pub divider: u32,
    pub text: [u32; 2],
    pub current_text: u32,
    pub highlighted_text: u32,
}
impl TabPalette {
    pub(super) fn new(a: &vault::Appearance, focused: bool) -> Self {
        let color = |key: &str, fallback| a.theme_colors.get(a.light, key).unwrap_or(fallback);
        let mode = |day, night| if a.light { day } else { night };
        let mut text = [
            color(
                "--tab-text-color",
                color("--text-muted", mode(0x606060ff, 0xb3b3b3ff)),
            ),
            color(
                "--tab-text-color-active",
                color("--text-normal", mode(0x272433ff, 0xeeeaf9ff)),
            ),
        ];
        if focused {
            text[0] = color("--tab-text-color-focused", text[0]);
            text[1] = color("--tab-text-color-focused-active", text[1]);
        }
        Self {
            focused,
            stack: a.theme_colors.tasks(a.light).stack_metrics(),
            strip: color(
                "--tab-container-background",
                color("--background-secondary", mode(0xf6f6f6ff, 0x262626ff)),
            ),
            selected: color(
                "--tab-background-active",
                color("--background-primary", mode(0xffffffff, 0x1e1e20ff)),
            ),
            divider: color(
                "--tab-divider-color",
                color("--background-modifier-border", mode(0xdcdcdcff, 0x383838ff)),
            ),
            highlighted_text: if focused {
                color("--tab-text-color-focused-highlighted", text[0])
            } else {
                text[0]
            },
            current_text: if focused {
                color("--tab-text-color-focused-active-current", text[1])
            } else {
                text[1]
            },
            text,
        }
    }
    pub(super) fn ink(self, active: bool, current: bool) -> u32 {
        if active && current {
            self.current_text
        } else {
            self.text[active as usize]
        }
    }
    pub(super) fn shadows(self, ink: u32) -> Vec<gpui::BoxShadow> {
        self.stack
            .shadows(ink)
            .map(|(inset, color, [x, y, blur, spread])| gpui::BoxShadow {
                color: rgba(color).into(),
                offset: point(px(x), px(y)),
                blur_radius: px(blur),
                spread_radius: px(spread),
                inset,
            })
            .collect()
    }
    pub(super) fn spine(self, tab: Stateful<Div>, active: bool, current: bool) -> Stateful<Div> {
        tab.shadow(self.shadows(self.ink(active, current)))
            .w(px(self.stack.header_width as f32))
            .bg(rgba(if active { self.selected } else { self.strip }))
            .text_color(rgba(self.ink(active, current)))
            .border_r_1()
            .border_color(rgba(self.divider))
    }
}

#[derive(Clone)]
pub(super) struct CaptionImage {
    pub image: Arc<RenderImage>,
    pub height: u32,
    fits: bool,
}

type Sizes = std::rc::Rc<std::cell::RefCell<BTreeMap<u32, (bool, Option<CaptionImage>)>>>;

type Wanted = BTreeSet<(String, bool, bool)>;

#[derive(Default)]
pub(super) struct Labels {
    overflow: Vec<[usize; 2]>,
    visible: [Range<usize>; 2],
    pub branches: Vec<Option<Range<usize>>>,
    titles: BTreeMap<(String, bool, bool), Sizes>,
    pub palette: TabPalette,
    pub captions: Arc<tabs::Captions>,
    family: &'static str,
}

// Keep the selected spine and room for the editor even in a narrow split.
pub(super) fn visible(
    width: f32,
    count: usize,
    index: usize,
    metrics: StackMetrics,
) -> Range<usize> {
    centered(count, index, metrics.stack_widths(width, count).capacity)
}

fn centered(count: usize, index: usize, n: usize) -> Range<usize> {
    let start = index.saturating_sub(n / 2).min(count - n);
    start..start + n
}

pub(super) fn caption_width(metrics: StackMetrics) -> u32 {
    if metrics.writing_mode == "horizontal-tb" {
        metrics.header_width.saturating_sub(4)
    } else {
        metrics.font_size + 8
    }
}

// Alignment follows the inline axis. With horizontal writing the alignment
// is baked into the raster. A sideways-lr label starts at the bottom.
pub(super) fn caption_alignment(metrics: StackMetrics) -> &'static str {
    match (metrics.writing_mode, metrics.text_align) {
        ("horizontal-tb", _) => "start",
        (_, "center") => "center",
        ("sideways-lr", "start" | "left") => "end",
        ("sideways-lr", _) => "start",
        (_, "end" | "right") => "end",
        _ => "start",
    }
}

pub(super) fn label(
    title: &str,
    ink: u32,
    family: &str,
    metrics: StackMetrics,
    available: u32,
) -> Option<CaptionImage> {
    let width = caption_width(metrics);
    let horizontal = metrics.writing_mode == "horizontal-tb";
    let limit = (if horizontal { width } else { available }).saturating_sub(2) as f32;
    // Use native vertical glyph orientation for mixed scripts. Only the two
    // sideways modes rotate the entire line, including upright CJK glyphs.
    let layout = match metrics.writing_mode {
        "horizontal-tb" => "",
        "sideways-lr" => r#"transform="rotate(-90)""#,
        "sideways-rl" => r#"transform="rotate(90)""#,
        "vertical-lr" => r#"writing-mode="vertical-lr""#,
        _ => r#"writing-mode="vertical-rl""#,
    };
    static CUSTOM: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let custom = !matches!(family, "Segoe UI" | ".SystemUIFont" | "");
    // The small Windows database contains only Segoe UI. Reuse the full
    // system database for scripts that need fallback fonts, even if the
    // user has not selected a custom UI font.
    let fallback = cfg!(windows) && title.chars().any(|c| matches!(c as u32,
        0x0900..=0x1cff | 0x2e80..=0xd7ff | 0xf900..=0xfaff | 0xfe10..=0xfe6f | 0xff00..=0xffef | 0x10000..));
    let fonts = if custom || fallback {
        CUSTOM.get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db.set_sans_serif_family(crate::fonts::svg_face(&db));
            Arc::new(db)
        })
    } else {
        crate::fonts::svg_fonts()
    };
    let family = if custom
        && fonts
            .faces()
            .any(|face| face.families.iter().any(|(name, _)| name == family))
    {
        family
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    } else {
        "sans-serif".into()
    };
    use unicode_segmentation::UnicodeSegmentation;
    let display = metrics.display(title);
    let title = display.as_str();
    let size = metrics.font_size;
    let weight = metrics.font_weight;
    let cuts = title
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .take(257)
        .collect::<Vec<_>>();
    let color = format!("#{:06x}", ink >> 8);
    let opacity = (ink & 255) as f32 / 255.;
    let opt = usvg::Options {
        fontdb: fonts.clone(),
        ..Default::default()
    };
    let shape = |count: usize| {
        let mut text = match cuts.get(count) {
            Some(&end) => format!("{}…", &title[..end]),
            None => title.to_owned(),
        };
        text = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{available}"><text {layout} font-family="{family}" font-size="{size}" font-weight="{weight}" fill="{color}" fill-opacity="{opacity}">{text}</text></svg>"#
        );
        usvg::Tree::from_str(&svg, &opt).ok()
    };
    let mut high = cuts.len().min(256);
    let mut tree = shape(high)?;
    let extent = |tree: &usvg::Tree| {
        let bounds = tree.root().bounding_box();
        if horizontal {
            bounds.width()
        } else {
            bounds.height()
        }
    };
    let fits = extent(&tree) <= limit;
    if !fits {
        let mut low = 0;
        while low + 1 < high {
            let mid = (low + high) / 2;
            if extent(&shape(mid)?) <= limit {
                low = mid;
            } else {
                high = mid;
            }
        }
        tree = shape(low)?;
    }
    let bounds = tree.root().bounding_box();
    let height = (bounds.height().ceil() as u32 + 2).min(available);
    let free = width as f32 - bounds.width();
    let x = match (horizontal, metrics.text_align) {
        (true, "right" | "end") => free - 1.,
        (true, "left" | "start") => 1.,
        _ => free / 2.,
    };
    // Offset by the shaped ink bounds, including negative origins after rotation.
    let origin = (x - bounds.left(), 1. - bounds.top());
    let mut pixels = tiny_skia::Pixmap::new(width * 2, height * 2)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(2., 2.).pre_translate(origin.0, origin.1),
        &mut pixels.as_mut(),
    );
    let mut raw = pixels.take();
    if opacity > 0. && raw.iter().all(|v| *v == 0) {
        return None;
    }
    for p in raw.as_chunks_mut::<4>().0 {
        gpui::swap_rgba_pa_to_bgra(p)
    }
    let buf = image::RgbaImage::from_raw(width * 2, height * 2, raw)?;
    Some(CaptionImage {
        image: Arc::new(RenderImage::new([image::Frame::new(buf)])),
        height,
        fits,
    })
}
impl Labels {
    pub(super) fn prepare(
        &mut self,
        wanted: BTreeSet<(String, bool)>,
        palette: TabPalette,
        cx: &mut App,
    ) {
        let wanted = wanted
            .into_iter()
            .map(|(path, active)| (self.captions.title(&path).to_owned(), active, active))
            .collect::<Wanted>();
        self.prepare_captions(wanted, palette, cx);
    }

    fn prepare_captions(&mut self, wanted: Wanted, palette: TabPalette, cx: &mut App) {
        let family = crate::fonts::ui();
        self.titles.retain(|key, sizes| {
            let keep = self.family == family
                && self.palette.stack == palette.stack
                && self.palette.ink(key.1, key.2) == palette.ink(key.1, key.2)
                && wanted.contains(key);
            // The same title may be visible at different heights in split panes.
            // Retire old images after painting, never while a sibling is drawing.
            sizes.borrow_mut().retain(|_, (used, caption)| {
                if keep && std::mem::take(used) {
                    return true;
                }
                if let Some(caption) = caption.take() {
                    cx.drop_image(caption.image, None);
                }
                false
            });
            keep
        });
        self.family = family;
        self.palette = palette;
        for key in wanted {
            self.titles.entry(key).or_default();
        }
    }
    pub fn visible(&self, other: bool, i: usize) -> bool {
        self.visible[other as usize].contains(&i)
    }
    pub fn title(&self, path: &str, i: usize, active: bool, current: bool) -> AnyElement {
        self.caption(self.captions.title(path), i, active, current)
    }

    pub fn caption(&self, title: &str, i: usize, active: bool, current: bool) -> AnyElement {
        let key = (title.to_owned(), active, active && current);
        let Some(sizes) = self.titles.get(&key).cloned() else {
            return div().child((i + 1).to_string()).into_any_element();
        };
        let metrics = self.palette.stack;
        let ink = self.palette.ink(active, current);
        let family = self.family;
        let width = px(caption_width(metrics) as f32);
        canvas(
            move |bounds, _, _| {
                // Quantize only the truncation budget. Placement uses actual bounds.
                let available = (f32::from(bounds.size.height) as u32).min(1024) / 8 * 8;
                if available < metrics.font_size {
                    return None;
                }
                let mut cache = sizes.borrow_mut();
                // A full label is independent of panel height. Only its origin moves.
                for (used, raster) in cache.values_mut() {
                    if let Some(full) = raster.as_ref().filter(|r| r.fits && r.height <= available)
                    {
                        *used = true;
                        return Some(full.clone());
                    }
                }
                let (used, raster) = cache.entry(available).or_insert_with(|| {
                    let rendered = label(&key.0, ink, family, metrics, available)
                        .or_else(|| label(&(i + 1).to_string(), ink, family, metrics, available));
                    (true, rendered)
                });
                *used = true;
                raster.clone()
            },
            move |bounds, raster, w, _| {
                let Some(caption) = raster else { return };
                let height = px(caption.height as f32);
                let free = (bounds.size.height - height).max(px(0.));
                let offset = match caption_alignment(metrics) {
                    "center" => free / 2.,
                    "end" | "right" => free,
                    _ => px(0.),
                };
                let dest = Bounds::new(bounds.origin + point(px(0.), offset), size(width, height));
                let _ = w.paint_image(dest, dest, Default::default(), caption.image, 0, false);
            },
        )
        .flex_1()
        .min_h_0()
        .w(width)
        .into_any_element()
    }
}

#[derive(Clone, Debug)]
pub(super) struct StackPage(std::rc::Weak<()>);
impl PartialEq for StackPage {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for StackPage {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StackPick {
    Document(grid::Pick),
    Graph(EntityId),
    Page(usize, StackPage),
}

// Per-group viewport, including the active spine. Never hide the editor to
// reveal a distant tab. Keep manual panning across capacity changes.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct StackView {
    pub widths: StackWidths,
    pub active: usize,
    pub count: usize,
    start: usize,
}

pub(super) fn wheel_steps(
    delta: ScrollDelta,
    wheel: &std::cell::Cell<Option<(std::time::Instant, f32)>>,
) -> isize {
    let now = std::time::Instant::now();
    let point = delta.pixel_delta(px(1.));
    let x = f32::from(point.x);
    let y = f32::from(point.y);
    let movement = if x.abs() > y.abs() { -x } else { -y };
    if !movement.is_finite() || movement == 0. {
        return 0;
    }
    if matches!(delta, ScrollDelta::Lines(_)) {
        wheel.set(None);
        return movement.signum() as isize;
    }
    let previous = wheel
        .get()
        .filter(|(at, rest)| {
            now.duration_since(*at) < std::time::Duration::from_millis(300) && *rest * movement > 0.
        })
        .map_or(0., |(_, rest)| rest);
    let sum = previous + movement;
    wheel.set(Some((now, sum % 48.)));
    (sum / 48.).trunc().clamp(-3., 3.) as isize
}

impl StackView {
    pub(crate) fn shift(self, steps: isize) -> Option<Self> {
        if self.widths.capacity == 0
            || self.widths.capacity > self.count
            || self.active >= self.count
        {
            return None;
        }
        let earliest = (self.active + 1).saturating_sub(self.widths.capacity);
        let latest = self.active.min(self.count - self.widths.capacity);
        let start = self
            .start
            .saturating_add_signed(steps)
            .clamp(earliest, latest);
        (start != self.start).then_some(Self { start, ..self })
    }

    pub(super) fn pan(
        self,
        view: &std::cell::Cell<Option<Self>>,
        anchor: &std::cell::Cell<Option<vault::StripPosition>>,
    ) {
        if view.get() == Some(self) {
            return;
        }
        anchor.set(Some(vault::StripPosition {
            stacked: true,
            count: self.count,
            first: self.start,
            active: self.active,
            active_visible: true,
            clipped: 0,
        }));
        view.set(Some(self));
    }

    pub fn layout(
        row: &tabs::WindowRow,
        width: f32,
        count: usize,
        active: usize,
        metrics: StackMetrics,
    ) -> Self {
        let widths = metrics.stack_widths(width, count);
        let capacity = widths.capacity;
        let centered = centered(count, active, capacity);
        let start = row
            .stack_anchor
            .get()
            .filter(|p| p.active == active && p.count == count && active < count)
            .map_or(centered.start, |p| {
                let earliest = (active + 1).saturating_sub(capacity);
                p.first.clamp(earliest, active.min(count - capacity))
            });
        Self {
            active,
            count,
            start,
            widths,
        }
    }

    pub fn range(self) -> Range<usize> {
        self.start..self.start + self.widths.capacity
    }

    pub fn reachable(self) -> Range<usize> {
        (self.active + 1).saturating_sub(self.widths.capacity)
            ..(self.active + self.widths.capacity).min(self.count)
    }

    pub fn reveal(self, target: usize) -> Option<Self> {
        if !self.reachable().contains(&target) {
            return None;
        }
        let start = self
            .start
            .clamp((target + 1).saturating_sub(self.widths.capacity), target);
        Some(Self { start, ..self })
    }
}

impl tabs::WindowRow {
    pub(crate) fn update_stack(&self, view: Option<StackView>) {
        if self
            .stack_anchor
            .get()
            .is_some_and(|p| view.is_none_or(|v| v.count != p.count || v.active != p.active))
        {
            self.stack_anchor.set(None);
        }
        if self.stack_view.get() != view {
            self.stack_wheel.set(None);
        }
        self.stack_view.set(view);
    }

    pub(crate) fn stack_step(&self, right: bool) -> Option<StackView> {
        self.stack_view.get()?.shift(if right { 1 } else { -1 })
    }

    pub(crate) fn pan_stack(&self, next: StackView) {
        self.stack_wheel.set(None);
        next.pan(&self.stack_view, &self.stack_anchor);
    }

    pub(crate) fn center_stack(&self) {
        self.stack_wheel.set(None);
        self.stack_anchor.set(None);
        if let Some(mut view) = self.stack_view.get() {
            view.start = view
                .active
                .saturating_sub(view.widths.capacity / 2)
                .min(view.count - view.widths.capacity);
            self.stack_view.set(Some(view));
        }
    }
}

pub(super) struct Positions {
    pub view: StackView,
    pub active: usize,
    pub range: Range<usize>,
    pub count: usize,
}

pub(super) struct Spine<'a> {
    pub title: &'a str,
    pub active: bool,
    // Notes followed by blanks. File views are addressed by their full path.
    pub document: Option<usize>,
    pub page: Option<usize>,
}
impl Desk {
    pub(super) fn spines(&self, other: bool) -> Vec<Spine<'_>> {
        let tabs = self.strip_tabs(other);
        let (blanks, _) = self.blank_order(other);
        let selected = if other {
            Some(&self.split.as_ref().unwrap().state.selected)
        } else {
            self.tabs.get(self.active).map(|t| &t.n.path)
        };
        let graph = if other {
            self.row_graph(&self.main_links[1]).is_some()
        } else {
            self.graph.is_some()
        };
        let page = if other {
            self.peer_web()
        } else {
            self.web.active
        };
        let covered = graph || page.is_some();
        let note_active = !covered
            && !blanks.contains(&true)
            && if other {
                self.other_file_path().is_none()
            } else {
                !self.special_view()
            };
        let document = |i: usize| {
            let (title, active) = if let Some(t) = tabs.get(i) {
                (
                    t.n.path.as_str(),
                    note_active && Some(&t.n.path) == selected,
                )
            } else {
                let slot = i - tabs.len();
                let path = self.main_links[other as usize].links.get(&slot).map_or(
                    self.appearance.language.text(EMPTY_TITLE, "New tab"),
                    |link| link.path(self),
                );
                (path, blanks[slot] && !covered)
            };
            Spine {
                title,
                active,
                document: Some(i),
                page: None,
            }
        };
        let row = self.pane_row(tabs.len(), other);
        let web = |i| Spine {
            title: self.page_title(i),
            active: page == Some(i) && !graph,
            document: None,
            page: Some(i),
        };
        row.order
            .iter()
            .filter_map(|&id| {
                if let Some(k) = row.file(id) {
                    let (title, active) = row.files[k];
                    Some(Spine {
                        title,
                        active: active && !covered,
                        page: None,
                        document: None,
                    })
                } else if id < tabs.len() {
                    Some(document(id))
                } else if id >= row.blank_start() {
                    Some(document(tabs.len() + (id - row.blank_start())))
                } else if id > tabs.len() {
                    Some(web(id - tabs.len() - 1 - row.files.len()))
                } else {
                    None
                }
            })
            .chain(
                other
                    .then(|| self.group_pages(&self.main_links[1]))
                    .into_iter()
                    .flatten()
                    .map(web),
            )
            .collect()
    }
    pub(super) fn file_spine(
        &self,
        item: &Spine<'_>,
        position: usize,
        other: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let path = item.title.to_owned();
        let tip = path.clone();
        let hover = self.chrome_hover();
        let d = div()
            .id(("file-spine", position))
            .role(Role::Button)
            .aria_label(path.clone());
        #[cfg(all(test, windows))]
        let d = smoke::toolbar_point(d, 185000 + position);
        self.main_spine_hint(d, other)
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .h_full()
            .pt_3()
            .map(|d| self.labels.palette.spine(d, item.active, !other))
            .overflow_hidden()
            .when(!item.active, |d| d.hover(move |d| d.bg(hover)))
            .cursor_pointer()
            .when(
                self.main_links[other as usize]
                    .file_pins
                    .contains(item.title),
                |d| d.child(self.glyph(Icon::PinView, 14.)),
            )
            .when(
                !self.file_parked_in(item.title, &self.main_links[other as usize]),
                |d| {
                    d.child(self.group_close_button(
                        div().id(("close-file-spine", position)),
                        &self.main_links[other as usize],
                        grid::Pick::File(path.clone()),
                        item.active,
                        cx,
                    ))
                },
            )
            .child(self.labels.title(item.title, position, item.active, !other))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| s.activate_file(path.clone(), other, w, cx)))
    }

    pub(super) fn select_tab(&mut self, c: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.group_tabs();
        let pdf_start = tabs.len() + self.boards.len() + self.bases.len();
        let web_start = pdf_start + self.pdf.tabs.len();
        let empty_start = web_start + self.web.items.len();
        let keys = self.file_row(tabs.len()).keys();
        let graphs = self
            .graph_tabs()
            .filter(|g| Arc::ptr_eq(&self.graph_owner(g), &self.main_links[0].group))
            .map(|g| g.query.entity_id())
            .collect::<Vec<_>>();
        let n = keys.len() + graphs.len();
        if n == 0
            || self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let i = self
            .boards
            .iter()
            .position(|b| b.active)
            .map(|pos| tabs.len() + pos)
            .or_else(|| {
                self.bases
                    .iter()
                    .position(|b| b.active)
                    .map(|pos| tabs.len() + self.boards.len() + pos)
            })
            .or_else(|| {
                self.pdf
                    .tabs
                    .iter()
                    .position(|p| p.active)
                    .map(|pos| pdf_start + pos)
            })
            .or_else(|| self.web.active.map(|i| web_start + i))
            .or_else(|| self.empty_index().map(|i| empty_start + i))
            .or_else(|| {
                tabs.iter()
                    .position(|t| t.n.path == self.tabs[self.active].n.path)
            })
            .unwrap_or(n);
        let i = if let Some(graph) = &self.graph {
            graphs
                .iter()
                .position(|id| *id == graph.query.entity_id())
                .map(|slot| keys.len() + slot)
        } else {
            keys.iter().position(|&v| v == i)
        }
        .unwrap_or(n);
        let target = match c {
            Cmd::Cycle(true) => (i + 1) % n,
            Cmd::Cycle(false) => (i + n - 1) % n,
            Cmd::TabNumber(9) => n - 1,
            Cmd::TabNumber(k) => k.saturating_sub(1),
            _ => return,
        };
        if target == i || target >= n {
            return;
        }
        if target >= keys.len() {
            let group = self.main_links[0].group.clone();
            self.place_graph(graphs[target - keys.len()], &group, w, cx);
            return;
        }
        let target = keys[target];
        if target >= empty_start {
            self.show_empty(Some(target - empty_start), w, cx)
        } else if target >= web_start {
            self.focus_web_tab(target - web_start, w, cx)
        } else if target >= pdf_start {
            self.select_pdf(self.pdf.tabs[target - pdf_start].path.clone(), w, cx)
        } else if let Some(t) = tabs.get(target) {
            self.navigate(t.n.path.clone(), w, cx)
        } else if let Some(state) = self.boards.get(target - tabs.len()) {
            self.show_board(state.path.clone(), w, cx)
        } else if let Some(state) = self.bases.get(target - tabs.len() - self.boards.len()) {
            self.show_base(state.path.clone(), None, w, cx)
        }
    }
    pub(super) fn is_stack(&self, other: bool) -> bool {
        if other {
            self.split.as_ref().is_some_and(|p| p.state.stacked)
        } else {
            self.stacked && (self.graph.is_some() || self.special_view() || !self.tabs.is_empty())
        }
    }
    // Slots 0 and 1 follow focus. Layout roles instead follow the split geometry.
    pub(super) fn stack_pick(&self, slot: usize, index: usize) -> Option<StackPick> {
        use grid::Pick;
        if slot >= 2 {
            let pane = &self.grid.branches.get(slot - 2)?.1;
            let items = self.branch_items(&pane.state);
            if let Some(item) = items.get(index) {
                return Some(StackPick::Document(item.2.clone()));
            }
            let pages = self.group_pages(&pane.branch_links);
            if let Some(&i) = pages.get(index - items.len()) {
                return Some(StackPick::Page(i, StackPage(self.web.key(i)?)));
            }
            return self
                .group_graphs(&pane.branch_links.group)
                .nth(index - items.len() - pages.len())
                .map(|(_, g)| StackPick::Graph(g.query.entity_id()));
        }
        let other = slot == 1;
        if other && self.split.is_none() {
            return None;
        }
        let items = self.spines(other);
        let Some(item) = items.get(index) else {
            return self
                .group_graphs(&self.main_links[slot].group)
                .nth(index - items.len())
                .map(|(_, g)| StackPick::Graph(g.query.entity_id()));
        };
        if let Some(i) = item.page {
            return Some(StackPick::Page(i, StackPage(self.web.key(i)?)));
        }
        let notes = self.strip_tabs(other).len();
        Some(StackPick::Document(match item.document {
            Some(i) if i >= notes => Pick::Blank(i - notes),
            Some(_) => Pick::Note(item.title.to_owned()),
            None => Pick::File(item.title.to_owned()),
        }))
    }

    pub(super) fn visit_spine(
        &mut self,
        slot: usize,
        pick: StackPick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use grid::Pick;
        let pick = match pick {
            StackPick::Page(i, key) => {
                if self.web.locate(&key.0) == Some(i) {
                    self.action(Cmd::WebTab(i), w, cx);
                }
                return;
            }
            StackPick::Graph(id) => return self.activate_graph_header(id, w, cx),
            StackPick::Document(pick) => pick,
        };
        if slot >= 2 {
            self.pick_branch(slot - 2, pick, w, cx);
            return;
        }
        match pick {
            Pick::File(path) => self.activate_file(path, slot == 1, w, cx),
            Pick::Note(path) => self.action(
                if slot == 1 {
                    Cmd::GroupTab(path)
                } else {
                    Cmd::Open(path)
                },
                w,
                cx,
            ),
            Pick::Blank(i) if slot == 1 => self.activate_other_empty(Some(i), w, cx),
            Pick::Blank(i) => self.action(Cmd::SelectEmpty(i), w, cx),
            _ => {}
        }
    }

    pub(super) fn stack_edge_button(
        &self,
        slot: usize,
        right: bool,
        count: usize,
        can_pan: bool,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let (icon, label) = if right {
            (
                Icon::Forward,
                lang.text("Скрытые вкладки справа", "Hidden tabs on the right"),
            )
        } else {
            (
                Icon::Back,
                lang.text("Скрытые вкладки слева", "Hidden tabs on the left"),
            )
        };
        let mut tip = format!("{label} ({count})");
        if can_pan {
            tip.push_str(lang.text(
                " · Колесо над корешками или Shift + щелчок без переключения",
                " · Scroll over spines or Shift-click to reveal without switching",
            ));
        }
        let hover = self.chrome_hover();
        div()
            .id(("stack-edge", slot * 2 + right as usize))
            .role(Role::Button)
            .aria_label(tip.clone())
            .flex()
            .flex_none()
            .items_center()
            .rounded_md()
            .px_1()
            .h(px(26.))
            .text_xs()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .when(!right, |d| d.child(self.glyph(icon, 14.)))
            .child(count.to_string())
            .when(right, |d| d.child(self.glyph(icon, 14.)))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
    }

    pub(super) fn stack_edge(&self, bar: Div, slot: usize, right: bool, cx: &Context<Self>) -> Div {
        let current = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        let role = if slot < 2 { slot ^ current } else { slot };
        if slot < 2 && !self.is_stack(slot == 1) {
            return self.strips[role].edge(self, bar, slot, right);
        }
        if slot >= 2
            && let Some((_, pane)) = self.grid.branches.get(slot - 2)
            && !self.branch_stacked(pane)
        {
            return pane.branch_strip.edge(self, bar, slot, right);
        }
        let Some(count) = self.labels.overflow.get(role).map(|v| v[right as usize]) else {
            return bar;
        };
        if count == 0 {
            return bar;
        }
        let range = if slot < 2 {
            &self.labels.visible[slot]
        } else {
            let Some(Some(range)) = self.labels.branches.get(slot - 2) else {
                return bar;
            };
            range
        };
        let index = if right { range.end } else { range.start - 1 };
        let Some(pick) = self.stack_pick(slot, index) else {
            return bar;
        };
        let row = if slot < 2 {
            &self.main_links[slot]
        } else {
            &self.grid.branches[slot - 2].1.branch_links
        };
        let owner = Arc::downgrade(&row.group);
        let view = row.stack_view.get();
        let pan = view.and_then(|v| v.reveal(index));
        bar.child(
            self.stack_edge_button(slot, right, count, pan.is_some())
                .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                    cx.stop_propagation();
                    let row = if slot < 2 {
                        Some(&s.main_links[slot])
                    } else {
                        s.grid.branches.get(slot - 2).map(|(_, p)| &p.branch_links)
                    };
                    if let Some(row) = row
                        && owner.ptr_eq(&Arc::downgrade(&row.group))
                        && row.stack_view.get() == view
                        && s.stack_pick(slot, index).as_ref() == Some(&pick)
                    {
                        if e.modifiers().shift {
                            if let Some(next) = pan {
                                row.pan_stack(next);
                                cx.notify();
                            }
                        } else {
                            s.visit_spine(slot, pick.clone(), w, cx);
                        }
                    }
                })),
        )
    }

    pub(super) fn stack_area(&self, other: bool, area: Div, cx: &Context<Self>) -> Div {
        if !self.is_stack(other) {
            return area;
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(self.tab_strip(other, Some(area), cx))
    }
    pub(super) fn active_content_width(&self, width: f32, stack: Option<StackView>) -> f32 {
        if let Some(view) = stack {
            return view.widths.editor;
        }
        let Some(pane) = self.split.as_ref().filter(|_| !self.group_zoomed()) else {
            return width;
        };
        self.grid.widths(&pane.state, width)[usize::from(pane.state.second_active)]
    }

    pub(super) fn editor_widths(&self, w: &Window, widths: [Pixels; 2]) -> (f32, f32) {
        let area = f32::from(self.center_width(w, widths));
        let linked = self.linked_selected(None).map_or(0., |l| {
            let preferred = l
                .sizes
                .width
                .map(f32::from)
                .unwrap_or_else(|| (area * 0.42).clamp(185., 480.));
            preferred.min((area * 0.75).max(100.))
        });
        ((area - linked).max(0.), linked)
    }

    pub(super) fn set_inactive_stack(
        &mut self,
        group: &Arc<()>,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.review.is_some() || self.move_progress.is_some() || cx.has_active_drag() {
            return Err("Finish the current operation first");
        }
        let pane = if Arc::ptr_eq(group, &self.main_links[1].group) {
            self.split.as_mut().ok_or("Group closed")?
        } else {
            let index = self
                .grid
                .branches
                .iter()
                .position(|(_, p)| Arc::ptr_eq(group, &p.branch_links.group))
                .ok_or("Group changed")?;
            &mut self.grid.branches[index].1
        };
        pane.state.stacked = stacked;
        cx.notify();
        Ok(())
    }

    pub(super) fn stack_button(
        &self,
        group: &Arc<()>,
        stacked: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let can_center = stacked
            && std::iter::once(&self.main_links[1])
                .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
                .any(|row| Arc::ptr_eq(&row.group, group) && row.stack_anchor.get().is_some());
        let group = Arc::downgrade(group);
        let hover = self.chrome_hover();
        let lang = self.appearance.language;
        let label = if can_center {
            lang.text(
                "Развернуть вкладки · Shift + щелчок для центрирования",
                "Unstack tabs · Shift-click to center",
            )
        } else if stacked {
            lang.text("Развернуть вкладки", "Unstack tabs")
        } else {
            lang.text("Сложить вкладки в стопку", "Stack tabs")
        };
        div()
            .id("inactive-stack")
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .flex_none()
            .rounded_md()
            .p_2()
            .hover(move |d| d.bg(hover))
            .when(stacked, |d| d.bg(hover).text_color(self.accent()))
            .child(self.glyph(Icon::Layout, 16.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
            .on_click(cx.listener(move |s, event: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                let Some(group) = group.upgrade() else { return };
                if stacked && event.modifiers().shift {
                    if can_center
                        && !cx.has_active_drag()
                        && s.review.is_none()
                        && s.move_progress.is_none()
                        && let Some(row) = std::iter::once(&s.main_links[1])
                            .chain(s.grid.branches.iter().map(|(_, p)| &p.branch_links))
                            .find(|row| Arc::ptr_eq(&row.group, &group))
                    {
                        row.center_stack();
                        cx.notify();
                    }
                } else {
                    let _ = s.set_inactive_stack(&group, !stacked, cx);
                }
            }))
    }

    pub(super) fn branch_stacked(&self, p: &groups::Pane) -> bool {
        p.state.stacked
    }

    // Indexed by role, independently of the current visual group order.
    pub(super) fn stack_layout(
        &self,
        width: f32,
        mut wanted: Option<&mut Wanted>,
    ) -> Vec<Option<Positions>> {
        let widths = self
            .split
            .as_ref()
            .map_or_else(|| vec![width], |p| self.grid.widths(&p.state, width));
        let current = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        widths
            .into_iter()
            .enumerate()
            .map(|(role, span)| {
                if self.group_zoomed() && role != current {
                    return None;
                }
                let span = if self.group_zoomed() { width } else { span };
                let (row, mut entries) = if role < 2 {
                    let other = role != current;
                    if !self.is_stack(other) {
                        return None;
                    }
                    let items = self
                        .spines(other)
                        .into_iter()
                        .map(|item| {
                            let title = if item.page.is_some() {
                                item.title
                            } else {
                                self.labels.captions.title(item.title)
                            };
                            (title.to_owned(), item.active)
                        })
                        .collect::<Vec<_>>();
                    (&self.main_links[other as usize], items)
                } else {
                    let pane = &self.grid.branches[role - 2].1;
                    if !self.branch_stacked(pane) {
                        return None;
                    }
                    let page = self.row_web(&pane.branch_links);
                    let mut items = self
                        .branch_items(&pane.state)
                        .into_iter()
                        .map(|(title, active, pick)| {
                            let linked = match pick {
                                grid::Pick::Blank(slot) => pane.branch_links.links.get(&slot),
                                _ => None,
                            };
                            let title = linked.map_or(title.as_str(), |l| l.path(self));
                            (
                                self.labels.captions.title(title).to_owned(),
                                active && page.is_none(),
                            )
                        })
                        .collect::<Vec<_>>();
                    for i in self.group_pages(&pane.branch_links) {
                        items.push((self.page_title(i).to_owned(), page == Some(i)));
                    }
                    (&pane.branch_links, items)
                };
                let documents = entries.len();
                entries.extend(self.group_graphs(&row.group).map(|(_, g)| {
                    (
                        self.graph_caption(g),
                        self.graph_visible(g.query.entity_id()),
                    )
                }));
                // The group retains its previously selected document while displaying a graph.
                let active = entries[documents..]
                    .iter()
                    .position(|v| v.1)
                    .map(|n| n + documents)
                    .or_else(|| entries.iter().position(|v| v.1))?;
                let view = StackView::layout(
                    row,
                    span,
                    entries.len(),
                    active,
                    self.appearance
                        .theme_colors
                        .tasks(self.appearance.light)
                        .stack_metrics(),
                );
                let range = view.range();
                if let Some(set) = wanted.as_deref_mut() {
                    set.extend(range.clone().map(|n| {
                        (
                            entries[n].0.clone(),
                            n == active,
                            n == active && role == current,
                        )
                    }));
                }
                Some(Positions {
                    view,
                    active,
                    range,
                    count: entries.len(),
                })
            })
            .collect()
    }

    pub(super) fn prepare_stack(&mut self, width: f32, focused: bool, cx: &mut Context<Self>) {
        let mut wanted = BTreeSet::new();
        self.labels.captions = self.tab_captions();
        let layout = self.stack_layout(width, Some(&mut wanted));
        let current = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        self.labels.overflow = layout
            .iter()
            .map(|p| {
                p.as_ref()
                    .map_or([0, 0], |p| [p.range.start, p.count - p.range.end])
            })
            .collect();
        self.labels.branches.clear();
        for (role, stack) in layout.into_iter().enumerate() {
            let row = if role < 2 {
                &self.main_links[role ^ current]
            } else {
                &self.grid.branches[role - 2].1.branch_links
            };
            row.update_stack(stack.as_ref().map(|p| p.view));
            let range = stack.map(|positions| positions.range);
            if role < 2 {
                self.labels.visible[role ^ current] = range.unwrap_or_default();
            } else {
                self.labels.branches.push(range);
            }
        }
        self.labels
            .prepare_captions(wanted, TabPalette::new(&self.appearance, focused), cx);
    }
}
#[cfg(test)]
mod tests {
    use super::{StackMetrics, label, visible};
    #[test]
    fn writing_direction_controls_inline_alignment_and_truncation() {
        let mut metrics = StackMetrics::default();
        for (mode, start, end) in [
            ("vertical-rl", "start", "end"),
            ("vertical-lr", "start", "end"),
            ("sideways-rl", "start", "end"),
            ("sideways-lr", "end", "start"),
            ("horizontal-tb", "start", "start"),
        ] {
            metrics.writing_mode = mode;
            metrics.text_align = "start";
            assert_eq!(super::caption_alignment(metrics), start);
            metrics.text_align = "end";
            assert_eq!(super::caption_alignment(metrics), end);
            let short = label("ABC Ёж & 123", 0x222222ff, "", metrics, 320).unwrap();
            assert!(short.height <= 320);
            assert_eq!(short.fits, mode != "horizontal-tb");
            let long = label(&"e\u{301}日🙂".repeat(90), 0x222222ff, "", metrics, 64).unwrap();
            assert!(long.height <= 64 && !long.fits);
        }
    }

    #[test]
    fn pan_keeps_active_editor_visible() {
        let start = super::StackView {
            active: 5,
            count: 11,
            start: 3,
            widths: StackMetrics::default().stack_widths(380., 11),
        };
        let left = start.shift(-9).unwrap();
        let right = start.shift(9).unwrap();
        assert_eq!(left.range(), 1..6);
        assert_eq!(right.range(), 5..10);
        assert!(left.shift(-1).is_none());
        assert!(right.shift(1).is_none());
        assert!(start.shift(0).is_none());
        let narrow = super::StackView {
            start: 5,
            widths: StackMetrics::default().stack_widths(125., 11),
            ..start
        };
        assert!(narrow.shift(-1).is_none() && narrow.shift(1).is_none());
    }

    #[test]
    fn spine_range_tracks_active_tab() {
        assert_eq!(visible(120., 10, 7, StackMetrics::default()), 7..8);
        assert_eq!(visible(380., 10, 7, StackMetrics::default()), 5..10);
        assert_eq!(visible(380., 10, 0, StackMetrics::default()), 0..5);
        assert_eq!(visible(380., 10, 9, StackMetrics::default()), 5..10);
        assert_eq!(visible(380., 0, 0, StackMetrics::default()), 0..0);
    }
    #[test]
    #[cfg(windows)]
    fn rotated_titles_escape_markup() {
        for ink in [0x272433ff, 0xeeeaf9ff] {
            assert!(
                label(
                    "Путь/Ёж & 42",
                    ink,
                    "Segoe UI",
                    StackMetrics::default(),
                    320
                )
                .is_some()
            );
        }
    }
}
