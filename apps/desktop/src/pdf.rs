use super::*;
mod find;
mod outline;
mod thumbnails;
use std::collections::BTreeMap;
use vault::PdfTarget;

type Key = (String, u32, bool);
type Stamp = Option<(u64, std::time::SystemTime)>;
struct Page {
    image: Arc<RenderImage>,
    count: u32,
    width: u32,
    height: u32,
}
struct Cached {
    stamp: Stamp,
    result: vault::Result<Page>,
}
#[derive(Default)]
pub(super) struct Pdf {
    pub active: Option<PdfTarget>,
    pub find: Option<find::Find>,
    sidebar: Option<thumbnails::Sidebar>,
    pub tabs: Vec<vault::PdfState>,
    cache: BTreeMap<Key, Cached>,
    busy: bool,
    generation: Arc<()>,
    zoom: i32,
    pub scroll: ScrollHandle,
    digits: String,
    message: String,
}
fn key(target: &PdfTarget) -> Key {
    (target.path.clone(), target.page, false)
}

const PAGE_LIMIT: usize = 6;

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
#[cfg(not(windows))]
fn raster_at(_: &[u8], _: u32, _: [f32; 2]) -> vault::Result<(Vec<u8>, u32)> {
    Err("Просмотр PDF доступен в Windows".into())
}

// Worker protocol: one bounded snapshot on stdin, one page on stdout.
// A zero page count denotes a renderer error encoded in UTF-8.
#[cfg(windows)]
pub(super) fn worker(mode: &str) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut input = std::io::stdin().lock();
    let mut page = [0u8; 4];
    input.read_exact(&mut page)?;
    let mut bytes = Vec::new();
    input.take((64 << 20) + 1).read_to_end(&mut bytes)?;
    let (body, count) = if bytes.len() > 64 << 20 || !bytes.starts_with(b"%PDF-") {
        (b"Invalid PDF".to_vec(), 0)
    } else if mode == "--pdf-outline-stdio" {
        vault::pdf_outline(bytes)
            .and_then(|(sections, count)| {
                let body = serde_json::to_vec(&sections).map_err(|e| e.to_string())?;
                if body.len() > 24 << 20 {
                    return Err("Слишком большое оглавление PDF".into());
                }
                Ok((body, count))
            })
            .unwrap_or_else(|e| (e.into_bytes(), 0))
    } else if page == [0; 4] {
        vault::pdf_text(bytes)
            .and_then(|pages| {
                let body = serde_json::to_vec(&pages).map_err(|e| e.to_string())?;
                if body.len() > 24 << 20 {
                    return Err("Слишком большой текстовый слой PDF".into());
                }
                Ok((body, pages.len() as u32))
            })
            .unwrap_or_else(|e| (e.into_bytes(), 0))
    } else {
        raster_at(
            &bytes,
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
        )
        .unwrap_or_else(|e| (e.into_bytes(), 0))
    };
    let mut output = std::io::stdout().lock();
    output.write_all(&count.to_le_bytes())?;
    output.write_all(&body)?;
    output.flush()
}
#[cfg(windows)]
fn isolated(bytes: &[u8], page: u32, mode: &str) -> vault::Result<(Vec<u8>, u32)> {
    isolated_until(bytes, page, &[mode], || false)
}
#[cfg(windows)]
fn isolated_until(
    bytes: &[u8],
    page: u32,
    args: &[&str],
    cancel: impl Fn() -> bool,
) -> vault::Result<(Vec<u8>, u32)> {
    use std::{
        io::{Read, Write},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let err = |e: std::io::Error| format!("Процесс PDF · {e}");
    #[cfg(not(test))]
    let exe = std::env::current_exe().map_err(err)?;
    // The unit-test executable has the Rust test harness as its entry point.
    #[cfg(test)]
    let exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release/CheKakObs.exe")
        .canonicalize()
        .map_err(err)?;
    if cancel() {
        return Err("Предпросмотр отменён".into());
    }
    let mut child = Command::new(exe)
        .args(args)
        .creation_flags(0x08000000)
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
            output.take((24 << 20) + 5).read_to_end(&mut payload)?;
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
    if response.len() < 4 || response.len() > (24 << 20) + 4 {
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
pub(super) fn hover_page(
    v: &Vault,
    t: PdfTarget,
    cancel: impl Fn() -> bool,
) -> vault::Result<preview::Content> {
    let stamp = v.pdf_stamp(&t.path).ok_or("PDF недоступен")?;
    let bytes = v.pdf_bytes(&t.path)?;
    #[cfg(windows)]
    let (png, count) = isolated_until(
        &bytes,
        t.page,
        &["--pdf-thumbnail-stdio", "--preview"],
        &cancel,
    )?;
    #[cfg(not(windows))]
    let (png, count) = raster_at(&bytes, t.page, [660., 400.])?;
    if cancel() {
        return Err("Предпросмотр отменён".into());
    }
    if v.pdf_stamp(&t.path) != Some(stamp) {
        return Err("PDF изменился во время предпросмотра".into());
    }
    let (image, width, height) = pictures::pdf_image(&png)?;
    Ok(preview::Content {
        lines: vec![],
        path: t.path,
        text: format!("Стр. {} из {count}", t.page),
        picture: Some((image, [width, height])),
    })
}
fn render(v: &Vault, k: &Key) -> vault::Result<Page> {
    let bytes = v.pdf_bytes(&k.0)?;
    #[cfg(windows)]
    let (png, count) = isolated(
        &bytes,
        k.1,
        if k.2 {
            "--pdf-thumbnail-stdio"
        } else {
            "--pdf-render-stdio"
        },
    )?;
    #[cfg(not(windows))]
    let (png, count) = raster_at(&bytes, k.1, [if k.2 { 256. } else { 2048. }; 2])?;
    let (image, width, height) = pictures::pdf_image(&png)?;
    Ok(Page {
        image,
        count,
        width,
        height,
    })
}

impl Pdf {
    fn position(&self) -> [u16; 2] {
        if self.zoom == 0 {
            return [0; 2];
        }
        let p = self.scroll.offset();
        [p.x, p.y].map(|v| (-f32::from(v)).round() as u16)
    }
    pub(super) fn states(&self) -> Vec<vault::PdfState> {
        let mut tabs = self.tabs.clone();
        if let Some(t) = &self.active
            && let Some(tab) = tabs.iter_mut().find(|tab| tab.active)
        {
            tab.page = t.page;
            tab.zoom = self.zoom;
            tab.scroll = self.position();
        }
        tabs
    }
    pub(super) fn leave(&mut self) {
        self.find = None;
        self.sidebar = None;
        let position = self.position();
        if let Some(t) = self.active.take()
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.active)
        {
            tab.page = t.page;
            tab.zoom = self.zoom;
            tab.scroll = position;
            tab.active = false;
        }
    }
    fn get(&self, t: &PdfTarget) -> Option<&Page> {
        self.cache.get(&key(t))?.result.as_ref().ok()
    }
    pub(super) fn inactive_page(&self, t: &PdfTarget, state: &vault::PdfState) -> AnyElement {
        let Some(page) = self.get(t).filter(|_| state.zoom > 0) else {
            return self.content(t, false);
        };
        let scale = 0.5 + 0.25 * state.zoom as f32;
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
                    .child(self.content(t, false)),
            )
            .into_any_element()
    }
    pub(super) fn content(&self, t: &PdfTarget, enlarged: bool) -> AnyElement {
        match self.cache.get(&key(t)).map(|c| &c.result) {
            Some(Ok(p)) => {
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
        if let Some(host) = &self.file_host {
            host.route(Cmd::Open(target.path), cx);
            return;
        }
        self.show_pdf(target, false, w, cx)
    }
    pub(super) fn select_pdf(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.show_pdf(PdfTarget::new(path), true, w, cx)
    }
    pub(super) fn close_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_host.is_some() {
            w.remove_window();
            return;
        }
        if self.close_shared(w, cx) {
            return;
        }
        self.close_linked_file(cx);
        let Some(i) = self.pdf.tabs.iter().position(|tab| tab.active) else {
            return;
        };
        self.remember_closed(reopen::Closed::Pdf(self.pdf.states().remove(i)));
        self.pdf.leave();
        let removed = self.pdf.tabs.remove(i);
        self.file_slots.retain(|(p, _)| p != &removed.path);
        if self.after_file_close(w, cx) {
            return;
        }
        if let Some(tab) = self.pdf.tabs.get(i).or_else(|| self.pdf.tabs.last()) {
            self.select_pdf(tab.path.clone(), w, cx);
        } else {
            self.focus_document(w, cx);
        }
        cx.notify()
    }
    fn show_pdf(
        &mut self,
        mut target: PdfTarget,
        resume: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_file_group(&target.path, w, cx) {
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        self.leave_base();
        self.leave_graph();
        self.leave_board();
        self.pdf.scroll = ScrollHandle::new();
        if let Some(tab) = self.pdf.tabs.iter_mut().find(|tab| tab.path == target.path) {
            tab.active = true;
            if resume {
                target.page = tab.page;
                let [x, y] = tab.scroll.map(|v| px(-f32::from(v)));
                self.pdf.scroll.set_offset(point(x, y))
            }
            self.pdf.zoom = tab.zoom;
        } else {
            self.pdf.tabs.push(vault::PdfState {
                path: target.path.clone(),
                page: target.page,
                zoom: 0,
                scroll: [0; 2],
                active: true,
            });
            self.pdf.zoom = 0;
        }
        self.visit_document(&target.path);
        self.pdf.active = Some(target);
        self.pdf.message.clear();
        self.pdf.digits.clear();
        self.view_focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn pdf_copy(&self, key: &str) -> vault::Result<String> {
        let t = self.pdf.active.as_ref().ok_or("Откройте PDF")?;
        let page = t.page;
        let selected = self.pdf.find.as_ref().and_then(|f| f.text(page));
        let result = self.pdf_page_link(&t.path, page);
        match (key, selected) {
            ("copy-text", Some(text)) => Ok(text.to_string()),
            ("quote", Some(text)) => {
                result.map(|link| format!("> {}\n>\n> {link}", text.replace('\n', "\n> ")))
            }
            ("quote" | "copy-text", None) => Err("Выделите текст или найдите фрагмент".into()),
            _ => result,
        }
    }
    pub(super) fn pdf_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = &self.pdf.active else { return };
        let count = self.pdf.get(t).map(|p| p.count);
        let page = t.page;
        self.pdf.message.clear();
        if key.len() == 1
            && key.as_bytes()[0].is_ascii_digit()
            && (key != "0" || !self.pdf.digits.is_empty())
        {
            if self.pdf.digits.len() < 9 {
                self.pdf.digits.push_str(key)
            }
            cx.notify();
            return;
        }
        if key == "backspace" {
            self.pdf.digits.pop();
            cx.notify();
            return;
        }
        let digits = std::mem::take(&mut self.pdf.digits);
        match key {
            "enter" => {
                if let Ok(number) = digits.parse::<u32>() {
                    if count.is_some_and(|n| number <= n) {
                        self.pdf.active.as_mut().unwrap().page = number
                    } else {
                        self.pdf.message = "Нет такой страницы".into()
                    }
                }
            }
            "sidebar" => self.toggle_pdf_sidebar(w, cx),
            "find" => self.find_pdf(w, cx),
            "close-find" => {
                self.pdf.find = None;
                self.view_focus.focus(w, cx);
            }
            "prev-hit" | "next-hit" => {
                if let Some(f) = &mut self.pdf.find {
                    f.select(
                        self.pdf.active.as_mut().unwrap(),
                        if key == "prev-hit" { -1 } else { 1 },
                    );
                }
            }
            "copy-text" | "quote" | "copy" => {
                let result = self.pdf_copy(key);
                self.pdf.message = match result {
                    Ok(link) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(link));
                        "Скопировано".into()
                    }
                    Err(e) => e,
                }
            }

            "escape" => return self.close_pdf(w, cx),
            "+" | "=" => self.pdf.zoom = (self.pdf.zoom + 1).min(5),
            "-" => self.pdf.zoom = (self.pdf.zoom - 1).max(0),
            "0" => self.pdf.zoom = 0,
            _ => {
                let next = match key {
                    "home" => 1,
                    "end" => count.unwrap_or(page),
                    "right" | "pagedown" | "down" if count.is_some_and(|n| page < n) => page + 1,
                    "left" | "pageup" | "up" => page.saturating_sub(1).max(1),
                    _ => return,
                };
                self.pdf.active.as_mut().unwrap().page = next;
            }
        }
        if self.pdf.zoom == 0 || self.pdf.active.as_ref().is_some_and(|t| t.page != page) {
            self.pdf.scroll.set_offset(Default::default())
        }
        cx.notify()
    }
    pub(super) fn pdf_pages(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if self.pdf.busy {
            return;
        }
        let mut keys = Vec::new();
        if let Some(t) = &self.pdf.active {
            keys.push(key(t))
        }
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
        let active = (self.preview() && !self.special_view() && self.graph.is_none())
            .then_some(self.page.as_slice());
        let readers = self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
            .filter(|p| p.state.reading && p.file.is_none() && !p.state.empty_tabs.contains(&true))
            .map(|p| p.page.as_slice());
        queue_readers(
            &mut keys,
            active
                .into_iter()
                .chain(readers)
                .map(|rows| rows.iter().filter_map(|line| line.pdf.as_ref())),
        );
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
            .map(|(k, c)| (k.clone(), c.stamp))
            .collect::<BTreeMap<_, _>>();
        if !refresh && known.len() == keys.len() {
            return;
        }
        let generation = self.pdf.generation.clone();
        self.pdf.busy = true;
        let vault = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            for k in keys {
                let stamp = vault.pdf_stamp(&k.0);
                if known.get(&k) != Some(&stamp) {
                    let result = render(&vault, &k);
                    return Some((k, Cached { stamp, result }));
                }
            }
            None
        });
        cx.spawn(async move |this, cx| {
            let entry = job.await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&generation, &s.pdf.generation) {
                    return;
                }
                s.pdf.busy = false;
                if let Some((k, entry)) = &entry
                    && s.pdf.active.as_ref().is_some_and(|t| t.path == k.0)
                    && s.pdf.find.as_ref().is_some_and(|f| f.stale(entry.stamp))
                {
                    s.pdf.find = None;
                    s.pdf.message = "PDF изменился. Откройте поиск снова".into();
                }
                if let Some((k, entry)) = &entry
                    && s.pdf.active.as_ref().is_some_and(|t| t.path == k.0)
                    && s.pdf
                        .sidebar
                        .as_ref()
                        .and_then(|b| b.outline.as_ref())
                        .is_some_and(|o| o.stale(entry.stamp))
                {
                    s.pdf.sidebar = None;
                    s.pdf.message = "PDF изменился. Откройте оглавление снова".into();
                }
                if let Some((k, entry)) = entry
                    && let Some(old) = s.pdf.cache.insert(k, entry)
                    && let Ok(p) = old.result
                {
                    cx.drop_image(p.image, None)
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn pdf_inline(
        &self,
        t: &PdfTarget,
        i: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let target = t.clone();
        div()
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
            .cursor_pointer()
            .child(
                div()
                    .p_2()
                    .text_sm()
                    .child(format!("{}   ·   стр. {}   ↗", t.path, t.page)),
            )
            .child(
                div()
                    .h(px(t.height.unwrap_or(420) as f32))
                    .w_full()
                    .bg(rgb(0x303036))
                    .text_color(rgb(0xeeeeee))
                    .child(self.pdf.content(t, false)),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.open_pdf(target.clone(), w, cx)
            }))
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
        let mut header = div()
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
            ("-", "−"),
            ("0", "Вписать"),
            ("+", "+"),
            ("find", "Текст"),
            ("copy", "Ссылка"),
            ("sidebar", "▥"),
            ("escape", "×  Esc"),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 1 {
                header = header.child(if self.pdf.digits.is_empty() {
                    format!("{} / {count}", t.page)
                } else {
                    format!("{} ↵", self.pdf.digits)
                })
            }
            header = header.child(
                div()
                    .id(("pdf-control", i))
                    .cursor_pointer()
                    .flex_none()
                    .px(if compact { px(5.) } else { px(12.) })
                    .py_1()
                    .rounded_sm()
                    .hover(|d| d.bg(rgb(0x454451)))
                    .child(label)
                    .when(action == "sidebar", |d| {
                        d.when(self.pdf.sidebar.is_some(), |d| d.bg(rgb(0x5e488c)))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("Миниатюры страниц")
                                    .build(w, cx)
                            })
                            .when(cfg!(all(test, windows)), |d| {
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
                            })
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.pdf_key(action, w, cx))),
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
            .when_some(self.pdf.find.as_ref(), |d, f| {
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
                            .min_w_0()
                            .id(("pdf-paper", t.page as usize))
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .overflow_scroll()
                            .when(self.pdf.get(t).is_some(), |d| {
                                d.track_scroll(&self.pdf.scroll)
                            })
                            .child({
                                let mut paper = div().relative().size_full().flex_none();
                                if let Some(p) = self.pdf.get(t) {
                                    if self.pdf.zoom > 0 {
                                        let scale = 0.5 + 0.25 * self.pdf.zoom as f32;
                                        paper = paper
                                            .w(px(p.width as f32 * scale))
                                            .h(px(p.height as f32 * scale));
                                    }
                                    paper = paper.child(self.pdf.content(t, false));
                                    if let Some(f) = &self.pdf.find {
                                        paper = paper.child(f.overlay(
                                            t.page,
                                            p.width as f32 / p.height as f32,
                                            self.pdf.scroll.clone(),
                                            cx,
                                        ))
                                    }
                                } else {
                                    paper = paper.child(self.pdf.content(t, true))
                                }
                                paper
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
#[cfg(all(test, windows))]
pub(super) fn sample() -> Vec<u8> {
    rotated(0)
}
#[cfg(all(test, windows))]
fn rotated(angle: u16) -> Vec<u8> {
    sample_pages(angle, 2)
}
#[cfg(all(test, windows))]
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
#[cfg(all(test, windows))]
mod tests {
    use super::sample;
    fn raster(bytes: &[u8], number: u32) -> vault::Result<(Vec<u8>, u32)> {
        super::raster_at(bytes, number, [2048.; 2])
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
