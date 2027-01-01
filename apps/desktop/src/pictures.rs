use super::*;
use image::{Frame, ImageFormat, ImageReader, RgbaImage};
use resvg::{tiny_skia, usvg};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::sync::Weak;

pub(super) fn pdf_image(bytes: &[u8]) -> vault::Result<(Arc<RenderImage>, u32, u32)> {
    let data = decode("page.png", bytes, 2048 * 2048, false)?;
    Ok((data.image, data.width, data.height))
}
pub(super) fn group_image(path: &str, bytes: &[u8]) -> vault::Result<(Arc<RenderImage>, [u32; 2])> {
    let d = decode(path, bytes, 16_000_000, false)?;
    Ok((d.image, [d.width, d.height]))
}
#[derive(Clone)]
struct Decoded {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
}
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    metadata: Option<(u64, std::time::SystemTime)>,
    revision: vault::Result<String>,
}

enum Source {
    Image(Vec<u8>),
    Canvas(vault::board::Board),
}

fn read_image(vault: &vault::Vault, path: &str) -> (vault::Result<String>, vault::Result<Source>) {
    if vault.is_board(path) {
        let board = vault.board(path);
        return (
            board
                .as_ref()
                .map(|b| b.file_revision().to_owned())
                .map_err(Clone::clone),
            board.map(Source::Canvas),
        );
    }
    match vault.image_snapshot(path) {
        Ok((revision, data)) => (Ok(revision), Ok(Source::Image(data))),
        Err(error) => (Err(error.clone()), Err(error)),
    }
}
type Entries = BTreeMap<String, (Stamp, vault::Result<Decoded>)>;

#[derive(Default)]
pub(super) struct Cache {
    pub(super) viewport: std::rc::Rc<media_window::Viewport>,
    zoom: Option<String>,
    pub(super) window_zoom: std::collections::HashMap<WindowId, String>,
    enlarged: BTreeSet<String>,
    canvas_theme: Option<bool>,
    request: u64,
    batch: Arc<()>,
    vault: Weak<vault::Vault>,
    next_check: usize,
    board: Weak<Vec<String>>,
    other_images: Weak<Vec<String>>,
    nested_images: Vec<Weak<Vec<String>>>,
    generation: Weak<vault::ReadingSources>,
    other_generation: Weak<vault::ReadingSources>,
    branch_pages: Vec<Weak<vault::ReadingSources>>,
    entries: Entries,
    pub(super) remote_covers: crate::bases::RemoteCovers,
    checking: bool,
    paths: Vec<String>,
    pub(super) window_paths: std::collections::HashMap<WindowId, Vec<String>>,
    live_paths: Vec<Vec<String>>,
    preview: bool,
}

// Take one distinct path from each visible panel per round. Keep the existing
// window-wide image and pixel budgets even for many views of the same file.
fn image_queue<'a>(groups: impl IntoIterator<Item = &'a [String]>) -> Vec<String> {
    let mut groups = groups
        .into_iter()
        .map(|paths| paths.iter())
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    let mut queue = vec![];
    loop {
        let start = queue.len();
        for paths in &mut groups {
            if let Some(path) = paths.find(|p| seen.insert(*p)) {
                queue.push(path.clone());
                if queue.len() == 32 {
                    return queue;
                }
            }
        }
        if queue.len() == start {
            return queue;
        }
    }
}

pub(super) fn reading_images(rows: &[vault::ReadingLine]) -> Vec<String> {
    // Keep an independent candidate limit so disabled canvases do not evict images.
    let mut seen = BTreeSet::new();
    let mut pictures = 0;
    let mut canvases = 0;
    rows.iter()
        .flat_map(|line| {
            line.picture
                .iter()
                .chain(line.canvas.iter())
                .chain(line.spans.iter().filter_map(|(_, span)| match span {
                    vault::Inline::Picture(pic) => Some(pic),
                    _ => None,
                }))
        })
        .map(|p| &p.path)
        .filter(|p| {
            let count = if p
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("canvas"))
            {
                &mut canvases
            } else {
                &mut pictures
            };
            if *count >= 32 || !seen.insert(*p) {
                return false;
            }
            *count += 1;
            true
        })
        .take(64)
        .cloned()
        .collect()
}

fn check(w: u32, h: u32, remaining: u64) -> vault::Result<()> {
    if w == 0
        || h == 0
        || w > 8192
        || h > 8192
        || u64::from(w) * u64::from(h) > remaining.min(16_000_000)
    {
        return Err("Превышен лимит размера изображения".into());
    }
    Ok(())
}

fn decode(path: &str, bytes: &[u8], remaining: u64, zoom: bool) -> vault::Result<Decoded> {
    decode_sized(path, bytes, remaining, zoom, false)
}

pub(super) fn hover_image(path: &str, bytes: &[u8]) -> vault::Result<(Arc<RenderImage>, [u32; 2])> {
    let d = decode_sized(path, bytes, 16_000_000, false, true)?;
    Ok((d.image, [d.width, d.height]))
}

// Two physical pixels per logical pixel at the largest card size.
const THUMB_W: u32 = 660;
const THUMB_H: u32 = 400;
fn decode_sized(
    path: &str,
    bytes: &[u8],
    remaining: u64,
    zoom: bool,
    thumb: bool,
) -> vault::Result<Decoded> {
    let bad = "Не удалось показать изображение";
    let mut intrinsic = None;
    let buffer = if path.to_ascii_lowercase().ends_with(".svg") {
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let svg = std::str::from_utf8(bytes).map_err(|_| bad)?;
        let tree = usvg::Tree::from_str(svg, &options).map_err(|_| bad)?;
        let size = tree.size().to_int_size();
        let (w, h) = (size.width(), size.height());
        check(w, h, remaining)?;
        intrinsic = Some((w, h));
        // A full-window preview needs its own raster, not an enlarged thumbnail.
        let scale = if thumb {
            (THUMB_W as f32 / w as f32).min(THUMB_H as f32 / h as f32)
        } else if zoom {
            (2048 / w.max(h)).max(1) as f32
        } else {
            1.
        };
        let (w, h) = (
            (w as f32 * scale).round().max(1.) as u32,
            (h as f32 * scale).round().max(1.) as u32,
        );
        check(w, h, remaining)?;
        let mut pixels = tiny_skia::Pixmap::new(w, h).ok_or(bad)?;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixels.as_mut(),
        );
        let mut raw = pixels.take();
        for p in raw.as_chunks_mut::<4>().0 {
            gpui::swap_rgba_pa_to_bgra(p)
        }
        RgbaImage::from_raw(w, h, raw).ok_or(bad)?
    } else {
        let format = ImageFormat::from_path(path).map_err(|_| bad)?;
        let reader = || ImageReader::with_format(Cursor::new(bytes), format);
        let (w, h) = reader().into_dimensions().map_err(|_| bad)?;
        check(w, h, remaining)?;
        let mut input = reader();
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(w);
        limits.max_image_height = Some(h);
        limits.max_alloc = Some(128 << 20);
        input.limits(limits);
        let decoded = input.decode().map_err(|_| bad)?;
        let mut raw = if thumb && (w > THUMB_W || h > THUMB_H) {
            intrinsic = Some((w, h));
            decoded.thumbnail(THUMB_W, THUMB_H).into_rgba8()
        } else {
            decoded.into_rgba8()
        };
        for p in raw.as_chunks_mut::<4>().0 {
            p.swap(0, 2)
        }
        raw
    };
    let (width, height) = intrinsic.unwrap_or_else(|| buffer.dimensions());
    let image = Arc::new(RenderImage::new([Frame::new(buffer)]));
    Ok(Decoded {
        image,
        width,
        height,
    })
}

impl Cache {
    pub(super) fn reset_vault(&mut self, cx: &mut Context<Desk>) {
        let request = self.request.wrapping_add(1);
        self.clear(cx);
        self.remote_covers.clear(cx);
        *self = Self {
            request,
            ..Default::default()
        };
    }
    #[cfg(test)]
    pub(super) fn dimensions(&self, path: &str) -> Option<(u32, u32)> {
        let d = self.entries.get(path)?.1.as_ref().ok()?;
        Some((d.width, d.height))
    }
    pub(super) fn view(&self, p: &vault::Picture) -> AnyElement {
        self.view_scaled(p, 1.)
    }
    pub(super) fn view_scaled(&self, p: &vault::Picture, scale: f32) -> AnyElement {
        let fallback = |msg: &str| {
            div()
                .text_sm()
                .child(format!("{msg} · {}", p.path))
                .into_any_element()
        };
        let Some((_, entry)) = self.entries.get(&p.path) else {
            return fallback(if self.paths.contains(&p.path) {
                "Загрузка"
            } else {
                "Лимит изображений на странице"
            });
        };
        let data = match entry {
            Ok(d) => d,
            Err(msg) => return fallback(msg),
        };
        let (width, height) = p.size.unwrap_or((data.width, None));
        let height = height.map_or_else(
            || width as f32 * data.height as f32 / data.width as f32,
            |h| h as f32,
        );
        div()
            .w(px(width as f32 * scale))
            .max_w_full()
            .aspect_ratio(width as f32 / height)
            .max_h(px(8192.))
            .child(img(data.image.clone()).size_full().object_fit(
                if p.size.is_some_and(|(_, h)| h.is_some()) {
                    ObjectFit::Fill
                } else {
                    ObjectFit::Contain
                },
            ))
            .into_any_element()
    }
    pub(super) fn board_image(&self, path: &str) -> Option<(Arc<RenderImage>, [u32; 2])> {
        let d = self.entries.get(path)?.1.as_ref().ok()?;
        Some((d.image.clone(), [d.width, d.height]))
    }
    pub(super) fn board_error(&self, path: &str) -> Option<&str> {
        match self.entries.get(path) {
            Some((_, Err(e))) => Some(e),
            None if !self.paths.iter().any(|p| p == path) => Some("Недоступно или превышен лимит"),
            _ => None,
        }
    }
    fn clear(&mut self, cx: &mut App) {
        for (_, data) in std::mem::take(&mut self.entries).into_values() {
            if let Ok(d) = data {
                cx.drop_image(d.image, None)
            }
        }
    }
}

impl Desk {
    pub(super) fn show_note_picture(
        &mut self,
        path: String,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target != PaneTarget::Active {
            let Some(p) = target.pane(self) else {
                return;
            };
            let source = p.state.selected.clone();
            if !target.focus(self, w, cx)
                || self
                    .tabs
                    .get(self.active)
                    .is_none_or(|t| t.n.path != source)
            {
                return;
            }
        }
        self.show_picture(Some(path), w, cx);
    }

    pub(super) fn show_picture(
        &mut self,
        path: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(file) = path.as_deref() {
            if self.block_removing_file(file, cx) {
                return;
            }
            self.visit_document(file);
        }
        self.pictures.viewport = Default::default();
        self.zoom = path;
        if self.zoom.is_some() {
            self.view_focus.focus(w, cx)
        } else {
            self.focus_document(w, cx)
        }
        cx.notify()
    }

    pub(super) fn picture_detach_button<V: 'static>(
        &self,
        path: &str,
        cx: &Context<V>,
        detach: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Option<AnyElement> {
        (!self.media_out.contains_key(path) && !self.window_move_pending()).then(|| {
            div()
                .id("detach-picture")
                .role(Role::Button)
                .aria_label(
                    self.appearance
                        .language
                        .text("Открыть в отдельном окне", "Open in separate window"),
                )
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .hover(|d| d.bg(rgba(0xffffff25)))
                .child(
                    self.appearance
                        .language
                        .text("Отдельное окно ↗", "Separate window ↗"),
                )
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    detach(s, w, cx);
                }))
                .into_any_element()
        })
    }
    pub(super) fn picture_overlay(&self, path: &str, cx: &Context<Self>) -> impl IntoElement {
        let detach = if self.can_detach_cover(path, cx) {
            self.picture_detach_button(path, cx, |s, w, cx| {
                s.detach_picture(w, cx);
            })
        } else {
            None
        };
        self.picture_layer(path, &self.pictures.viewport, detach)
            .on_click(cx.listener(|s, _, w, cx| s.show_picture(None, w, cx)))
    }

    pub(super) fn picture_layer(
        &self,
        path: &str,
        viewport: &std::rc::Rc<media_window::Viewport>,
        detach: Option<AnyElement>,
    ) -> Stateful<Div> {
        let mut label = path.to_owned();
        let content = match self.pictures.entries.get(path) {
            Some((_, Ok(data))) => {
                label.push_str(&format!("  ·  {} × {}", data.width, data.height));
                viewport.set_size([data.width, data.height]);
                let scale = viewport.scale.get();
                if let Some(z) = scale {
                    label.push_str(&format!("  ·  {:.0}%", z * 100.));
                }
                div()
                    .id("expanded-image-scroll")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&viewport.scroll)
                    .child(
                        div()
                            .min_w_full()
                            .min_h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(scale.is_none(), |d| d.size_full())
                            .when_some(scale, |d, z| {
                                d.w(px(data.width as f32 * z)).h(px(data.height as f32 * z))
                            })
                            .child(
                                img(data.image.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                    .into_any_element()
            }
            Some((_, Err(e))) => div().child(e.clone()).into_any_element(),
            None if self.pictures.enlarged.contains(path)
                && !self.pictures.paths.iter().any(|p| p == path) =>
            {
                div()
                    .child(self.appearance.language.text(
                        "Достигнут лимит изображений. Закройте другой просмотр",
                        "Image limit reached. Close another viewer",
                    ))
                    .into_any_element()
            }
            None => div()
                .child(self.appearance.language.text("Загрузка…", "Loading…"))
                .into_any_element(),
        };
        div()
            .id("picture-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .p_4()
            .gap_3()
            .bg(rgba(0x101018f5))
            .text_color(rgb(0xf5f2ff))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children(
                        [
                            ("-", "−"),
                            ("+", "+"),
                            ("1", "100%"),
                            ("0", self.appearance.language.text("Вписать", "Fit")),
                        ]
                        .map(|(key, title)| {
                            let view = viewport.clone();
                            div()
                                .id(("picture-scale", key.as_bytes()[0] as usize))
                                .role(Role::Button)
                                .cursor_pointer()
                                .px_2()
                                .rounded_md()
                                .hover(|d| d.bg(rgba(0xffffff25)))
                                .child(title)
                                .on_click(move |_, w, cx| {
                                    cx.stop_propagation();
                                    view.key(key);
                                    w.refresh();
                                })
                        }),
                    )
                    .children(detach)
                    .child(
                        div().cursor_pointer().child(
                            self.appearance
                                .language
                                .text("Закрыть  ×  Esc", "Close  ×  Esc"),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(content),
            )
    }
    pub(super) fn images(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let page = Arc::downgrade(&self.embeds.sources);
        let other = self
            .split
            .as_ref()
            .filter(|p| p.state.reading && p.file.is_none() && !p.state.empty_tabs.contains(&true));
        let readers =
            self.grid.branches.iter().map(|(_, p)| p).filter(|p| {
                p.state.reading && p.file.is_none() && !p.state.empty_tabs.contains(&true)
            });
        let branch_pages = readers
            .clone()
            .map(|p| Arc::downgrade(&p.embeds.sources))
            .collect::<Vec<_>>();
        let other_generation = other
            .map(|p| Arc::downgrade(&p.embeds.sources))
            .unwrap_or_default();
        let preview = self.preview() && !self.special_view();
        let mut live_paths: Vec<_> = self
            .media_views()
            .filter(|(h, view)| {
                self.live_for(view.e.entity_id())
                    && !view.reading
                    && (h.is_some() || (self.zoom.is_none() && self.slides.is_none()))
            })
            .map(|(_, view)| view.live_paths(&self.v, true))
            .collect();
        for link in self.visible_mirrors().filter(|l| self.live_for(l.source)) {
            if let Some(cards) = link.cards() {
                let mut paths = self
                    .link_source(link.source)
                    .map(|t| t.surface().live_paths(&self.v, false))
                    .unwrap_or_default();
                cards.assets(|asset| {
                    if let vault::LiveAsset::Picture(p) = asset
                        && paths.len() < 256
                    {
                        paths.push(p.path.clone());
                    }
                });
                live_paths.push(paths);
            }
        }
        live_paths.extend(self.pictures.window_paths.values().cloned());
        let visible: Vec<_> = self
            .displayed_pages()
            .map(|i| &self.web.items[i])
            .filter(|p| !p.suspended && p.media_kind() == Some(vault::LocalMedia::Picture))
            .filter_map(|p| p.video.clone())
            .collect();
        if !visible.is_empty() {
            live_paths.insert(0, visible);
        }
        if !self.workspace.canvas {
            for paths in &mut live_paths {
                paths.retain(|p| !self.v.is_board(p));
            }
        }
        if let Some(paths) = self.board.as_ref().and_then(|b| b.selected_card_images()) {
            live_paths.push(paths);
        }
        let images = self
            .other_file_path()
            .and_then(|_| self.split.as_ref()?.file.as_ref()?.images());
        let other_images = images.map(Arc::downgrade).unwrap_or_default();
        let shows = self
            .window_slides
            .values()
            .map(|show| &show.images)
            .collect::<Vec<_>>();
        let canvas_images: Vec<_> = self
            .board
            .iter()
            .chain(
                self.split
                    .iter()
                    .chain(self.grid.branches.iter().map(|(_, p)| p))
                    .filter_map(|p| match p.file.as_ref()? {
                        pane_file::Preview::Board(view) => Some(view.as_ref()),
                        _ => None,
                    }),
            )
            .flat_map(|board| board.base_cover_images())
            .collect();
        let nested = self
            .grid
            .branches
            .iter()
            .filter_map(|(_, p)| p.file.as_ref()?.images())
            .chain(canvas_images.iter())
            .chain(shows.iter().copied())
            .chain(
                self.window_blocks
                    .values()
                    .filter(|v| v.active)
                    .flat_map(|v| v.blocks.images()),
            )
            .chain(
                std::iter::once(&self.embeds)
                    .chain(self.split.iter().map(|p| &p.embeds))
                    .chain(self.grid.branches.iter().map(|(_, p)| &p.embeds))
                    .flat_map(|e| e.bases.images()),
            )
            .collect::<Vec<_>>();
        let cache = &mut self.pictures;
        let board = self
            .slides
            .as_ref()
            .map(|s| Arc::downgrade(&s.images))
            .or_else(|| self.board.as_ref().map(|b| Arc::downgrade(&b.images)))
            .or_else(|| self.base.as_ref().map(|v| Arc::downgrade(&v.images)))
            .unwrap_or_default();
        let enlarged: BTreeSet<_> = cache.window_zoom.values().cloned().collect();
        let source = Arc::downgrade(&self.v);
        let vault_changed = !cache.vault.ptr_eq(&source);
        let canvas_theme = self.workspace.canvas.then_some(self.appearance.light);
        let lang = self.appearance.language;
        let new = vault_changed
            || canvas_theme != cache.canvas_theme
            || enlarged != cache.enlarged
            || preview != cache.preview
            || live_paths != cache.live_paths
            || !board.ptr_eq(&cache.board)
            || !other_images.ptr_eq(&cache.other_images)
            || nested.len() != cache.nested_images.len()
            || nested
                .iter()
                .zip(&cache.nested_images)
                .any(|(a, b)| !Arc::downgrade(a).ptr_eq(b))
            || !page.ptr_eq(&cache.generation)
            || !other_generation.ptr_eq(&cache.other_generation)
            || branch_pages.len() != cache.branch_pages.len()
            || branch_pages
                .iter()
                .zip(&cache.branch_pages)
                .any(|(a, b)| !a.ptr_eq(b))
            || cache.zoom != self.zoom;
        if new {
            cache.request = cache.request.wrapping_add(1);
            cache.batch = Arc::new(());
            cache.vault = source;
            if cache.canvas_theme != canvas_theme {
                cache.canvas_theme = canvas_theme;
                cache.entries.retain(|p, (_, data)| {
                    if !self.v.is_board(p) {
                        return true;
                    }
                    if let Ok(d) = data {
                        cx.drop_image(d.image.clone(), None)
                    }
                    false
                });
            }
            if vault_changed || cache.zoom != self.zoom || cache.enlarged != enlarged {
                cache.clear(cx);
            }
            cache.zoom = self.zoom.clone();
            cache.enlarged = enlarged;
            cache.board = board;
            cache.other_images = other_images;
            cache.nested_images = nested.iter().map(|a| Arc::downgrade(a)).collect();
            cache.generation = page.clone();
            cache.other_generation = other_generation;
            cache.branch_pages = branch_pages;
            cache.checking = false;
            cache.paths.clear();
            cache.live_paths = live_paths;
            cache.preview = preview;
            if let Some(path) = &self.zoom {
                cache.paths = image_queue(
                    std::iter::once(std::slice::from_ref(path))
                        .chain(shows.iter().map(|v| v.as_slice()))
                        .chain(cache.live_paths.iter().map(Vec::as_slice)),
                );
            } else if let Some(show) = &self.slides {
                cache.paths = image_queue(
                    std::iter::once(show.images.as_slice())
                        .chain(shows.iter().map(|v| v.as_slice()))
                        .chain(cache.live_paths.iter().map(Vec::as_slice)),
                );
            } else {
                let active = self
                    .board
                    .as_ref()
                    .map(|b| &b.images)
                    .or_else(|| self.base.as_ref().map(|b| &b.images));
                let pages = preview
                    .then_some(self.page.as_slice())
                    .into_iter()
                    .chain(other.into_iter().chain(readers).map(|p| p.page.as_slice()))
                    .map(|rows| {
                        let mut paths = reading_images(rows);
                        if canvas_theme.is_none() {
                            paths.retain(|p| !self.v.is_board(p));
                        }
                        paths
                    })
                    .collect::<Vec<_>>();
                cache.paths = image_queue(
                    active
                        .into_iter()
                        .chain(images)
                        .chain(nested)
                        .map(|paths| paths.as_slice())
                        .chain(cache.live_paths.iter().chain(&pages).map(Vec::as_slice)),
                );
            }
            if canvas_theme.is_none() {
                cache.paths.retain(|p| !self.v.is_board(p));
            }
            if !cache.enlarged.is_empty() {
                let mut priority = self.zoom.iter().cloned().collect::<Vec<_>>();
                priority.extend(
                    cache
                        .enlarged
                        .iter()
                        .filter(|p| Some(*p) != self.zoom.as_ref())
                        .cloned(),
                );
                priority.extend(
                    cache
                        .paths
                        .iter()
                        .filter(|p| !cache.enlarged.contains(*p) && Some(*p) != self.zoom.as_ref())
                        .cloned(),
                );
                priority.truncate(32);
                cache.paths = priority;
            }
            // Scrolling a card grid changes only part of the window queue.
            // Keep overlapping images painted until their revisions are checked.
            cache.entries.retain(|path, (_, data)| {
                if cache.paths.contains(path) && data.is_ok() {
                    return true;
                }
                if let Ok(d) = data {
                    cx.drop_image(d.image.clone(), None)
                }
                false
            });
        }
        if (!new && !refresh) || cache.checking || cache.paths.is_empty() {
            return;
        }
        cache.checking = true;
        let paths = cache.paths.clone();
        let batch = Arc::downgrade(&cache.batch);
        let known = cache
            .entries
            .iter()
            .map(|(p, (s, d))| (p.clone(), (s.clone(), d.as_ref().ok().cloned())))
            .collect::<BTreeMap<_, _>>();
        let vault = self.v.clone();
        let mut zoom = cache.enlarged.clone();
        zoom.extend(cache.zoom.iter().cloned());
        let verify_index = cache.next_check % paths.len();
        cache.next_check = if new {
            0
        } else {
            (verify_index + 1) % paths.len()
        };
        let job = cx.background_executor().spawn(async move {
            // Check metadata for all files, and verify one file's contents
            // per refresh even when every timestamp and length is unchanged.
            // Only the zoomed path gets full resolution, even alongside slide shows.
            let stamps = paths
                .into_iter()
                .map(|p| {
                    let meta = if vault.is_board(&p) {
                        vault.board_stamp(&p)
                    } else {
                        vault.image_stamp(&p)
                    };
                    (p, meta)
                })
                .collect::<Vec<_>>();
            let mut verified = None;
            if !new
                && stamps
                    .iter()
                    .all(|(p, meta)| known.get(p).is_some_and(|(s, _)| s.metadata == *meta))
            {
                let path = &stamps[verify_index].0;
                let image = read_image(&vault, path);
                if known[path].0.revision == image.0 {
                    return None;
                }
                verified = Some(image);
            }
            let mut remaining = 24_000_000u64;
            let mut entries = Entries::new();
            for (i, (p, metadata)) in stamps.into_iter().enumerate() {
                if page.strong_count() == 0 || batch.strong_count() == 0 {
                    return None;
                }
                let (revision, bytes) = if i == verify_index {
                    verified.take()
                } else {
                    None
                }
                .unwrap_or_else(|| read_image(&vault, &p));
                let stamp = Stamp { metadata, revision };
                let value = bytes.and_then(|b| {
                    if let Some((old, Some(data))) = known.get(&p)
                        && old.revision == stamp.revision
                        && u64::from(data.width) * u64::from(data.height) <= remaining
                    {
                        return Ok(data.clone());
                    }
                    match b {
                        Source::Image(bytes) => decode(&p, &bytes, remaining, zoom.contains(&p)),
                        Source::Canvas(board) => {
                            let light = canvas_theme.ok_or("Canvas disabled")?;
                            let data =
                                board::thumbnail::render(board, p.clone(), light, lang, || {
                                    batch.strong_count() == 0
                                })?;
                            let (image, [width, height]) =
                                data.picture.ok_or("Canvas image unavailable")?;
                            check(width, height, remaining)?;
                            Ok(Decoded {
                                image,
                                width,
                                height,
                            })
                        }
                    }
                });
                if let Ok(d) = &value {
                    remaining -= u64::from(d.width) * u64::from(d.height)
                }
                entries.insert(p, (stamp, value));
            }
            Some(entries)
        });
        let request = cache.request;
        cx.spawn(async move |this, cx| {
            let entries = job.await;
            let _ = this.update(cx, |s, cx| {
                if request != s.pictures.request {
                    return;
                }
                s.pictures.checking = false;
                if let Some(entries) = entries {
                    for (path, (_, old)) in std::mem::replace(&mut s.pictures.entries, entries) {
                        if let Ok(data) = old
                            && !s
                                .pictures
                                .entries
                                .get(&path)
                                .and_then(|(_, value)| value.as_ref().ok())
                                .is_some_and(|next| Arc::ptr_eq(&data.image, &next.image))
                        {
                            cx.drop_image(data.image, None);
                        }
                    }
                    cx.notify()
                }
            });
        })
        .detach()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_budget_keeps_later_views_visible_and_skips_duplicate_paths() {
        let board = (0..32).map(|n| format!("b{n}")).collect::<Vec<_>>();
        let note = ["b0".to_string(), "img".to_string(), "last".to_string()];
        let extra = ["img".to_string(), "other".to_string()];
        let paths = super::image_queue([board.as_slice(), &note, &extra]);
        assert_eq!(paths.len(), 32);
        assert_eq!(paths[..5], ["b0", "img", "other", "b1", "last"]);
        assert_eq!(paths.last().unwrap(), "b28");
        assert_eq!(super::image_queue([&note[..], &note[..]]), note);
    }
    use super::{Cursor, ImageFormat, RgbaImage, decode};
    #[test]
    fn svg_dimensions_color_limits_and_external_references() {
        let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="2"><rect fill="red" width="2" height="2"/><image xlink:href="file:///not-an-image" x="2" width="2" height="2"/></svg>"#;
        let d = decode("a.svg", svg, 8, false).unwrap();
        assert_eq!((d.width, d.height), (4, 2));
        let data = d.image.as_bytes(0).unwrap();
        assert_eq!(&data[0..4], &[0, 0, 255, 255]);
        assert_eq!(&data[12..16], &[0; 4]);
        assert!(decode("a.svg", svg, 7, false).is_err());
        assert!(decode("bad.svg", b"not svg", 10, false).is_err());
        let zoom = decode("a.svg", svg, 4_194_304, true).unwrap();
        assert_eq!((zoom.width, zoom.height), (4, 2));
        assert_eq!(zoom.image.as_bytes(0).unwrap().len(), 2048 * 1024 * 4);
    }

    #[test]
    fn hover_limits_pixels_before_and_after_downsampling() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="3000" height="1000"/>"#;
        let (image, size) = super::hover_image("x.svg", svg).unwrap();
        assert_eq!(size, [3000, 1000]);
        assert_eq!(image.as_bytes(0).unwrap().len(), 660 * 220 * 4);
        let big = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8193" height="1"/>"#;
        assert!(super::hover_image("x.svg", big).is_err());
        let mut bytes = Cursor::new(Vec::new());
        RgbaImage::new(900, 1800)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        let (image, size) = super::hover_image("x.png", bytes.get_ref()).unwrap();
        assert_eq!(size, [900, 1800]);
        assert_eq!(image.as_bytes(0).unwrap().len(), 200 * 400 * 4);
    }

    #[test]
    fn raster_bgra_and_malformed_input() {
        let mut bytes = Cursor::new(Vec::new());
        RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 200]))
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        let data = bytes.into_inner();
        let d = decode("a.PNG", &data, 6, false).unwrap();
        assert_eq!(&d.image.as_bytes(0).unwrap()[..4], &[3, 2, 1, 200]);
        assert!(decode("a.png", &data, 5, false).is_err());
        assert!(decode("a.png", b"broken", 6, false).is_err());
    }
}
