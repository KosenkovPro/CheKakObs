use super::*;
mod annotations;
mod colors;
mod commands;
mod continuous;
mod controls;
mod destination;
mod find;
mod history;
mod spread;
pub(crate) use find::SearchOptions;
mod mcp;
mod outline;
mod paging;
mod portable;
mod region;
mod sidebar_state;
mod thumbnails;
mod zoom;
use std::collections::BTreeMap;
use vault::PdfTarget;

#[derive(Clone)]
pub(crate) enum InlineHost {
    Editor(std::rc::Weak<live::pdfs::Slot>),
    Reader(PaneTarget, usize, std::sync::Weak<vault::ReadingSources>),
}
#[derive(Clone, Copy)]
pub(crate) enum CardAction {
    Step(i32),
    Original,
    Link,
    Embed,
}
impl CardAction {
    pub(crate) fn menu(
        lang: vault::UiLanguage,
        page: u32,
        count: Option<u32>,
        reset: bool,
    ) -> Vec<(&'static str, Self)> {
        let mut items = vec![
            (
                lang.text("Копировать ссылку на страницу", "Copy link to page"),
                Self::Link,
            ),
            (
                lang.text("Копировать встраивание страницы", "Copy page embed"),
                Self::Embed,
            ),
        ];
        if page > 1
            && let Ok(step) = i32::try_from(page - 1)
        {
            items.push((
                lang.text("Первая страница", "First page"),
                Self::Step(-step),
            ));
        }
        if let Some(last) = count.filter(|&n| n > page)
            && let Ok(step) = i32::try_from(last - page)
        {
            items.push((
                lang.text("Последняя страница", "Last page"),
                Self::Step(step),
            ));
        }
        if reset {
            items.push((
                lang.text("Вернуться к исходной странице", "Return to original page"),
                Self::Original,
            ));
        }
        items
    }
}
impl InlineHost {
    fn original(&self, s: &Desk) -> Option<u32> {
        match self {
            Self::Editor(weak) => weak.upgrade()?.original_page(),
            Self::Reader(pane, index, _) => {
                let rows = if *pane == PaneTarget::Active {
                    &s.page
                } else {
                    &pane.pane(s)?.page
                };
                rows.get(*index)?.pdf_initial
            }
        }
    }

    pub(crate) fn activate(
        &self,
        s: &mut Desk,
        target: &PdfTarget,
        action: CardAction,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        if s.v.local_media(&target.path) != Some(vault::LocalMedia::Pdf) {
            return;
        }
        let step = match action {
            CardAction::Step(n) => n,
            _ => 0,
        };
        let page = target.page.saturating_add_signed(step).max(1);
        let change = match action {
            CardAction::Original => self.original(s),
            CardAction::Step(n) if n != 0 => Some(page),
            _ => None,
        };
        if step > 0 && !s.pdf.page_count(target).is_some_and(|count| page <= count) {
            return;
        }
        match self {
            Self::Editor(weak) => {
                let Some(slot) = weak
                    .upgrade()
                    .filter(|slot| slot.valid(s, cx) && slot.target().as_ref() == Some(target))
                else {
                    return;
                };
                if let Some(page) = change {
                    slot.page.set(page);
                } else if matches!(action, CardAction::Step(0)) && slot.parent != w.window_handle()
                {
                    let parent = slot.parent;
                    let desk = cx.entity().downgrade();
                    let target = target.clone();
                    cx.defer(move |cx| {
                        let _ = parent.update(cx, |_, main, cx| {
                            let _ = desk.update(cx, |s, cx| {
                                if slot.valid(s, cx) && slot.target().as_ref() == Some(&target) {
                                    main.activate_window();
                                    s.open_pdf(target, main, cx);
                                }
                            });
                        });
                    });
                    return;
                }
            }
            Self::Reader(pane, index, generation) => {
                if !s
                    .generation(*pane)
                    .is_some_and(|g| generation.ptr_eq(&Arc::downgrade(g)))
                {
                    return;
                }
                let rows = if *pane == PaneTarget::Active {
                    if !s.preview() || s.special_view() || s.graph.is_some() {
                        return;
                    }
                    &mut s.page
                } else if let Some(p) = pane.pane_mut(s).filter(|p| p.state.reading) {
                    &mut p.page
                } else {
                    return;
                };
                let Some(current) = rows
                    .get_mut(*index)
                    .and_then(|line| line.pdf.as_mut())
                    .filter(|p| **p == *target)
                else {
                    return;
                };
                if let Some(page) = change {
                    current.page = page;
                }
            }
        }
        if matches!(action, CardAction::Link | CardAction::Embed) {
            let from = match self {
                Self::Editor(slot) => slot.upgrade().and_then(|v| v.note(s)),
                Self::Reader(PaneTarget::Active, ..) => {
                    s.tabs.get(s.active).map(|t| t.n.path.clone())
                }
                Self::Reader(pane, ..) => pane.pane(s).map(|p| p.state.selected.clone()),
            };
            let Some(from) = from else { return };
            match s.v.new_link(
                &from,
                &target.path,
                &format!("#page={page}"),
                None,
                s.workspace.links,
            ) {
                Ok(link) => {
                    let value = if matches!(action, CardAction::Embed) {
                        format!("!{link}")
                    } else {
                        link
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(value));
                    s.status = format!("Ссылка на страницу {page} скопирована");
                }
                Err(e) => s.status = e,
            }
        } else if matches!(action, CardAction::Step(0)) {
            s.open_pdf(target.clone(), w, cx);
        }
        cx.notify();
    }
}

type Key = (String, u32, bool);
type Stamp = Option<(u64, std::time::SystemTime)>;
const META_LIMIT: usize = 512 * 1024;
#[derive(Clone, PartialEq, Eq)]
enum Highlight {
    Link([u32; 4]),
    Manual(vault::PdfTextSelection),
}
struct PreviewText {
    layer: Arc<vault::PdfText>,
    lines: std::cell::RefCell<std::collections::VecDeque<(Highlight, Vec<[f32; 4]>)>>,
}
impl PreviewText {
    // The layer belongs to one immutable page in the stamped bitmap cache.
    fn highlight(&self, key: Highlight, page: u32, stamp: Stamp) -> Vec<[f32; 4]> {
        let mut cache = self.lines.borrow_mut();
        if let Some((_, lines)) = cache.iter().find(|(k, _)| k == &key) {
            return lines.clone();
        }
        let range = match &key {
            Highlight::Link(points) => self.layer.imported_selection(*points),
            Highlight::Manual(saved) => saved
                .restore_page(page, &self.layer, stamp)
                .map(|h| h.range),
        };
        let mut lines = Vec::new();
        if let Some(range) = range {
            for rect in self.layer.rects(range) {
                if lines.len() == 512 {
                    lines.clear();
                    break;
                }
                lines.push(rect.map(|x| f32::from(x) / 65535.));
            }
        }
        if cache.len() >= 64 {
            cache.pop_front();
        }
        cache.push_back((key, lines.clone()));
        lines
    }
}
struct Page {
    darkened: bool,
    content_bounds: Option<[f32; 4]>,
    preview_text: Option<PreviewText>,
    annotations: Vec<vault::PdfAnnotation>,
    annotation_digest: Option<String>,
    geometry: Option<vault::PdfGeometry>,
    image: Arc<RenderImage>,
    count: u32,
    width: u32,
    height: u32,
}
struct Cached {
    requested_text: bool,
    requested_geometry: bool,
    stamp: Stamp,
    result: vault::Result<Page>,
}
#[derive(Default)]
pub(super) struct Pdf {
    pub active: Option<PdfTarget>,
    history: BTreeMap<String, history::Trail>,
    history_epoch: u64,
    pub find: Option<find::Find>,
    region: Option<region::Region>,
    browse_annotations: bool,
    annotation_scroll: UniformListScrollHandle,
    annotation_page: std::cell::Cell<Option<u32>>,
    annotation_epoch: usize,
    reveal_mark: std::rc::Rc<std::cell::Cell<bool>>,
    sidebar: Option<thumbnails::Sidebar>,
    sidebar_epoch: usize,
    sidebar_memory: Option<vault::PdfSidebarState>,
    parked_outline: Option<outline::Outline>,
    pub tabs: Vec<vault::PdfState>,
    pub(super) windows: std::collections::HashMap<WindowId, PreviewQueue>,
    cache: BTreeMap<Key, Cached>,
    tinting: bool,
    busy: bool,
    requested: Option<Key>,
    generation: Arc<()>,
    zoom: i32,
    zoom_remainder: f32,
    destination: Option<destination::Pending>,
    arrival: std::rc::Rc<std::cell::Cell<Option<(u32, Pixels, bool)>>>,
    width_anchor: std::rc::Rc<std::cell::Cell<Option<(u32, f32, f32)>>>,
    pub scroll: ScrollHandle,
    entry: Option<controls::PageEntry>,
    message: String,
}
impl Pdf {
    pub(super) fn invalidate_move(&mut self, old: &str, new: &str, cx: &mut App) {
        let affected = |path: &str| {
            vault::relocated(path, old, new).is_some() || vault::relocated(path, new, old).is_some()
        };
        self.history.retain(|path, _| !affected(path));
        // A single render job may serve several panes, including inline previews.
        if self.busy {
            self.generation = Arc::new(());
            self.busy = false;
            self.requested = None;
        }
        self.cache.retain(|key, cached| {
            if !affected(&key.0) {
                return true;
            }
            if let Ok(page) = &cached.result {
                cx.drop_image(page.image.clone(), None);
            }
            false
        });
    }
}
fn key(target: &PdfTarget) -> Key {
    (target.path.clone(), target.page, false)
}

fn selection_fragment(t: &PdfTarget, points: [u32; 4]) -> String {
    let [i, a, j, b] = points;
    let mut fragment = format!("#page={}&selection={i},{a},{j},{b}", t.page);
    if t.selection() == Some(points)
        && let Some(color) = t.color
    {
        fragment.push_str(&format!(
            "&color={},{},{}",
            color >> 16,
            (color >> 8) & 255,
            color & 255
        ));
    }
    fragment
}

const PAGE_LIMIT: usize = 6;

// Visible pages across every pane precede all speculative requests. Each
// pane needs at most PAGE_LIMIT distinct candidates for the shared cache.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct PreviewQueue {
    text_pages: std::collections::BTreeSet<Key>,
    visible: Vec<PdfTarget>,
    nearby: Vec<PdfTarget>,
}
impl PreviewQueue {
    pub(crate) fn add(&mut self, t: &PdfTarget, visible: bool) -> bool {
        if t.selection().is_some() {
            self.text_pages.insert(key(t));
        }
        if let Some(old) = self
            .visible
            .iter_mut()
            .chain(&mut self.nearby)
            .find(|p| p.path == t.path && p.page == t.page)
        {
            // Different embeds can share the bitmap but only one needs a crop.
            if t.needs_geometry() && !old.needs_geometry() {
                *old = t.clone();
            }
        } else if visible {
            self.visible.push(t.clone())
        } else {
            self.nearby.push(t.clone())
        }
        self.visible.len() + self.nearby.len() >= PAGE_LIMIT
    }
    fn reader(rows: &[vault::ReadingLine], scroll: &ScrollHandle) -> Self {
        Self::reader_pages(rows, scroll, &BTreeMap::new(), None)
    }
    pub(super) fn reader_pages(
        rows: &[vault::ReadingLine],
        scroll: &ScrollHandle,
        pages: &BTreeMap<usize, PdfTarget>,
        indices: Option<&[usize]>,
    ) -> Self {
        let mut q = Self::default();
        let start = scroll.top_item().min(rows.len());
        let end = scroll
            .bottom_item()
            .saturating_add(1)
            .clamp(start, rows.len());
        let (first, last, count) = indices.map_or((start, end, rows.len()), |ids| {
            (
                ids.partition_point(|&i| i < start),
                ids.partition_point(|&i| i < end),
                ids.len(),
            )
        });
        for pos in (first..last).chain(last..count).chain((0..first).rev()) {
            let i = indices.map_or(pos, |ids| ids[pos]);
            if let Some(t) = pages.get(&i).or(rows[i].pdf.as_ref())
                && !scroll
                    .bounds_for_item(i)
                    .is_some_and(|b| b.size.height == px(0.))
                && q.add(t, i >= start && i < end)
            {
                break;
            }
        }
        q
    }
}
// Full document views already occupy the front of the queue. Give each
// reader a turn before asking any of them for a second distinct page.
fn queue_readers<'a>(
    keys: &mut Vec<Key>,
    readers: impl Iterator<Item = impl Iterator<Item = &'a PdfTarget>>,
) {
    let mut readers = readers.collect::<Vec<_>>();
    while keys.len() < PAGE_LIMIT {
        let start = keys.len();
        for pages in &mut readers {
            if let Some(t) = pages.find(|t| {
                !keys
                    .iter()
                    .any(|(path, page, _)| *page == t.page && path == &t.path)
            }) {
                keys.push(key(t));
                if keys.len() == PAGE_LIMIT {
                    return;
                }
            }
        }
        if keys.len() == start {
            break;
        }
    }
}

#[cfg(windows)]
fn raster_at(bytes: &[u8], number: u32, [max_w, max_h]: [f32; 2]) -> vault::Result<(Vec<u8>, u32)> {
    use windows::{
        Data::Pdf::{PdfDocument, PdfPageRenderOptions},
        Graphics::Imaging::BitmapEncoder,
        Storage::Streams::{
            Buffer, DataReader, DataWriter, InMemoryRandomAccessStream, InputStreamOptions,
        },
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: local guard balances successful initialization on this worker thread.
            unsafe { RoUninitialize() }
        }
    }
    let error = |e: windows::core::Error| format!("Ошибка PDF · {e}");
    // SAFETY: synchronous worker scope, no apartment-bound handles escape.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(error)?;
    let _apartment = Apartment;
    let input = InMemoryRandomAccessStream::new().map_err(error)?;
    let writer = DataWriter::new().map_err(error)?;
    writer.WriteBytes(bytes).map_err(error)?;
    let buffer = writer.DetachBuffer().map_err(error)?;
    let written = input
        .WriteAsync(&buffer)
        .map_err(error)?
        .join()
        .map_err(error)?;
    if written as usize != bytes.len() {
        return Err("Не удалось прочитать PDF полностью".into());
    }
    input.Seek(0).map_err(error)?;
    let doc = PdfDocument::LoadFromStreamAsync(&input)
        .map_err(error)?
        .join()
        .map_err(|_| "Не удалось открыть PDF · проверьте документ и защиту паролем")?;
    let count = doc.PageCount().map_err(error)?;
    if number == 0 || number > count {
        return Err(format!("Страница {number} вне документа · всего {count}"));
    }
    let page = doc.GetPage(number - 1).map_err(error)?;
    let size = page.Size().map_err(error)?;
    if !size.Width.is_finite() || !size.Height.is_finite() || size.Width <= 0. || size.Height <= 0.
    {
        return Err("Неверный размер страницы".into());
    }
    let scale = (max_w / size.Width).min(max_h / size.Height);
    let options = PdfPageRenderOptions::new().map_err(error)?;
    options
        .SetDestinationWidth((size.Width * scale).round().clamp(1., max_w) as u32)
        .map_err(error)?;
    options
        .SetDestinationHeight((size.Height * scale).round().clamp(1., max_h) as u32)
        .map_err(error)?;
    options
        .SetBitmapEncoderId(BitmapEncoder::PngEncoderId().map_err(error)?)
        .map_err(error)?;
    let out = InMemoryRandomAccessStream::new().map_err(error)?;
    page.RenderWithOptionsToStreamAsync(&out, &options)
        .map_err(error)?
        .join()
        .map_err(error)?;
    page.Close().map_err(error)?;
    let len = out.Size().map_err(error)?;
    if !(1..=24 << 20).contains(&len) {
        return Err("Недопустимый размер изображения PDF".into());
    }
    let len = len as u32;
    out.Seek(0).map_err(error)?;
    let buffer = Buffer::Create(len).map_err(error)?;
    let data = out
        .ReadAsync(&buffer, len, InputStreamOptions::None)
        .map_err(error)?
        .join()
        .map_err(error)?;
    let mut png = vec![0; len as usize];
    DataReader::FromBuffer(&data)
        .map_err(error)?
        .ReadBytes(&mut png)
        .map_err(error)?;
    Ok((png, count))
}
struct Frame {
    sheet_mm: Option<[f64; 2]>,
    png: Vec<u8>,
    count: u32,
    metadata: Option<(vault::PdfGeometry, Vec<vault::PdfAnnotation>)>,
}
// Keep the default identical across workers and platforms. Only opt in to
// the legacy Windows path explicitly when diagnosing a particular document.
fn pdf_renderer() -> &'static str {
    #[cfg(windows)]
    if std::env::var_os("CK_PDF_RENDERER").as_deref() == Some(std::ffi::OsStr::new("winrt")) {
        return "winrt";
    }
    "hayro"
}

fn raster_snapshot(
    bytes: Vec<u8>,
    number: u32,
    bounds: [f32; 2],
    geometry: bool,
) -> vault::Result<Frame> {
    #[cfg(windows)]
    if pdf_renderer() == "winrt" {
        let (png, count) = raster_at(&bytes, number, bounds)?;
        let metadata = if geometry {
            vault::PdfGeometry::read(bytes, number, count)
        } else {
            None
        };
        return Ok(Frame {
            sheet_mm: None,
            png,
            count,
            metadata,
        });
    }
    portable::raster(bytes, number, bounds, geometry, false)
}

// Worker protocol: one bounded snapshot on stdin, one page on stdout.
// A zero page count denotes a renderer error encoded in UTF-8.
pub(super) fn worker(mode: &str) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut input = std::io::stdin().lock();
    let mut page = [0u8; 4];
    input.read_exact(&mut page)?;
    let mut bytes = Vec::new();
    input.take((64 << 20) + 1).read_to_end(&mut bytes)?;
    let geometry = mode == "--pdf-render-stdio"
        && page != [0; 4]
        && std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--geometry"));
    let proof = mode == "--pdf-render-stdio"
        && page != [0; 4]
        && std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--print-proof"));
    let mut sheet_mm = None;
    let mut metadata = None;
    let (body, count) = if bytes.len() > 64 << 20 || !bytes.starts_with(b"%PDF-") {
        (b"Invalid PDF".to_vec(), 0)
    } else if mode == "--pdf-outline-stdio"
        && std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--count-only"))
    {
        vault::pdf_page_count(std::mem::take(&mut bytes))
            .map(|count| (Vec::new(), count))
            .unwrap_or_else(|e| (e.into_bytes(), 0))
    } else if mode == "--pdf-outline-stdio" {
        vault::pdf_outline(std::mem::take(&mut bytes))
            .and_then(|(sections, count)| {
                let body = serde_json::to_vec(&sections).map_err(|e| e.to_string())?;
                if body.len() > 24 << 20 {
                    return Err("Слишком большое оглавление PDF".into());
                }
                Ok((body, count))
            })
            .unwrap_or_else(|e| (e.into_bytes(), 0))
    } else if mode == "--pdf-render-stdio"
        && std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--text-page"))
    {
        vault::pdf_text_page(bytes, u32::from_le_bytes(page))
            .and_then(|(layers, count)| {
                let body = serde_json::to_vec(&layers).map_err(|e| e.to_string())?;
                if body.len() > 4 << 20 {
                    return Err("Слишком большой текстовый слой страницы".into());
                }
                Ok((body, count))
            })
            .unwrap_or_else(|e| (e.into_bytes(), 0))
    } else if page == [0; 4] {
        vault::pdf_text(std::mem::take(&mut bytes))
            .and_then(|pages| {
                let body = serde_json::to_vec(&pages).map_err(|e| e.to_string())?;
                if body.len() > 24 << 20 {
                    return Err("Слишком большой текстовый слой PDF".into());
                }
                Ok((body, pages.len() as u32))
            })
            .unwrap_or_else(|e| (e.into_bytes(), 0))
    } else {
        let render = if proof {
            portable::raster(bytes, u32::from_le_bytes(page), [2048.; 2], false, true)
        } else {
            raster_snapshot(
                bytes,
                u32::from_le_bytes(page),
                match mode {
                    "--pdf-thumbnail-stdio"
                        if std::env::args_os().nth(2).as_deref()
                            == Some(std::ffi::OsStr::new("--preview")) =>
                    {
                        [660., 400.]
                    }
                    "--pdf-thumbnail-stdio" => [256.; 2],
                    _ => [2048.; 2],
                },
                geometry,
            )
        };
        render
            .map(|frame| {
                sheet_mm = frame.sheet_mm;
                metadata = frame.metadata.map(|(matrix, marks)| (matrix.0, marks));
                (frame.png, frame.count)
            })
            .unwrap_or_else(|e| (e.into_bytes(), 0))
    };
    let mut output = std::io::stdout().lock();
    output.write_all(&count.to_le_bytes())?;
    if count != 0 && proof {
        // Only proof frames carry two little-endian lengths. Zero means unknown.
        for mm in sheet_mm.unwrap_or([0.; 2]) {
            output.write_all(&mm.to_le_bytes())?;
        }
    }
    if count != 0 && geometry {
        let header = loop {
            if let Ok(data) = serde_json::to_vec(&metadata)
                && data.len() <= META_LIMIT
            {
                break data;
            }
            let Some((_, marks)) = &mut metadata else {
                break b"null".to_vec();
            };
            // Optional previews must never displace a usable geometry snapshot.
            if marks.iter().any(|a| a.comment.is_some()) {
                for a in marks {
                    a.comment = None;
                }
            } else if marks.iter().any(|a| a.target_view.is_some()) {
                for a in marks {
                    a.target_view = None;
                }
            } else if marks.iter().any(|a| a.kind.is_some()) {
                for a in marks {
                    a.kind = None;
                    a.target_page = None;
                    a.target_view = None;
                }
            } else if marks.iter().any(|a| !a.lines.is_empty()) {
                for a in marks {
                    a.lines.clear();
                }
            } else {
                break b"null".to_vec();
            }
        };
        output.write_all(&(header.len() as u32).to_le_bytes())?;
        output.write_all(&header)?;
    }
    output.write_all(&body)?;
    output.flush()
}
pub(crate) fn count_pages(bytes: &[u8], cancel: impl Fn() -> bool) -> vault::Result<u32> {
    isolated_until(bytes, 0, &["--pdf-outline-stdio", "--count-only"], cancel)
        .map(|(_, count)| count)
}
fn isolated_until(
    bytes: &[u8],
    page: u32,
    args: &[&str],
    cancel: impl Fn() -> bool,
) -> vault::Result<(Vec<u8>, u32)> {
    use std::{
        io::{Read, Write},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let err = |e: std::io::Error| format!("Процесс PDF · {e}");
    #[cfg(not(test))]
    let exe = std::env::current_exe().map_err(err)?;
    // The unit-test executable has the Rust test harness as its entry point.
    #[cfg(test)]
    let exe = crate::test_worker_executable().map_err(err)?;
    if cancel() {
        return Err("Предпросмотр отменён".into());
    }
    let mut command = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(err)?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let response = std::thread::scope(|scope| -> vault::Result<Vec<u8>> {
        let io = scope.spawn(move || -> std::io::Result<Vec<u8>> {
            input.write_all(&page.to_le_bytes())?;
            input.write_all(bytes)?;
            drop(input);
            let mut payload = Vec::new();
            output
                .take((24 << 20) + 5 + (4 + META_LIMIT) as u64)
                .read_to_end(&mut payload)?;
            Ok(payload)
        });
        let start = Instant::now();
        loop {
            if cancel() {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Предпросмотр отменён".into());
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(status)) => {
                    return Err(format!("Процесс PDF завершился с ошибкой · {status}"));
                }
                Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(12))
                }
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(other
                        .err()
                        .map_or_else(|| "Превышено время открытия PDF".to_string(), err));
                }
            }
        }
        io.join()
            .map_err(|_| "Не удалось прочитать страницу")?
            .map_err(err)
    })?;
    if response.len() < 4
        || response.len()
            > (24 << 20)
                + 4
                + if args.contains(&"--geometry") {
                    4 + META_LIMIT
                } else if args.contains(&"--print-proof") {
                    16
                } else {
                    0
                }
    {
        return Err("Некорректный ответ процесса PDF".into());
    }
    let count = u32::from_le_bytes(response[..4].try_into().unwrap());
    if count == 0 {
        return Err(String::from_utf8_lossy(&response[4..]).into_owned());
    }
    if count < page {
        return Err("Неверное число страниц PDF".into());
    }
    Ok((response[4..].to_vec(), count))
}
pub(crate) struct ExportPage {
    pub image: Arc<RenderImage>,
    pub count: u32,
    pub sheet_mm: Option<[f64; 2]>,
}

/// Generated PDFs follow the same child-process limits as vault documents.
pub(crate) fn export_page(
    bytes: &[u8],
    page: u32,
    cancel: impl Fn() -> bool,
) -> vault::Result<ExportPage> {
    let (payload, count) = isolated_until(
        bytes,
        page,
        &["--pdf-render-stdio", "--print-proof"],
        &cancel,
    )?;
    if cancel() || page == 0 || count < page {
        return Err("Страница PDF недоступна".into());
    }
    let (header, png) = payload
        .split_at_checked(16)
        .ok_or("Нет заголовка страницы PDF")?;
    let size = [
        f64::from_le_bytes(header[..8].try_into().unwrap()),
        f64::from_le_bytes(header[8..].try_into().unwrap()),
    ];
    let sheet_mm = size
        .iter()
        .all(|mm| mm.is_finite() && *mm > 0.)
        .then_some(size);
    let (image, _, _) = pictures::pdf_image(png)?;
    Ok(ExportPage {
        image,
        count,
        sheet_mm,
    })
}

pub(super) fn hover_page(
    v: &Vault,
    t: PdfTarget,
    cancel: impl Fn() -> bool,
) -> vault::Result<preview::Content> {
    let stamp = v.pdf_stamp(&t.path).ok_or("PDF недоступен")?;
    let bytes = v.pdf_bytes(&t.path)?;
    let (png, count) = isolated_until(
        &bytes,
        t.page,
        &["--pdf-thumbnail-stdio", "--preview"],
        &cancel,
    )?;
    if cancel() {
        return Err("Предпросмотр отменён".into());
    }
    if v.pdf_stamp(&t.path) != Some(stamp) {
        return Err("PDF изменился во время предпросмотра".into());
    }
    let (image, width, height) = pictures::pdf_image(&png)?;
    Ok(preview::Content {
        media: None,
        canvas: None,
        base: None,
        lines: vec![],
        pages: Default::default(),
        path: t.path,
        text: format!("Стр. {} из {count}", t.page),
        picture: Some((image, [width, height])),
    })
}
fn render(
    v: &Vault,
    k: &Key,
    requested_geometry: bool,
    requested_text: bool,
    darkened: bool,
    cancel: impl Fn() -> bool,
) -> vault::Result<Page> {
    let bytes = v.pdf_bytes(&k.0)?;
    let (body, count) = isolated_until(
        &bytes,
        k.1,
        if k.2 {
            &["--pdf-thumbnail-stdio"]
        } else if requested_geometry {
            &["--pdf-render-stdio", "--geometry"]
        } else {
            &["--pdf-render-stdio"]
        },
        &cancel,
    )?;
    let (geometry, annotations, png) = if !requested_geometry {
        (None, Vec::new(), body.as_slice())
    } else {
        let (size, rest) = body.split_at_checked(4).ok_or("Нет геометрии PDF")?;
        let len = u32::from_le_bytes(size.try_into().unwrap()) as usize;
        if len > META_LIMIT {
            return Err("Слишком большой заголовок PDF".into());
        }
        let (header, png) = rest.split_at_checked(len).ok_or("Неполный заголовок PDF")?;
        let metadata: Option<([f64; 6], Vec<vault::PdfAnnotation>)> =
            serde_json::from_slice(header).map_err(|_| "Неверная геометрия PDF")?;
        if let Some((matrix, mut marks)) = metadata {
            let valid = |a: &[f32; 4]| {
                a.iter().all(|n| (0.0..=1.0).contains(n)) && a[0] < a[2] && a[1] < a[3]
            };
            for mark in &mut marks {
                mark.target_page = mark
                    .target_page
                    .filter(|n| mark.kind.as_deref() == Some("Link") && (1..=count).contains(n));
                if mark.target_page.is_none() {
                    mark.target_view = None;
                }
            }
            marks.retain(|a| valid(&a.bounds) && a.lines.len() <= 256 && a.lines.iter().all(valid));
            (Some(vault::PdfGeometry(matrix)), marks, png)
        } else {
            (None, vec![], png)
        }
    };
    let (image, width, height) = pictures::pdf_image(png)?;
    // A missing or corrupt layer must not prevent displaying the bitmap.
    let preview_text = if requested_text && !cancel() {
        isolated_until(&bytes, k.1, &["--pdf-render-stdio", "--text-page"], cancel)
            .ok()
            .filter(|(body, n)| *n == count && body.len() <= 4 << 20)
            .and_then(|(body, _)| {
                serde_json::from_slice::<Vec<vault::PdfText>>(&body)
                    .ok()?
                    .pop()
            })
            .map(|layer| PreviewText {
                layer: Arc::new(layer),
                lines: Default::default(),
            })
    } else {
        None
    };
    let content_bounds = if geometry.is_some() {
        image
            .as_bytes(0)
            .and_then(|pixels| destination::content_bounds(pixels, width, height))
    } else {
        None
    };
    let image = if darkened {
        colors::adapted(&image, width, height).ok_or("PDF image unavailable")?
    } else {
        image
    };
    Ok(Page {
        darkened,
        content_bounds,
        preview_text,
        annotation_digest: geometry.as_ref().map(|_| {
            crate::mcp_session::digest_hex(
                &serde_json::to_string(&annotations).expect("validated PDF annotation geometry"),
            )
        }),
        annotations,
        geometry,
        image,
        count,
        width,
        height,
    })
}

impl Pdf {
    fn position(&self) -> [u16; 2] {
        if self.zoom == 0 && !self.continuous() {
            return [0; 2];
        }
        let p = self.scroll.offset();
        let value = |v: Pixels| (-f32::from(v)).round() as u16;
        if self.zoom == 0 || self.zoom == vault::PdfState::FIT_WIDTH {
            [0, value(p.y)]
        } else if self.zoom == vault::PdfState::FIT_HEIGHT {
            [value(p.x), if self.continuous() { value(p.y) } else { 0 }]
        } else {
            // The inter-page gap is not part of the persisted raster.
            [value(p.x).min(8192), value(p.y).min(8192)]
        }
    }
    fn quote_target(&self, t: &PdfTarget) -> Option<(&'static str, String)> {
        let find = self.find.as_ref()?;
        let page = t.page;
        find.text(page)?;
        if !find.selection_ready() {
            return None;
        }
        if let Some(points) = find.selection_points(page) {
            return Some(("selection", selection_fragment(t, points)));
        }
        if let Some(cached) = self.cache.get(&key(t))
            && cached.stamp.is_some()
            && !find.stale(cached.stamp)
            && let Some(geometry) = cached.result.as_ref().ok().and_then(|p| p.geometry)
            && let Some(rect) = find.selected_rect(page)
            && let Some(fragment) = geometry.region_fragment(page, rect)
        {
            return Some(("rect", fragment));
        }
        Some(("page", format!("#page={page}")))
    }

    fn linked_region(&self, t: &PdfTarget) -> Option<[f64; 4]> {
        let rect = t.area()?;
        let cache = self.cache.get(&key(t))?;
        let geometry = cache.result.as_ref().ok()?.geometry?;
        geometry.project(rect)?;
        let tab = self
            .tabs
            .iter()
            .find(|tab| tab.active && tab.path == t.path)?;
        tab.link.as_ref()?.matches(cache.stamp).then_some(rect)
    }

    fn saved_region(&self) -> Option<vault::PdfRegion> {
        let t = self.active.as_ref()?;
        let rect = self.region.as_ref()?.selected()?;
        if let Some(page) = self.cache.get(&key(t)) {
            return vault::PdfRegion::capture(rect, page.stamp);
        }
        // A layout may be captured again before the first page render finishes.
        self.tabs
            .iter()
            .find(|tab| tab.active && tab.path == t.path && tab.page == t.page)
            .and_then(|tab| tab.region.clone())
    }

    pub(super) fn states(&self) -> Vec<vault::PdfState> {
        let mut tabs = self.tabs.clone();
        if let Some(t) = &self.active
            && let Some(tab) = tabs.iter_mut().find(|tab| tab.active)
        {
            tab.page = t.page;
            tab.zoom = self.zoom;
            tab.scroll = self.position();
            tab.width_top = self.width_top();
            tab.sidebar = self.saved_sidebar();
            tab.region = self.saved_region();
            tab.text_selection = self.find.as_ref().and_then(|f| f.manual.clone());
        }
        tabs
    }
    pub(super) fn leave(&mut self) {
        self.park_history();
        self.entry = None;
        let region = self.saved_region();
        let text_selection = self.find.as_ref().and_then(|f| f.manual.clone());
        self.region = None;
        self.browse_annotations = false;
        self.reset_marks();
        self.find = None;
        let sidebar = self.saved_sidebar();
        self.sidebar = None;
        self.sidebar_memory = None;
        self.parked_outline = None;
        let position = self.position();
        let width_top = self.width_top();
        if let Some(t) = self.active.take()
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.active)
        {
            tab.page = t.page;
            tab.zoom = self.zoom;
            tab.scroll = position;
            tab.width_top = width_top;
            tab.sidebar = sidebar;
            tab.region = region;
            tab.text_selection = text_selection;
            tab.active = false;
        }
    }
    pub(super) fn page_count(&self, t: &PdfTarget) -> Option<u32> {
        self.get(t).map(|p| p.count)
    }
    fn get(&self, t: &PdfTarget) -> Option<&Page> {
        self.cache.get(&key(t))?.result.as_ref().ok()
    }
    pub(super) fn inactive_page(&self, t: &PdfTarget, state: &vault::PdfState) -> AnyElement {
        let stamp = self.cache.get(&key(t)).and_then(|c| c.stamp);
        let target = state.target(stamp);
        let Some(page) = self.get(&target) else {
            return self.content(&target, false);
        };
        if let Some(number) = state.spread.partner(t.page, page.count) {
            let mut first = state.clone();
            first.spread = Default::default();
            let mut second = first.clone();
            second.page = number;
            second.link = None;
            second.region = None;
            second.text_selection = None;
            second.scroll = [0, 0];
            second.width_top = None;
            let wrap = |sheet: AnyElement| {
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(sheet)
            };
            let active = wrap(self.inactive_page(t, &first));
            let other = wrap(if self.neighbor(t, number).is_some() {
                self.inactive_page(&second.target(stamp), &second)
            } else {
                div().into_any_element()
            });
            let row = div().size_full().flex();
            return if number < t.page {
                row.child(other).child(active)
            } else {
                row.child(active).child(other)
            }
            .into_any_element();
        }
        let rect = state.region.as_ref().and_then(|r| r.restore(stamp));
        let content = div()
            .size_full()
            .relative()
            .child(self.paint_page(
                &target,
                false,
                false,
                Self::preview_highlight(&target, Some(state)),
            ))
            .when_some(rect, |d, rect| {
                let ratio = page.width as f32 / page.height.max(1) as f32;
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(region::layer(ratio, Some(rect), None)),
                )
            });
        if state.continuous {
            return self.inactive_stack(&target, state, page, content);
        }
        if state.zoom == 0 {
            return content.into_any_element();
        }
        if state.zoom == vault::PdfState::FIT_HEIGHT {
            return div()
                .relative()
                .size_full()
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left(-px(f32::from(state.scroll[0])))
                        .top_0()
                        .h_full()
                        .aspect_ratio(page.width as f32 / page.height.max(1) as f32)
                        .child(content),
                )
                .into_any_element();
        }
        if state.zoom == vault::PdfState::FIT_WIDTH {
            let top = f32::from(state.width_top.unwrap_or_default()) / f32::from(u16::MAX);
            return div()
                .relative()
                .size_full()
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w_full()
                        .aspect_ratio(page.width as f32 / page.height.max(1) as f32)
                        .child(content.top(relative(-top))),
                )
                .into_any_element();
        }
        let scale = Self::zoom_scale(state.zoom);
        let [x, y] = state.scroll;
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left(px(-f32::from(x)))
                    .top(px(-f32::from(y)))
                    .w(px(page.width as f32 * scale))
                    .h(px(page.height as f32 * scale))
                    .child(content),
            )
            .into_any_element()
    }
    pub(super) fn content(&self, t: &PdfTarget, enlarged: bool) -> AnyElement {
        self.page_content(t, enlarged, false)
    }
    pub(super) fn page_content(&self, t: &PdfTarget, enlarged: bool, crop: bool) -> AnyElement {
        self.paint_page(t, enlarged, crop, Self::preview_highlight(t, None))
    }
    fn preview_highlight(t: &PdfTarget, state: Option<&vault::PdfState>) -> Option<Highlight> {
        if let Some(saved) = state.and_then(|s| s.text_selection.as_ref()) {
            return (saved.page() == t.page).then(|| Highlight::Manual(saved.clone()));
        }
        t.selection().map(Highlight::Link)
    }
    fn paint_page(
        &self,
        t: &PdfTarget,
        enlarged: bool,
        crop: bool,
        highlight: Option<Highlight>,
    ) -> AnyElement {
        let cached = self.cache.get(&key(t));
        match cached.map(|c| &c.result) {
            Some(Ok(p)) => {
                let manual = matches!(highlight, Some(Highlight::Manual(_)));
                let selection = if manual || !t.needs_geometry() {
                    highlight
                        .and_then(|s| {
                            Some(p.preview_text.as_ref()?.highlight(s, t.page, cached?.stamp))
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                if t.needs_geometry() || !selection.is_empty() {
                    let annotation = t
                        .annotation()
                        .and_then(|id| p.annotations.iter().find(|a| a.id == id));
                    let projected = t
                        .area()
                        .and_then(|area| p.geometry?.project(area))
                        .or_else(|| annotation.map(|a| a.bounds));
                    let tint = (t
                        .color
                        .or_else(|| annotation.and_then(|a| a.color))
                        .unwrap_or(0xffc42b)
                        << 8)
                        | 0x66;
                    let selection_tint = if manual { 0x569bff88 } else { tint };
                    // Keep the surrounding page visible for annotation links.
                    let crop = crop && t.area().is_some();
                    let Some([l, top, r, bottom]) =
                        projected.or_else(|| selection.first().copied())
                    else {
                        if crop {
                            return div()
                                .p_3()
                                .child("Область недоступна · открыть страницу")
                                .into_any_element();
                        }
                        return img(p.image.clone())
                            .object_fit(ObjectFit::Contain)
                            .size_full()
                            .into_any_element();
                    };
                    let image = p.image.clone();
                    let (pw, ph) = (p.width as f32, p.height as f32);
                    let limit = t.width;
                    let lines = annotation
                        .filter(|a| t.area().is_none() && !a.lines.is_empty())
                        .map_or_else(
                            || projected.into_iter().collect::<Vec<_>>(),
                            |a| a.lines.clone(),
                        );
                    return canvas(
                        |_, _, _| (),
                        move |bounds, _, w, _| {
                            let (x, y, dx, dy) = if crop {
                                (l, top, r - l, bottom - top)
                            } else {
                                (0., 0., 1., 1.)
                            };
                            let available = if crop {
                                limit.map_or(bounds.size.width, |n| {
                                    bounds.size.width.min(px(n as f32))
                                })
                            } else {
                                bounds.size.width
                            };
                            let scale = (f32::from(available) / (pw * dx))
                                .min(f32::from(bounds.size.height) / (ph * dy));
                            if !scale.is_finite() || scale <= 0. || scale * pw.max(ph) > 1_000_000.
                            {
                                return;
                            }
                            let (width, height) = (px(pw * scale), px(ph * scale));
                            let visible = size(width * dx, height * dy);
                            let clip = Bounds::new(
                                bounds.center() - point(visible.width * 0.5, visible.height * 0.5),
                                visible,
                            );
                            let dest = Bounds::new(
                                clip.origin - point(width * x, height * y),
                                size(width, height),
                            );
                            w.with_content_mask(Some(ContentMask { bounds: clip }), |w| {
                                let _ =
                                    w.paint_image(clip, dest, Default::default(), image, 0, false);
                                if !crop {
                                    for ([l, top, r, bottom], color) in lines
                                        .into_iter()
                                        .map(|r| (r, tint))
                                        .chain(selection.into_iter().map(|r| (r, selection_tint)))
                                    {
                                        let rect = Bounds::new(
                                            dest.origin + point(width * l, height * top),
                                            size(width * (r - l), height * (bottom - top)),
                                        );
                                        w.paint_quad(fill(rect, rgba(color)));
                                    }
                                }
                            });
                        },
                    )
                    .size_full()
                    .into_any_element();
                }
                let image = img(p.image.clone()).object_fit(ObjectFit::Contain);
                image.size_full().into_any_element()
            }
            Some(Err(e)) => div().p_3().child(e.clone()).into_any_element(),
            None => div()
                .p_3()
                .child(if !enlarged && self.cache.len() >= PAGE_LIMIT {
                    "Нажмите для просмотра PDF"
                } else {
                    "Загрузка PDF…"
                })
                .into_any_element(),
        }
    }
}
impl Desk {
    pub(super) fn open_pdf(&mut self, target: PdfTarget, w: &mut Window, cx: &mut Context<Self>) {
        self.follow_pdf(target, false, w, cx)
    }

    pub(super) fn follow_pdf(
        &mut self,
        target: PdfTarget,
        separate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_removing_file(&target.path, cx) {
            return;
        }
        if let Some(host) = &self.file_host {
            if host.path == target.path {
                self.show_pdf(target, false, w, cx);
            } else {
                host.with_owner(
                    move |d, main, cx| {
                        if !d.mcp_dialog_open() && !d.jump_busy(cx) {
                            main.activate_window();
                            d.follow_pdf(target, separate, main, cx);
                        }
                    },
                    cx,
                );
            }
            return;
        }
        if !self.guard_file_edit(cx)
            || self.move_progress.is_some()
            || self.v.local_media(&target.path) != Some(vault::LocalMedia::Pdf)
        {
            return;
        }
        if let Some(link) = self.files_out.get(&target.path) {
            let opened = link.window.update(cx, |_, win, cx| {
                link.view.update(cx, |child, cx| {
                    if child.mcp_dialog_open() || child.jump_busy(cx) {
                        return false;
                    }
                    child.show_pdf(target, false, win, cx);
                    win.activate_window();
                    true
                })
            });
            if !matches!(opened, Ok(true)) {
                self.status = "Окно PDF занято или закрыто".into();
                cx.notify();
            }
            return;
        }
        if let Some(request) = self.file_openings.first_request(&target.path) {
            request.set(Some(target));
            return;
        }
        if !separate {
            self.show_pdf(target, false, w, cx);
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        // Keep the source card visible. The new window needs a backing tab
        // just like a PDF detached from the existing tab strip.
        let path = target.path.clone();
        let new_tab = !self.pdf.tabs.iter().any(|tab| tab.path == path);
        if new_tab {
            self.pdf.tabs.push(vault::PdfState {
                continuous: false,
                spread: Default::default(),
                sidebar: None,
                path: path.clone(),
                page: target.page,
                zoom: 0,
                width_top: None,
                scroll: [0; 2],
                active: false,
                region: None,
                text_selection: None,
                link: vault::PdfLink::capture(&target, self.v.pdf_stamp(&path)),
            });
        }
        self.detach_file(path.clone(), None, w, cx);
        if let Some(request) = self.file_openings.first_request(&path) {
            request.set(Some(target));
        } else if new_tab {
            self.pdf.tabs.retain(|tab| tab.path != path);
        }
        cx.notify();
    }

    pub(super) fn select_pdf(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.show_pdf(PdfTarget::new(path), true, w, cx)
    }
    pub(super) fn close_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_host.is_some() {
            w.remove_window();
            return;
        }
        if self.return_parked_file(w, cx) {
            return;
        }
        let visual = self.remember_file();
        if self.close_shared(visual, w, cx) {
            return;
        }
        self.close_linked_file(cx);
        let Some(i) = self.pdf.tabs.iter().position(|tab| tab.active) else {
            return;
        };
        self.pdf.leave();
        let removed = self.pdf.tabs.remove(i);
        self.pdf.history.remove(&removed.path);
        self.file_slots.retain(|(p, _)| p != &removed.path);
        if self.after_file_close(visual, w, cx) {
            return;
        }
        if let Some(tab) = self.pdf.tabs.get(i).or_else(|| self.pdf.tabs.last()) {
            self.select_pdf(tab.path.clone(), w, cx);
        } else {
            self.focus_document(w, cx);
        }
        cx.notify()
    }
    pub(super) fn show_pdf(
        &mut self,
        mut target: PdfTarget,
        resume: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_removing_file(&target.path, cx) {
            return;
        }
        if !self.focus_file_group(&target.path, w, cx) {
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        self.leave_base();
        self.leave_graph();
        self.leave_board();
        self.pdf.prune_history();
        self.pdf.scroll = ScrollHandle::new();
        self.pdf.width_anchor = Default::default();
        self.pdf.zoom_remainder = 0.;
        self.pdf.destination = None;
        self.pdf.arrival = Default::default();
        let stamp = self.v.pdf_stamp(&target.path);
        self.pdf.enter_history(&target.path, stamp, resume);
        // Same path and page do not imply the same PDF. Do not let a queued
        // render for the previous view invalidate a freshly restored fragment.
        if self.pdf.busy {
            self.pdf.generation = Arc::new(());
            self.pdf.busy = false;
        }
        self.pdf.cache.retain(|k, page| {
            if k.0 != target.path || page.stamp == stamp {
                return true;
            }
            if let Ok(p) = &page.result {
                cx.drop_image(p.image.clone(), None);
            }
            false
        });
        let mut changed = false;
        let mut manual = None;
        if let Some(tab) = self.pdf.tabs.iter_mut().find(|tab| tab.path == target.path) {
            tab.active = true;
            if resume {
                if tab.link.as_ref().is_some_and(|link| !link.matches(stamp)) {
                    tab.link = None;
                    changed = true;
                }
                if let Some(region) = &tab.region {
                    self.pdf.region = region.restore(stamp).map(region::Region::from_rect);
                    if self.pdf.region.is_none() {
                        tab.region = None;
                        changed = true;
                    }
                }
                if let Some(selection) = tab.text_selection.take() {
                    if selection.matches(stamp) {
                        manual = Some(selection);
                    } else {
                        changed = true;
                    }
                }
                target = tab.target(stamp);
                let [x, y] = tab.scroll.map(|v| px(-f32::from(v)));
                self.pdf.scroll.set_offset(point(x, y));
                if tab.zoom == vault::PdfState::FIT_WIDTH
                    && let Some(top) = tab.width_top
                {
                    self.pdf.width_anchor.set(Some((
                        target.page,
                        0.,
                        f32::from(top) / f32::from(u16::MAX),
                    )));
                }
            } else {
                tab.region = None;
                tab.text_selection = None;
                tab.link = vault::PdfLink::capture(&target, stamp);
            }
            self.pdf.zoom = if !resume && target.needs_geometry() && target.annotation().is_none() {
                0
            } else {
                tab.zoom
            };
        } else {
            self.pdf.tabs.push(vault::PdfState {
                continuous: false,
                spread: Default::default(),
                sidebar: None,
                path: target.path.clone(),
                region: None,
                text_selection: None,
                link: vault::PdfLink::capture(&target, stamp),
                page: target.page,
                zoom: 0,
                width_top: None,
                scroll: [0; 2],
                active: true,
            });
            self.pdf.zoom = 0;
        }
        self.visit_document(&target.path);
        let imported = target.selection;
        self.pdf.browse_annotations = target.annotation.is_some();
        self.pdf
            .reveal_mark
            .set(!resume && self.pdf.zoom > 0 && target.annotation().is_some());
        self.pdf.sidebar_memory = self
            .pdf
            .tabs
            .iter()
            .find(|tab| tab.path == target.path)
            .and_then(|tab| tab.sidebar.clone());
        self.pdf.check_sidebar_version(stamp);
        self.pdf.active = Some(target);
        self.pdf.renew_sidebar();
        if self.pdf.sidebar_memory.as_ref().is_some_and(|s| s.open) {
            self.toggle_pdf_sidebar(w, cx);
        }
        self.pdf.message.clear();
        self.pdf.entry = None;
        self.view_focus.focus(w, cx);
        if (imported.is_some() || manual.is_some()) && self.pdf.region.is_none() {
            self.open_text_layer(imported, manual, w, cx);
        } else if changed {
            self.pdf.message = "PDF изменился. Страница открыта без сохранённого фрагмента".into();
        }
        cx.notify()
    }
    pub(super) fn pdf_copy(&self, key: &str) -> vault::Result<String> {
        let t = self.pdf.active.as_ref().ok_or("Откройте PDF")?;
        let page = t.page;
        if matches!(
            key,
            "page-text"
                | "copy-text"
                | "quote"
                | "area"
                | "selection-link"
                | "selection-embed"
                | "selection-uri"
        ) && let Some(find) = &self.pdf.find
        {
            let stamp = self.v.pdf_stamp(&t.path);
            if stamp.is_none() || find.stale(stamp) {
                return Err(self
                    .appearance
                    .language
                    .text(
                        "PDF изменился. Откройте текстовый слой заново",
                        "PDF changed. Reopen the text layer",
                    )
                    .into());
            }
            if key == "page-text" {
                let (raw, _) = find.page_text(&t.path, page)?;
                if raw.trim().is_empty() {
                    return Err(self
                        .appearance
                        .language
                        .text("Нет текста на странице", "Page has no text")
                        .into());
                }
                return Ok(raw.to_owned());
            }
        }
        if key == "page-text" {
            return Err(self
                .appearance
                .language
                .text("Откройте текстовый слой", "Open the text layer")
                .into());
        }
        let selected = self.pdf.find.as_ref().and_then(|f| f.text(page));
        let result = || self.pdf_page_link(&t.path, page);
        let colored = |mut fragment: String| {
            if let Some(color) = t.color {
                fragment.push_str(&format!(
                    "&color={},{},{}",
                    color >> 16,
                    (color >> 8) & 255,
                    color & 255
                ));
            }
            fragment
        };
        let location = |fragment: &str| {
            if key.ends_with("-uri") {
                self.v.pdf_fragment_uri(&t.path, fragment)
            } else if matches!(key, "quote" | "selection-link") {
                let file = t.path.rsplit('/').next().unwrap_or(&t.path);
                let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
                let unit = self.appearance.language.text("стр.", "page");
                let caption = format!("{name}, {unit} {page}");
                self.pdf_caption_link(&t.path, fragment, Some(&caption))
            } else {
                self.pdf_fragment_link(&t.path, fragment)
            }
        };
        match (key, selected) {
            ("page-uri", _) => self.v.pdf_page_uri(&t.path, page),
            ("area" | "region-link" | "region-embed" | "region-uri", _) => {
                let stamp = self
                    .pdf
                    .cache
                    .get(&crate::pdf::key(t))
                    .and_then(|c| c.stamp);
                if stamp.is_none() || stamp != self.v.pdf_stamp(&t.path) {
                    return Err("Документ изменился. Выберите область заново".into());
                }
                let fragment = if key != "area" && self.pdf.region.is_none() {
                    let [x0, y0, x1, y1] =
                        self.pdf.linked_region(t).ok_or("Выделите область мышью")?;
                    // Preserve source PDF coordinates. A trip through normalized
                    // screen coordinates would round the rectangle a second time.
                    colored(format!("#page={page}&rect={x0:.3},{y0:.3},{x1:.3},{y1:.3}"))
                } else {
                    let rect = if key == "area" {
                        self.pdf
                            .find
                            .as_ref()
                            .and_then(|f| f.selected_rect(page))
                            .ok_or("Выделите текст или найдите фрагмент")?
                    } else {
                        self.pdf
                            .region
                            .as_ref()
                            .and_then(|r| r.selected())
                            .ok_or("Выделите область мышью")?
                    };
                    self.pdf
                        .get(t)
                        .and_then(|p| p.geometry)
                        .and_then(|m| m.region_fragment(page, rect))
                        .ok_or("Нет координат страницы")?
                };
                location(&fragment).map(|link| {
                    if key == "region-embed" {
                        format!("!{link}")
                    } else {
                        link
                    }
                })
            }
            ("selection-link" | "selection-embed" | "selection-uri", _) => {
                let f = self
                    .pdf
                    .find
                    .as_ref()
                    .ok_or("Выделите текст или найдите фрагмент")?;
                let points = f
                    .selection_points(page)
                    .ok_or("Не удалось определить границы текста. Используйте ссылку на область")?;
                let link = location(&selection_fragment(t, points))?;
                Ok(if key == "selection-embed" {
                    format!("!{link}")
                } else {
                    link
                })
            }
            ("annotation-link" | "annotation-uri", _) => {
                let id = t.annotation().ok_or("Выберите аннотацию")?;
                let cached = self
                    .pdf
                    .cache
                    .get(&self::key(t))
                    .ok_or("Дождитесь загрузки страницы")?;
                if cached.stamp.is_none() || self.v.pdf_stamp(&t.path) != cached.stamp {
                    return Err("Аннотация недоступна".into());
                }
                let snapshot = cached.result.as_ref().map_err(|_| "Аннотация недоступна")?;
                let fragment = snapshot
                    .annotations
                    .iter()
                    .find(|a| a.id == id)
                    .and_then(|a| a.link_fragment(page, snapshot.geometry))
                    .ok_or("Аннотация недоступна")?;
                location(&colored(fragment))
            }
            ("copy-text", Some(text)) => Ok(text.to_string()),
            ("quote", Some(text)) => {
                let (_, fragment) = self
                    .pdf
                    .quote_target(t)
                    .ok_or("Завершите выделение текста")?;
                location(&fragment)
                    .map(|link| format!("> {} {link}", text.trim_end().replace('\n', "\n> ")))
            }
            ("quote" | "copy-text", None) => Err("Выделите текст или найдите фрагмент".into()),
            _ => result(),
        }
    }
    // Use the same physical-layout and macOS aliases as the command palette.
    // The search input handles its own clipboard and composition events.
    pub(super) fn pdf_viewer_action<'a>(&self, k: &'a Keystroke) -> Option<&'a str> {
        let m = k.modifiers;
        if m.control || m.platform || m.alt {
            return match hotkeys::chord(k).as_deref() {
                Some("Ctrl+F") => Some("find"),
                Some("Ctrl+W") => Some("escape"),
                Some("Ctrl+Shift+C") if self.choosing_pdf_region() => Some("region-embed"),
                Some("Ctrl+C") if self.choosing_pdf_region() => Some("region-link"),
                Some("Ctrl+C") if self.pdf.find.is_some() => Some("copy-text"),
                Some("Ctrl+C") => Some("copy"),
                _ => None,
            };
        }
        match k.key.as_str() {
            "h" if !m.shift => Some("fit-height"),
            "w" if !m.shift => Some("fit-width"),
            "space" => Some(if m.shift { "pageup" } else { "pagedown" }),
            "escape" if self.choosing_pdf_region() => Some("region"),
            "escape" if self.pdf_command_enabled("hide-results") => Some("hide-results"),
            "escape" if self.pdf.find.is_some() => Some("close-find"),
            key @ ("escape" | "enter" | "home" | "end" | "left" | "right" | "up" | "down"
            | "pageup" | "pagedown" | "+" | "=" | "-") => Some(key),
            key if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => Some(key),
            _ => None,
        }
    }

    pub(super) fn pdf_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.pdf_action(key, None, w, cx);
    }
    fn pdf_action(
        &mut self,
        key: &str,
        hit: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .pdf
            .entry
            .as_ref()
            .is_some_and(|entry| entry.composing(cx))
            || self
                .pdf
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).is_composing())
        {
            return;
        }
        if self.pdf.entry.take().is_some() {
            self.view_focus.focus(w, cx);
        }
        let Some(t) = &self.pdf.active else { return };
        let count = self.pdf.get(t).map(|p| p.count);
        let page = t.page;
        let mut arrival = None;
        self.pdf.message.clear();
        if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() && key != "0" {
            self.edit_pdf_page(Some(key), w, cx);
            return;
        }
        match key {
            "history-back" | "history-forward" => {
                return self.pdf_history_step(key == "history-forward", w, cx);
            }
            "enter" => return self.edit_pdf_page(None, w, cx),
            "zoom-percent" => return self.edit_pdf_number(None, true, w, cx),
            "sidebar" => self.toggle_pdf_sidebar(w, cx),
            "annotations" => {
                self.pdf.browse_annotations = !self.pdf.browse_annotations;
                self.pdf.reset_marks();
                self.view_focus.focus(w, cx);
            }
            "previous-mark" | "next-mark" | "copy-mark" => {
                self.annotation_action(key, w, cx);
            }
            "region" => {
                self.pdf.find = None;
                self.pdf.region = if self.pdf.region.is_none() {
                    Some(Default::default())
                } else {
                    None
                };
                self.view_focus.focus(w, cx);
            }
            "find" => self.find_pdf(w, cx),
            "reveal-selection" | "clear-selection" => {
                let Some(f) = self
                    .pdf
                    .find
                    .as_ref()
                    .filter(|f| f.selection_page().is_some())
                else {
                    return;
                };
                let stamp = self.v.pdf_stamp(&t.path);
                if stamp.is_none() || f.stale(stamp) {
                    self.pdf.message = "PDF изменился. Откройте текстовый слой заново".into();
                    cx.notify();
                    return;
                }
                let clear = key == "clear-selection";
                if !clear {
                    self.pdf.record_jump();
                }
                let target = self.pdf.active.as_mut().unwrap();
                self.pdf
                    .find
                    .as_mut()
                    .unwrap()
                    .selection_action(target, clear);
                if clear && let Some(tab) = self.pdf.tabs.iter_mut().find(|t| t.active) {
                    tab.link = vault::PdfLink::capture(target, stamp);
                    tab.text_selection = None;
                }
                self.view_focus.focus(w, cx);
            }
            "close-find" => {
                self.pdf.find = None;
                self.view_focus.focus(w, cx);
            }
            "search-options" | "match-case" | "whole-words" | "diacritics" | "highlight-all" => {
                self.pdf_filter_command(key, w, cx);
                return;
            }
            "show-results" | "hide-results" | "results-previous" | "results-next"
            | "results-current" => {
                if let Some(f) = &mut self.pdf.find {
                    f.result_command(key);
                    cx.notify();
                }
                return;
            }
            "prev-hit" | "next-hit" | "select-hit" => {
                if let Some(f) = &self.pdf.find {
                    let stamp = self.v.pdf_stamp(&t.path);
                    if stamp.is_none() || f.stale(stamp) {
                        self.pdf.message = self
                            .appearance
                            .language
                            .text(
                                "PDF изменился. Откройте текстовый слой заново",
                                "PDF changed. Reopen the text layer",
                            )
                            .into();
                        cx.notify();
                        return;
                    }
                    if f.pending || f.hits.is_empty() {
                        return;
                    }
                    let delta = match hit {
                        Some(index) if index < f.hits.len() => {
                            index as isize - f.hit_index() as isize
                        }
                        Some(_) => return,
                        None if key == "prev-hit" => -1,
                        None => 1,
                    };
                    self.pdf.record_jump();
                    self.pdf
                        .find
                        .as_mut()
                        .unwrap()
                        .select(self.pdf.active.as_mut().unwrap(), delta);
                }
            }
            "page-text" | "copy-text" | "quote" | "copy" | "page-uri" | "selection-link"
            | "selection-embed" | "area" | "region-link" | "region-embed" | "selection-uri"
            | "region-uri" | "annotation-uri" => {
                let result = self.pdf_copy(key);
                self.pdf.message = match result {
                    Ok(link) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(link));
                        self.appearance
                            .language
                            .text("Скопировано", "Copied")
                            .into()
                    }
                    Err(e) => e,
                }
            }

            "escape" => return self.close_pdf(w, cx),
            "+" | "=" => self.pdf.step_zoom(true),
            "-" => self.pdf.step_zoom(false),
            "actual-size" => self.pdf.set_zoom(2),
            "0" => self.pdf.set_zoom(0),
            "adapt-theme" => {
                if let Some(host) = &self.file_host {
                    let child = cx.weak_entity();
                    let expected = self.appearance.pdf_adapt_theme;
                    host.with_owner(
                        move |owner, w, cx| {
                            if owner.appearance.pdf_adapt_theme != expected {
                                owner.sync_child_appearance(cx);
                                return;
                            }
                            if let Err(message) =
                                owner.change_setting(settings::Setting::PdfAdaptTheme, w, cx)
                            {
                                let _ = child.update(cx, |desk, cx| {
                                    desk.pdf.message = message;
                                    cx.notify();
                                });
                            }
                        },
                        cx,
                    );
                } else if let Err(message) =
                    self.change_setting(settings::Setting::PdfAdaptTheme, w, cx)
                {
                    self.pdf.message = message;
                }
                cx.notify();
                return;
            }
            "fit-height" => self.pdf.set_zoom(vault::PdfState::FIT_HEIGHT),
            "fit-width" => self.pdf.set_zoom(vault::PdfState::FIT_WIDTH),
            "spread-single" | "spread-odd" | "spread-even" => {
                if let Some(tab) = self.pdf.tabs.iter_mut().find(|tab| tab.path == t.path) {
                    tab.spread = match key {
                        "spread-odd" => vault::PdfSpread::Odd,
                        "spread-even" => vault::PdfSpread::Even,
                        _ => vault::PdfSpread::Single,
                    };
                    tab.continuous = false;
                    self.pdf.clamp_single_page();
                }
            }
            "continuous" => {
                if let Some(tab) = self.pdf.tabs.iter_mut().find(|tab| tab.path == t.path) {
                    tab.continuous = !tab.continuous;
                    tab.spread = Default::default();
                    if !tab.continuous {
                        self.pdf.clamp_single_page();
                    }
                }
            }
            "up" | "down" | "pageup" | "pagedown" => {
                let back = matches!(key, "up" | "pageup");
                let screen = matches!(key, "pageup" | "pagedown");
                if self.pdf.continuous() {
                    let height = f32::from(self.pdf.scroll.bounds().size.height);
                    let step = if screen {
                        height * 0.9
                    } else {
                        40_f32.min(height * 0.9)
                    };
                    if self
                        .pdf
                        .scroll_pages(point(px(0.), px(if back { step } else { -step })))
                    {
                        cx.notify();
                        return;
                    }
                }
                let x = self.pdf.scroll.offset().x;
                match self.pdf.reading_step(back, screen) {
                    Some(paging::Step::Scroll(y)) => self.pdf.scroll.set_offset(point(x, -px(y))),
                    Some(paging::Step::Turn(next)) => {
                        self.pdf.active.as_mut().unwrap().page = next;
                        arrival = Some((next, x, back));
                    }
                    _ => return,
                }
            }
            _ => {
                let next = match key {
                    "home" => 1,
                    "end" => count.unwrap_or(page),
                    "right" | "left" => self
                        .pdf
                        .spread()
                        .turn(page, count.unwrap_or(page), key == "left")
                        .unwrap_or(page),
                    _ => return,
                };
                if next != page {
                    self.pdf.record_jump();
                }
                self.pdf.active.as_mut().unwrap().page = next;
            }
        }
        let moved = self.pdf.active.as_ref().is_some_and(|t| t.page != page);
        if moved {
            self.pdf.reset_marks();
            self.pdf.arrival.set(arrival);
            self.pdf.width_anchor.set(None);
        }
        if moved && self.pdf.region.is_some() {
            self.pdf.region = Some(Default::default());
        }
        if (self.pdf.zoom == 0 && !self.pdf.continuous()) || moved {
            self.pdf.scroll.set_offset(Default::default())
        }
        cx.notify()
    }
    pub(super) fn pdf_pages(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let dark = self.appearance.pdf_adapt_theme && !self.appearance.light;
        self.update_pdf_colors(dark, cx);
        self.pdf.apply_destination();
        let requested = self.pdf.active.as_ref().map(key);
        if self.pdf.busy {
            if self.pdf.requested == requested {
                return;
            }
            // A navigation should not wait for a slow page from the previous view.
            self.pdf.generation = Arc::new(());
            self.pdf.busy = false;
        }
        let mut keys = Vec::new();
        if let Some(t) = &self.pdf.active {
            keys.push(key(t));
            if let Some(number) = self.pdf.partner(t) {
                keys.push((t.path.clone(), number, false));
            }
        }
        self.pdf.queue_neighbors(&mut keys, &[1, -1]);
        if let Some(pane_file::Preview::Pdf(t, _)) =
            self.split.as_ref().and_then(|s| s.file.as_ref())
            && self.other_file_path() == Some(t.path.as_str())
            && !keys.contains(&key(t))
        {
            keys.push(key(t));
        }
        for (_, pane) in &self.grid.branches {
            if keys.len() >= PAGE_LIMIT {
                break;
            }
            if let Some(pane_file::Preview::Pdf(t, _)) = &pane.file
                && !keys.contains(&key(t))
            {
                keys.push(key(t));
            }
        }
        // A non-focused group can be parked halfway between sheets too.
        // Keep the first continuation ahead of distant previews in the queue.
        for pane in self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
        {
            if keys.len() >= PAGE_LIMIT {
                break;
            }
            if let Some(pane_file::Preview::Pdf(t, state)) = &pane.file
                && let Some(count) = self.pdf.page_count(t)
                && let Some(number) = state
                    .spread
                    .partner(t.page, count)
                    .or_else(|| (state.continuous && t.page < count).then(|| t.page + 1))
            {
                let next = (t.path.clone(), number, false);
                if !keys.contains(&next) {
                    keys.push(next);
                }
            }
        }
        let mut queues = Vec::new();
        if let Some(view) = &self.board {
            queues.push(view.pdf_queue());
        }
        for pane in self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
        {
            if let Some(pane_file::Preview::Board(view)) = &pane.file {
                queues.push(view.pdf_queue())
            }
        }
        if self.preview()
            && !self.special_view()
            && self.graph.is_none()
            && let Some(tab) = self.tabs.get(self.active)
        {
            queues.push(PreviewQueue::reader(&self.page, &tab.reading_scroll));
        }
        for pane in self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
            .filter(|p| p.state.reading && p.file.is_none() && !p.state.empty_tabs.contains(&true))
        {
            queues.push(PreviewQueue::reader(&pane.page, &pane.scroll));
        }
        queues.extend(
            self.pdf_editors()
                .filter(|v| self.live_for(v.e.entity_id()))
                .map(|v| v.pdf_queue(cx)),
        );
        // Preserve window order for equal-priority requests across redraws.
        queues.extend(
            self.popouts
                .iter()
                .filter_map(|h| self.pdf.windows.get(&h.window_id()).cloned()),
        );
        queue_readers(&mut keys, queues.iter().map(|q| q.visible.iter()));
        self.pdf.queue_neighbors(&mut keys, &[2, 3, 4]);
        queue_readers(&mut keys, queues.iter().map(|q| q.nearby.iter()));
        let mut text_pages = queues
            .iter()
            .flat_map(|q| q.text_pages.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>();
        let mut geometry = std::collections::BTreeSet::new();
        if let Some(t) = &self.pdf.active {
            text_pages.insert(key(t));
            // Keep the prefetched sheets usable when scrolling activates them.
            // Otherwise a page transition would require a second raster for link hit boxes.
            geometry.insert(key(t));
            if self.pdf.continuous() {
                geometry.extend(
                    keys.iter()
                        .filter(|(path, n, thumb)| {
                            !*thumb && path == &t.path && n.abs_diff(t.page) <= 4
                        })
                        .cloned(),
                );
            }
        }
        for pane in self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
        {
            if let Some(pane_file::Preview::Pdf(t, state)) = &pane.file {
                if Pdf::preview_highlight(t, Some(state)).is_some() {
                    text_pages.insert(key(t));
                }
                if t.needs_geometry() {
                    geometry.insert(key(t));
                }
            }
        }
        for t in queues
            .iter()
            .flat_map(|q| q.visible.iter().chain(&q.nearby))
            .filter(|t| t.needs_geometry())
        {
            geometry.insert(key(t));
        }
        self.pdf.thumbnail_keys(&mut keys);
        self.pdf.cache.retain(|k, c| {
            if keys.contains(k) {
                return true;
            }
            if let Ok(p) = &c.result {
                cx.drop_image(p.image.clone(), None)
            }
            false
        });
        if keys.is_empty() {
            return;
        }
        let known = self
            .pdf
            .cache
            .iter()
            .filter(|(k, c)| {
                (c.requested_geometry || !geometry.contains(*k))
                    && (c.requested_text || !text_pages.contains(*k))
            })
            .map(|(k, c)| (k.clone(), c.stamp))
            .collect::<BTreeMap<_, _>>();
        if !refresh && known.len() == keys.len() {
            return;
        }
        let generation = Arc::downgrade(&self.pdf.generation);
        let work = generation.clone();
        self.pdf.requested = requested;
        self.pdf.busy = true;
        let vault = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            for k in keys {
                let stamp = vault.pdf_stamp(&k.0);
                if known.get(&k) != Some(&stamp) {
                    let requested_geometry = geometry.contains(&k);
                    let requested_text = text_pages.contains(&k);
                    if work.strong_count() == 0 {
                        return None;
                    }
                    let result =
                        render(&vault, &k, requested_geometry, requested_text, dark, || {
                            work.strong_count() == 0
                        });
                    if vault.pdf_stamp(&k.0) != stamp {
                        return None;
                    }
                    return Some((
                        k,
                        Cached {
                            requested_text,
                            stamp,
                            result,
                            requested_geometry,
                        },
                    ));
                }
            }
            None
        });
        cx.spawn(async move |this, cx| {
            let entry = job.await;
            let _ = this.update(cx, |s, cx| {
                if !generation.ptr_eq(&Arc::downgrade(&s.pdf.generation)) {
                    return;
                }
                s.pdf.busy = false;
                if let Some((k, entry)) = &entry
                    && let Some(tab) = s.pdf.tabs.iter_mut().find(|tab| tab.path == k.0)
                    && tab
                        .region
                        .as_ref()
                        .is_some_and(|r| r.restore(entry.stamp).is_none())
                {
                    tab.region = None;
                    if tab.active {
                        s.pdf.region = None;
                        s.pdf.message = "PDF изменился. Выберите область заново".into();
                    }
                }
                if let Some((k, entry)) = &entry
                    && let Some(tab) = s.pdf.tabs.iter_mut().find(|tab| tab.path == k.0)
                    && tab
                        .link
                        .as_ref()
                        .is_some_and(|link| !link.matches(entry.stamp))
                {
                    tab.link = None;
                    if let Some(target) = s.pdf.active.as_mut().filter(|t| t.path == k.0) {
                        let page = target.page;
                        *target = PdfTarget::new(k.0.clone());
                        target.page = page;
                        s.pdf.find = None;
                        s.pdf.browse_annotations = false;
                        s.pdf.message = "PDF изменился. Подсветка фрагмента снята".into();
                    }
                }
                if let Some((k, entry)) = &entry
                    && s.pdf.region.is_some()
                    && s.pdf.active.as_ref().is_some_and(|t| key(t) == *k)
                    && s.pdf
                        .cache
                        .get(k)
                        .is_some_and(|old| old.stamp != entry.stamp)
                {
                    s.pdf.region = Some(Default::default());
                    s.pdf.message = "PDF изменился. Выберите область заново".into();
                }
                if let Some((k, entry)) = &entry
                    && s.pdf.active.as_ref().is_some_and(|t| t.path == k.0)
                    && s.pdf.find.as_ref().is_some_and(|f| f.stale(entry.stamp))
                {
                    s.pdf.find = None;
                    s.pdf.message = "PDF изменился. Откройте поиск снова".into();
                }
                if let Some((k, entry)) = &entry
                    && s.pdf.active.as_ref().is_some_and(|t| t.path == k.0)
                    && (s
                        .pdf
                        .sidebar_memory
                        .as_ref()
                        .is_some_and(|saved| !saved.matches(entry.stamp))
                        || s.pdf
                            .sidebar
                            .as_ref()
                            .and_then(|side| side.outline.as_ref())
                            .is_some_and(|o| o.stale(entry.stamp)))
                {
                    if s.pdf.sidebar.take().is_some() {
                        s.pdf.message = s
                            .appearance
                            .language
                            .text(
                                "PDF изменился. Откройте боковую панель снова",
                                "PDF changed. Reopen the sidebar",
                            )
                            .into();
                    }
                    s.pdf.check_sidebar_version(entry.stamp);
                    s.pdf.renew_sidebar();
                }
                if let Some((k, entry)) = entry
                    && let Some(old) = s.pdf.cache.insert(k, entry)
                    && let Ok(p) = old.result
                {
                    cx.drop_image(p.image, None)
                }
                s.pdf.apply_destination();
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn pdf_inline(
        &self,
        t: &PdfTarget,
        i: usize,
        pane: PaneTarget,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let generation = self
            .generation(pane)
            .map(Arc::downgrade)
            .unwrap_or_default();
        self.pdf_card(t, i, InlineHost::Reader(pane, i, generation), cx)
    }
    pub(crate) fn pdf_card(
        &self,
        t: &PdfTarget,
        i: usize,
        host: InlineHost,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let reset = host.original(self).is_some_and(|p| p != t.page);
        let items = CardAction::menu(
            self.appearance.language,
            t.page,
            self.pdf.page_count(t),
            reset,
        );
        let buttons = host.clone();
        let target = t.clone();
        let owner = cx.weak_entity();
        self.pdf_card_for(t, i, cx, move |s, target, step, w, cx| {
            buttons.activate(s, target, CardAction::Step(step), w, cx)
        })
        .id(("pdf-card-menu", i))
        .context_menu(move |mut menu, _, _| {
            for &(title, action) in &items {
                let host = host.clone();
                let target = target.clone();
                let owner = owner.clone();
                menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| host.activate(s, &target, action, w, cx));
                }));
            }
            menu
        })
    }

    pub(super) fn pdf_card_for<V: 'static>(
        &self,
        t: &PdfTarget,
        i: usize,
        cx: &Context<V>,
        activate: impl Fn(&mut V, &PdfTarget, i32, &mut Window, &mut Context<V>) + Clone + 'static,
    ) -> Div {
        let count = self.pdf.page_count(t);
        let mut title = div()
            .h(px(42.))
            .px_2()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .text_sm()
            .child(div().min_w_0().flex_1().truncate().child(t.path.clone()));
        for (id, label, step) in [("previous", "‹", -1i32), ("next", "›", 1), ("open", "↗", 0)]
        {
            if step == 1 {
                let total = count.map_or_else(|| "…".into(), |n| n.to_string());
                title = title.child(format!("{} / {total}", t.page));
            }
            let enabled = match step {
                -1 => t.page > 1,
                1 => count.is_some_and(|n| t.page < n),
                _ => true,
            };
            let lang = self.appearance.language;
            let hint = match step {
                -1 => lang.text("Предыдущая страница", "Previous page"),
                1 => lang.text("Следующая страница", "Next page"),
                _ => lang.text("Открыть PDF на этой странице", "Open PDF at this page"),
            };
            let target = t.clone();
            let origin = activate.clone();
            title = title.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(format!(
                        "{hint} · {} · {} {}",
                        t.path,
                        lang.text("страница", "page"),
                        t.page
                    ))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(label)
                    .when(!enabled, |d| d.opacity(0.35))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(rgba(0x88888830)))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                origin(s, &target, step, w, cx);
                            }))
                    }),
            );
        }
        let target = t.clone();
        let card = div()
            .id(("pdf-inline", i))
            .relative()
            .when(cfg!(all(windows, test)), |d| {
                #[cfg(all(windows, test))]
                let d = d.child(
                    canvas(
                        |b, _, _| crate::smoke::PDF_POINT.with(|p| p.set(Some(b.center()))),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );
                d
            })
            .w_full()
            .flex()
            .flex_col()
            .rounded_md()
            .overflow_hidden()
            .bg(self.panel())
            .child(title)
            .child(
                div()
                    .id("pdf-embedded-page")
                    .role(Role::Button)
                    .aria_label(format!(
                        "{} · {} · {} {}",
                        self.appearance.language.text("Открыть PDF", "Open PDF"),
                        t.path,
                        self.appearance.language.text("страница", "page"),
                        t.page
                    ))
                    .cursor_pointer()
                    .w_full()
                    .h(px(t.height.unwrap_or(420) as f32))
                    .flex_none()
                    .overflow_hidden()
                    .bg(rgb(0x303036))
                    .text_color(rgb(0xeeeeee))
                    .child(self.pdf.page_content(t, false, true))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        activate(s, &target, 0, w, cx);
                    })),
            );
        div().w_full().child(card)
    }
    pub(super) fn pdf_overlay(
        &self,
        t: &PdfTarget,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let count = self
            .pdf
            .get(t)
            .map_or_else(|| "…".into(), |p| p.count.to_string());
        let lang = self.appearance.language;
        let hover = self.chrome_hover();
        let selected = self.panel_active();
        let zoom = if self.pdf.zoom == 0 {
            lang.text("Авто", "Auto").to_owned()
        } else if self.pdf.zoom == vault::PdfState::FIT_WIDTH {
            lang.text("Ширина", "Width").to_owned()
        } else if self.pdf.zoom == vault::PdfState::FIT_HEIGHT {
            lang.text("Высота", "Height").to_owned()
        } else {
            format!(
                "{}%",
                vault::PdfState::zoom_percent(self.pdf.zoom).unwrap_or(100)
            )
        };
        let mut header = div()
            .bg(self.panel())
            .text_color(self.normal_text())
            .border_b_1()
            .border_color(self.chrome_line())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .text_sm()
            .child(div().flex_1().min_w_0().truncate().child(t.path.clone()));
        for (i, (action, label)) in [
            ("left", "‹"),
            ("right", "›"),
            ("history-back", "←"),
            ("history-forward", "→"),
            ("-", "−"),
            ("zoom-percent", zoom.as_str()),
            ("+", "+"),
            ("0", lang.text("Вписать", "Fit page")),
            ("fit-width", "↔"),
            ("fit-height", "↕"),
            ("adapt-theme", "◐"),
            ("find", lang.text("Текст", "Find")),
            ("copy", lang.text("Ссылка", "Link")),
            ("region", lang.text("Область", "Region")),
            ("region-link", lang.text("Ссылка на область", "Region link")),
            ("annotations", lang.text("Аннотации", "Annotations")),
            ("sidebar", "▥"),
            ("spread-single", "1"),
            ("spread-odd", "1|2"),
            ("spread-even", "2|3"),
            ("continuous", "⇳"),
            ("escape", "×  Esc"),
        ]
        .into_iter()
        .enumerate()
        {
            if matches!(action, "history-back" | "history-forward")
                && !self.pdf.history_available(action == "history-forward")
            {
                continue;
            }
            if action == "region-link"
                && (self.pdf.region.is_some() || self.pdf.linked_region(t).is_none())
            {
                continue;
            }
            if i == 1 {
                header = header.child(self.page_number(t, count.clone(), cx));
            }
            if action == "zoom-percent"
                && let Some(input) = self.zoom_input()
            {
                header = header.child(input);
                continue;
            }
            let title = match action {
                "region-link" => lang.text(
                    "Копировать ссылку на область · Shift для URI",
                    "Copy region link · Shift for URI",
                ),
                "zoom-percent" => lang.text("Задать масштаб · 25–400%", "Set zoom · 25–400%"),
                "history-back" => lang.text("Назад по истории PDF", "Back in PDF history"),
                "history-forward" => lang.text("Вперёд по истории PDF", "Forward in PDF history"),
                "left" => lang.text("Предыдущая страница", "Previous page"),
                "right" => lang.text("Следующая страница", "Next page"),
                "-" => lang.text("Уменьшить", "Zoom out"),
                "+" => lang.text("Увеличить", "Zoom in"),
                "0" => lang.text("Вписать страницу", "Fit page"),
                "adapt-theme" => lang.text("Адаптировать PDF к теме", "Adapt PDF to theme"),
                "fit-height" => lang.text("По высоте · H", "Fit height · H"),
                "fit-width" => lang.text("По ширине · W", "Fit width · W"),
                "spread-single" => lang.text("Одна страница", "Single page"),
                "spread-odd" => lang.text("Разворот с нечётной страницы", "Two-page (odd)"),
                "spread-even" => lang.text("Разворот с чётной страницы", "Two-page (even)"),
                "continuous" => lang.text("Непрерывная прокрутка", "Continuous scrolling"),
                "find" => lang.text("Найти в PDF", "Find in PDF"),
                "copy" => lang.text(
                    "Ссылка на страницу · Shift+щелчок для URI CheKakObs",
                    "Page link · Shift+click for CheKakObs URI",
                ),
                "region" => lang.text("Выделить область", "Select region"),
                "annotations" => lang.text("Аннотации", "Annotations"),
                "sidebar" => lang.text("Миниатюры страниц", "Page thumbnails"),
                _ => lang.text("Закрыть PDF", "Close PDF"),
            };
            header = header.child(
                div()
                    .id(("pdf-control", i))
                    .cursor_pointer()
                    .flex_none()
                    .px(if compact { px(5.) } else { px(12.) })
                    .py_1()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .role(Role::Button)
                    .aria_label(title)
                    .child(label.to_owned())
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
                    .when(
                        (action == "fit-width" && self.pdf.zoom == vault::PdfState::FIT_WIDTH)
                            || (action == "fit-height"
                                && self.pdf.zoom == vault::PdfState::FIT_HEIGHT),
                        |d| d.bg(selected),
                    )
                    .when(
                        !self.pdf.continuous()
                            && matches!(
                                (action, self.pdf.spread()),
                                ("spread-single", vault::PdfSpread::Single)
                                    | ("spread-odd", vault::PdfSpread::Odd)
                                    | ("spread-even", vault::PdfSpread::Even)
                            ),
                        |d| d.bg(selected),
                    )
                    .when(
                        action == "adapt-theme" && self.appearance.pdf_adapt_theme,
                        |d| d.bg(selected),
                    )
                    .when(action == "continuous" && self.pdf.continuous(), |d| {
                        d.bg(selected)
                    })
                    .when(action == "region" && self.pdf.region.is_some(), |d| {
                        d.bg(selected)
                    })
                    .when(
                        action == "annotations" && self.pdf.browse_annotations,
                        |d| d.bg(selected),
                    )
                    .when(action == "sidebar", |d| {
                        d.when(self.pdf.sidebar.is_some(), |d| d.bg(selected)).when(
                            cfg!(all(test, windows)),
                            |d| {
                                #[cfg(all(test, windows))]
                                let d = d.relative().child(
                                    canvas(
                                        |b, _, _| {
                                            crate::smoke::PDF_SIDEBAR
                                                .with(|p| p.set(Some(b.center())))
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                );
                                d
                            },
                        )
                    })
                    .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                        let key = match (action, e.modifiers().shift) {
                            ("copy", true) => "page-uri",
                            ("region-link", true) => "region-uri",
                            _ => action,
                        };
                        s.pdf_key(key, w, cx);
                    })),
            )
        }
        div()
            .id("pdf-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x252529))
            .text_color(rgb(0xf5f2ff))
            .flex()
            .flex_col()
            .child(header)
            .when(self.pdf.browse_annotations, |d| {
                d.child(self.annotation_bar(t, cx))
            })
            .when_some(self.pdf.region.as_ref(), |d, r| {
                d.child(self.region_bar(r, cx))
            })
            .when_some(self.pdf.find.as_ref().filter(|f| f.searching()), |d, f| {
                d.child(self.find_bar(f, compact, cx))
            })
            .when(!self.pdf.message.is_empty(), |d| {
                d.child(div().px_3().text_sm().child(self.pdf.message.clone()))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when_some(self.pdf.sidebar.as_ref(), |d, bar| {
                        d.child(self.pdf_sidebar(bar, compact, cx))
                    })
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .when_some(self.pdf.partner(t).filter(|n| *n < t.page), |d, n| {
                                d.child(self.pdf.facing_page(t, n, cx))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .id(("pdf-paper", t.page as usize))
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .overflow_scroll()
                                    .when(self.pdf.get(t).is_some(), |d| {
                                        d.track_scroll(&self.pdf.scroll)
                                    })
                                    .child({
                                        let mut paper = div().relative().size_full().flex_none();
                                        if let Some(p) = self.pdf.get(t) {
                                            if self.pdf.zoom == vault::PdfState::FIT_HEIGHT {
                                                paper = div()
                                                    .relative()
                                                    .h_full()
                                                    .flex_none()
                                                    .self_start()
                                                    .aspect_ratio(
                                                        p.width as f32 / p.height.max(1) as f32,
                                                    );
                                            } else if self.pdf.zoom == vault::PdfState::FIT_WIDTH {
                                                paper = div()
                                                    .relative()
                                                    .w_full()
                                                    .flex_none()
                                                    .self_start()
                                                    .aspect_ratio(
                                                        p.width as f32 / p.height.max(1) as f32,
                                                    )
                                                    .child(self.pdf.track_width(t.page));
                                            } else if self.pdf.zoom > 0 {
                                                let scale = Pdf::zoom_scale(self.pdf.zoom);
                                                paper = paper
                                                    .w(px(p.width as f32 * scale))
                                                    .h(px(p.height as f32 * scale));
                                            }
                                            if self
                                                .pdf
                                                .arrival
                                                .get()
                                                .is_some_and(|(page, _, _)| page == t.page)
                                            {
                                                paper = paper.child(self.pdf.land_on_page(t.page));
                                            }
                                            paper = paper
                                                .child(self.pdf.paint_page(t, false, false, None))
                                                .when(!self.pdf.continuous(), |d| {
                                                    d.child(zoom::capture(cx.weak_entity()))
                                                });
                                            if self.pdf.reveal_mark.get() {
                                                if let Some(mark) = t.annotation().and_then(|id| {
                                                    p.annotations.iter().find(|m| m.id == id)
                                                }) {
                                                    paper = paper
                                                        .child(self.pdf.mark_destination(mark));
                                                } else if self
                                                    .pdf
                                                    .cache
                                                    .get(&key(t))
                                                    .is_some_and(|c| c.requested_geometry)
                                                {
                                                    self.pdf.reveal_mark.set(false);
                                                }
                                            }
                                            if let Some(region) = &self.pdf.region {
                                                paper =
                                                    paper.child(region.overlay(
                                                        p.width as f32 / p.height as f32,
                                                        cx,
                                                    ));
                                            } else if let Some(f) =
                                                self.pdf.find.as_ref().filter(|f| f.searching())
                                            {
                                                paper = paper.child(f.overlay(
                                                    t.page,
                                                    p.width as f32 / p.height as f32,
                                                    self.pdf.scroll.clone(),
                                                    cx,
                                                ))
                                            } else if p.preview_text.is_some()
                                                || (self.pdf.browse_annotations
                                                    && !p.annotations.is_empty())
                                                || p.annotations
                                                    .iter()
                                                    .any(|m| m.target_page.is_some())
                                            {
                                                paper = paper.child(self.pdf.annotation_layer(
                                                    t,
                                                    p.width as f32 / p.height as f32,
                                                    cx,
                                                ));
                                            }
                                        } else {
                                            if self
                                                .pdf
                                                .cache
                                                .get(&key(t))
                                                .is_some_and(|c| c.result.is_err())
                                            {
                                                self.pdf.reveal_mark.set(false);
                                            }
                                            paper = paper.child(self.pdf.content(t, true))
                                        }
                                        paper
                                    })
                                    .children(self.pdf.following_pages(t, cx)),
                            )
                            .when_some(self.pdf.partner(t).filter(|n| *n > t.page), |d, n| {
                                d.child(self.pdf.facing_page(t, n, cx))
                            })
                            .when(self.pdf.continuous(), |d| {
                                d.child(zoom::capture(cx.weak_entity()))
                                    .child(continuous::capture(cx.weak_entity()))
                            }),
                    ),
            )
    }
}

#[cfg(all(test, windows))]
pub(super) fn verify_hover_cancel() {
    // The first poll precedes spawn, the next one runs after the pipes are live.
    let polls = std::cell::Cell::new(0);
    let response = isolated_until(
        &sample(),
        2,
        &["--pdf-thumbnail-stdio", "--preview"],
        || {
            polls.set(polls.get() + 1);
            polls.get() == 2
        },
    );
    assert_eq!(polls.get(), 2);
    assert_eq!(response.unwrap_err(), "Предпросмотр отменён");
    eprintln!("PDF preview cancelled after worker spawn OK");
}
#[cfg(test)]
pub(super) fn sample() -> Vec<u8> {
    rotated(0)
}
#[cfg(test)]
fn rotated(angle: u16) -> Vec<u8> {
    sample_pages(angle, 2)
}
#[cfg(test)]
pub(super) fn sample_pages(angle: u16, count: usize) -> Vec<u8> {
    use std::fmt::Write;
    assert!(count >= 2);
    let mut data = "%PDF-1.4\n".to_owned();
    let mut offsets = vec![];
    let stream = |s: &str| format!("<< /Length {} >>\nstream\n{s}\nendstream", s.len());
    let mut objects=vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_owned(),
        format!("<< /Type /Page /Parent 2 0 R /Rotate {angle} /MediaBox [0 0 300 150] /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> /Contents 5 0 R >>"),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 150 300] /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> >> >> /Contents 6 0 R >>"
            .to_owned(),
        stream("1 0 0 rg 0 0 300 150 re f 0 g BT /F1 14 Tf 12 124 Td (First PDF Edge) Tj ET BT /F1 14 Tf 250 10 Td (Edge) Tj ET"),
        stream("0 1 0 rg 0 0 150 300 re f 0 g BT /F1 14 Tf 12 270 Td (Second PDF) Tj ET BT /F1 10 Tf 8 212 Td (cafe Cafe cafes caf\\351) Tj ET"),
    ];
    let mut kids = "3 0 R 4 0 R".to_string();
    for i in 2..count {
        write!(kids, " {} 0 R", objects.len() + 1).unwrap();
        objects.push(objects[2 + i % 2].clone());
    }
    objects[1] = format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>");
    if count == 80 {
        objects[0]="<< /Type /Catalog /Pages 2 0 R /Outlines 85 0 R /Names << /Dests << /Kids [90 0 R] >> >> /Dests << /end [84 0 R /Fit] >> >>".into();
        objects.extend([
            "<< /Type /Outlines /First 86 0 R /Last 89 0 R /Count 4 >>",
            "<< /Title (Start) /Parent 85 0 R /Dest [3 0 R /Fit] /Next 88 0 R /First 87 0 R /Last 87 0 R /Count 1 >>",
            "<< /Title <FEFF0413043B043004320430> /Parent 86 0 R /A << /S /GoTo /D (middle) >> >>",
            "<< /Title (External) /Parent 85 0 R /Prev 86 0 R /Next 89 0 R /A << /S /URI /URI (https://example.invalid/) >> >>",
            "<< /Title (End) /Parent 85 0 R /Prev 88 0 R /Dest /end >>",
            "<< /Names [(middle) << /D [44 0 R /XYZ 0 0 0] >>] >>",
        ].map(str::to_owned));
    }
    let size = objects.len() + 1;
    for obj in objects {
        offsets.push(data.len());
        writeln!(data, "{} 0 obj\n{obj}\nendobj", offsets.len()).unwrap();
    }
    let start = data.len();
    writeln!(data, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
    for offset in offsets {
        writeln!(data, "{offset:010} 00000 n ").unwrap()
    }
    writeln!(
        data,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    data.into_bytes()
}
#[cfg(all(test, windows))]
impl Pdf {
    pub(super) fn dimensions(&self, path: &str, page: u32) -> Option<(u32, u32, u32)> {
        self.cache.get(&(path.into(), page, false)).map(|c| {
            let p = c.result.as_ref().unwrap_or_else(|e| panic!("{e}"));
            (p.width, p.height, p.count)
        })
    }
    pub(super) fn failed(&self, path: &str) -> bool {
        self.cache
            .get(&(path.into(), 1, false))
            .is_some_and(|c| c.result.is_err())
    }
}
#[cfg(test)]
mod tests {
    use super::sample;
    fn raster(bytes: &[u8], number: u32) -> vault::Result<(Vec<u8>, u32)> {
        super::raster_snapshot(bytes.to_vec(), number, [2048.; 2], true).map(|f| (f.png, f.count))
    }
    #[test]
    fn several_readers_share_page_budget() {
        let pages = (1..=9)
            .map(|page| vault::PdfTarget {
                page,
                ..vault::PdfTarget::new("one.pdf".into())
            })
            .collect::<Vec<_>>();
        let mut keys = vec![super::key(&pages[0])];
        super::queue_readers(
            &mut keys,
            [pages.iter(), pages[6..].iter(), pages[7..].iter()].into_iter(),
        );
        assert_eq!(
            keys.iter().map(|k| k.1).collect::<Vec<_>>(),
            [1, 2, 7, 8, 3, 9]
        );
        super::queue_readers(&mut keys, std::iter::once(pages.iter()));
        assert_eq!(keys.len(), super::PAGE_LIMIT);
    }
    #[test]
    fn sections() {
        assert_eq!(vault::pdf_outline(sample()).unwrap(), (vec![], 2));
        let (items, count) = vault::pdf_outline(super::sample_pages(0, 80)).unwrap();
        assert_eq!(count, 80);
        assert_eq!(
            items
                .iter()
                .map(|s| (s.title.as_str(), s.depth, s.page))
                .collect::<Vec<_>>(),
            [
                ("Start", 0, Some(1)),
                ("Глава", 1, Some(40)),
                ("External", 0, None),
                ("End", 0, Some(80))
            ]
        );
    }
    #[test]
    fn cyclic_outline() {
        let mut pdf = String::from_utf8(super::sample_pages(0, 80)).unwrap();
        pdf = pdf
            .replace("/Next 88 0 R", "/Next 86 0 R")
            .replace("/Kids [90 0 R]", "/Kids [85 0 R]");
        let (items, count) = vault::pdf_outline(pdf.into_bytes()).unwrap();
        assert_eq!(count, 80);
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].page, None)
    }
    #[test]
    fn rotated_text() {
        for angle in [0, 90, 180, 270] {
            let pages = vault::pdf_text(super::rotated(angle)).unwrap();
            assert_eq!(pages[0].text, "First PDF Edge\nEdge", "{angle}");
            assert_eq!(vault::pdf_matches(&pages, "first pdf").len(), 1)
        }
    }
    #[test]
    fn pdf_positions() {
        let bytes = sample();
        let pages = vault::pdf_text(bytes.clone()).unwrap();
        assert_eq!(pages[0].text, "First PDF Edge\nEdge");
        assert_eq!(pages[1].text, "Second PDF\ncafe Cafe cafes café");
        let matches = vault::pdf_matches(&pages, "pdf");
        assert_eq!(matches.len(), 2);
        for hit in matches {
            let layer = &pages[hit.page as usize - 1];
            let rects = layer.rects(hit.range.clone());
            assert_eq!(rects.len(), 1);
            let [l, t, r, b] = rects[0].map(|v| v as u32);
            let (png, _) = raster(&bytes, hit.page).unwrap();
            let img = image::load_from_memory(&png).unwrap().to_rgb8();
            let mut ink = 0;
            for y in t * img.height() / 65535..b * img.height() / 65535 {
                for x in l * img.width() / 65535..r * img.width() / 65535 {
                    let [r, g, _] = img.get_pixel(x, y).0;
                    ink += usize::from(r.max(g) < 80);
                }
            }
            assert!(ink > 100, "{ink}, {rects:?}");
            let selection = layer.at((l + 20) as u16, ((t + b) / 2) as u16).unwrap();
            assert_eq!(layer.text[selection].trim(), "P")
        }
    }
    #[test]
    fn two_pdf_pages() {
        let bytes = sample();
        for (page, color) in [(1, [255, 0, 0]), (2, [0, 255, 0])] {
            let (png, n) = raster(&bytes, page).unwrap();
            assert_eq!(n, 2);
            let img = image::load_from_memory(&png).unwrap().to_rgb8();
            assert_eq!(img.get_pixel(512, 512).0, color)
        }
        assert!(raster(&bytes, 3).is_err());
        assert!(raster(b"%PDF-1.4\nbroken", 1).is_err());
    }
}
