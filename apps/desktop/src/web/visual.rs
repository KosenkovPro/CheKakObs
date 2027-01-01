//! WebKit receives inert markup and opaque link indices. GPUI owns networking.
pub(super) mod child;
mod transfer;
use super::{Desk, Op, Page, site_worker};
use gpui::Context;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    rc::Rc,
    sync::{
        Arc, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use vault::web::{
    Filter,
    reader::redirect,
    snapshot::{Asset, Kind, Resource, Snapshot},
};

struct Worker {
    commands: Rc<std::sync::mpsc::Sender<u8>>,
    selections: async_channel::Receiver<String>,
}

#[derive(Default)]
pub(super) struct Visual {
    pub(super) source: Option<Arc<Snapshot>>,
    pub(super) surface: Option<Rc<child::Surface>>,
    pub(super) extracting: bool,
    worker: Option<Worker>,
    full_reader: Option<Box<(String, super::reader::Navigation)>>,
    ticket: Option<Arc<()>>,
    pub(super) ready: bool,
    resume: bool,
}

impl Visual {
    pub(super) fn request_page(&mut self) {
        self.resume = true;
    }
    pub(super) fn requested(&self) -> bool {
        self.resume || self.active()
    }
    pub(super) fn active(&self) -> bool {
        self.ticket.is_some()
    }
    pub(super) fn close(&mut self) {
        self.surface.take();
        self.worker = None;
        self.extracting = false;
        self.ticket = None;
        self.ready = false;
        self.resume = false;
    }
    pub(super) fn unload(&mut self) {
        let resume = self.active();
        self.close();
        self.source = None;
        self.full_reader = None;
        self.resume = resume;
    }
}

pub(super) enum Signal {
    Print,
    Copy(String),
    #[cfg(target_os = "linux")]
    Paint,
    Fallback(String),
    Ready,
    Link(usize),
    Move(Op),
    Failed,
    Screen,
}

fn fetch(
    resource: &Resource,
    filter: &Filter,
    ticket: &Weak<()>,
    start: Instant,
    quota: &AtomicUsize,
) -> Result<Option<Asset>, ()> {
    let mut url = resource.url.clone();
    for _ in 0..=5 {
        if ticket.strong_count() == 0
            || start.elapsed() > Duration::from_secs(16)
            || quota.load(Ordering::Relaxed) == 0
        {
            return Ok(None);
        }
        if filter.blocks(&url) {
            return Err(());
        }
        let agent = crate::updates::http_agent(url.starts_with("https://"));
        let Ok(mut response) = agent
            .get(&url)
            .header("User-Agent", "CheKakObs-Reader")
            .header("Accept-Encoding", "identity")
            .header(
                "Accept",
                if resource.kind == Kind::Image {
                    "image/png,image/jpeg,image/webp,image/gif"
                } else {
                    "text/css"
                },
            )
            .call()
        else {
            return Ok(None);
        };
        match response.status().as_u16() {
            301 | 302 | 303 | 307 | 308 => {
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or(())?;
                url = redirect(&url, location).map_err(|_| ())?;
            }
            200 => {
                let Some(mime) = response
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
                else {
                    return Ok(None);
                };
                let max = if resource.kind == Kind::Image {
                    4 << 20
                } else {
                    512 << 10
                };
                let mut bytes = Vec::new();
                let mut buf = [0u8; 16384];
                let mut input = response.body_mut().as_reader();
                loop {
                    if ticket.strong_count() == 0 {
                        return Ok(None);
                    }
                    let Ok(n) = input.read(&mut buf) else {
                        return Ok(None);
                    };
                    if n == 0 {
                        break;
                    }
                    if quota
                        .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                            left.checked_sub(n)
                        })
                        .is_err()
                        || bytes.len() + n > max
                    {
                        return Ok(None);
                    }
                    bytes.extend_from_slice(&buf[..n]);
                }
                return Ok(Asset::from_response(resource.kind, &mime, &bytes));
            }
            _ => return Ok(None),
        }
    }
    Err(())
}

fn build(source: &Snapshot, filter: &Filter, ticket: &Weak<()>) -> vault::Result<(String, usize)> {
    let start = Instant::now();
    let quota = AtomicUsize::new(12 << 20);
    let blocked = AtomicUsize::new(0);
    let mut assets: Vec<_> = source.resources().iter().map(|_| None).collect();
    // At most four simultaneous requests. Per-tab lifetime also invalidates
    // pending redirects when the filter changes or a document is replaced.
    std::thread::scope(|scope| {
        let width = assets.len().div_ceil(4).max(1);
        for (slots, resources) in assets
            .chunks_mut(width)
            .zip(source.resources().chunks(width))
        {
            let (quota, blocked) = (&quota, &blocked);
            scope.spawn(move || {
                for (slot, resource) in slots.iter_mut().zip(resources) {
                    match fetch(resource, filter, ticket, start, quota) {
                        Ok(asset) => *slot = asset,
                        Err(()) => {
                            blocked.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });
    Ok((source.render(&assets)?, blocked.into_inner()))
}

fn worker(
    origin: String,
    html: String,
    ticket: Weak<()>,
    commands: std::sync::mpsc::Receiver<u8>,
    selections: async_channel::Sender<String>,
) -> std::io::Result<async_channel::Receiver<Signal>> {
    let (tx, rx) = async_channel::bounded(8);
    std::thread::Builder::new()
        .name("web-page".into())
        .spawn(move || {
            if ticket.strong_count() == 0 {
                return;
            }
            let Ok(mut child) = std::env::current_exe().and_then(|exe| {
                Command::new(exe)
                    .arg("--page-stdio")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
            }) else {
                let _ = tx.try_send(Signal::Failed);
                return;
            };
            let mut input = child.stdin.take().expect("piped HTML");
            let mut output = child.stdout.take().expect("piped events");
            let started = Instant::now();
            let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let loaded = ready.clone();
            let (handoff, writer) = std::sync::mpsc::sync_channel(1);
            let reader = std::thread::Builder::new()
                .name("web-page-events".into())
                .spawn(move || {
                    if input
                        .write_all(&(origin.len() as u16).to_le_bytes())
                        .and_then(|_| input.write_all(origin.as_bytes()))
                        .and_then(|_| input.write_all(&(html.len() as u32).to_le_bytes()))
                        .and_then(|_| input.write_all(html.as_bytes()))
                        .is_err()
                    {
                        return;
                    }
                    drop(html);
                    if handoff.send(input).is_err() {
                        return;
                    }
                    let mut byte = [0];
                    while output.read_exact(&mut byte).is_ok() {
                        let signal = match byte[0] {
                            site_worker::READY => {
                                loaded.store(true, Ordering::Release);
                                Signal::Ready
                            }
                            site_worker::NO_SCREEN => Signal::Screen,
                            b'L' => {
                                let mut index = [0; 2];
                                if output.read_exact(&mut index).is_err() {
                                    break;
                                }
                                Signal::Link(u16::from_le_bytes(index) as usize)
                            }
                            site_worker::SELECT => {
                                let mut length = [0; 4];
                                if output.read_exact(&mut length).is_err() {
                                    break;
                                }
                                let len = u32::from_le_bytes(length) as usize;
                                if len > site_worker::SELECTION_LIMIT {
                                    break;
                                }
                                let mut data = vec![0; len];
                                if output.read_exact(&mut data).is_err() {
                                    break;
                                }
                                let Ok(json) = String::from_utf8(data) else {
                                    break;
                                };
                                if selections.try_send(json).is_err() {
                                    break;
                                }
                                continue;
                            }
                            site_worker::RETURN_TO_READER => Signal::Move(Op::Reader),
                            site_worker::FIND => Signal::Move(Op::Find),
                            b'U' => Signal::Move(Op::Reload),
                            b'B' => Signal::Move(Op::Back),
                            b'A' => Signal::Move(Op::Forward),
                            _ => break,
                        };
                        if tx.send_blocking(signal).is_err() {
                            break;
                        }
                    }
                });
            let mut pipe = None;
            while ticket.strong_count() != 0 && reader.as_ref().is_ok_and(|t| !t.is_finished()) {
                if pipe.is_none() {
                    pipe = writer.try_recv().ok();
                }
                if let Some(input) = &mut pipe {
                    // Only one capture is in flight. A zoom arriving in the
                    // same batch must not overwrite the capture mode.
                    let mut zoom = None;
                    let mut capture = None;
                    for code in commands.try_iter() {
                        if matches!(code, site_worker::SELECT | site_worker::FIND) {
                            capture = Some(code);
                        } else {
                            zoom = Some(code);
                        }
                    }
                    if zoom.is_some_and(|code| input.write_all(&[code]).is_err())
                        || capture.is_some_and(|code| input.write_all(&[code]).is_err())
                    {
                        break;
                    }
                }
                if !ready.load(Ordering::Acquire) && started.elapsed() > Duration::from_secs(30) {
                    break;
                }
                match child.try_wait() {
                    Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                    Ok(Some(_)) => return,
                    Err(_) => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        })?;
    Ok(rx)
}

impl Page {
    pub(super) fn visual_loaded(&mut self, source: Option<Arc<Snapshot>>, cx: &mut Context<Desk>) {
        self.visual.source = source;
        if std::mem::take(&mut self.visual.resume) && self.visual.source.is_some() {
            self.toggle_visual(cx);
        }
    }
    pub(super) fn toggle_visual(&mut self, cx: &mut Context<Desk>) {
        if self.visual.active() {
            self.return_to_reader(cx);
            return;
        }
        let Some(source) = self.visual.source.clone() else {
            return;
        };
        let filter = self.filter.borrow().clone();
        if filter.blocks(&self.url) || !self.loaded {
            return;
        }
        if let Some(full) = self.visual.full_reader.take() {
            let (text, nav) = *full;
            self.text = Some(text);
            self.nav.replace_content(nav);
            self.message.clear();
            self.generation = self.generation.wrapping_add(1);
        }
        let owner = Arc::new(());
        let ticket = Arc::downgrade(&owner);
        self.visual.ticket = Some(owner);
        self.find = None;
        self.selection = Default::default();
        let life = Rc::downgrade(&self.life);
        let origin = vault::web::snapshot::origin(&self.url);
        let check = ticket.clone();
        let work = cx
            .background_executor()
            .spawn(async move { build(&source, &filter, &check) });
        cx.spawn(async move |desk, cx| {
            let result = work.await;
            if ticket.strong_count() == 0 {
                return;
            }
            let mut events = match result {
                Ok((html, blocked)) => {
                    let (tx, rx) = async_channel::bounded(16);
                    let _ = desk.update(cx, |d, cx| {
                        let Some(i) = d.web.locate(&life) else {
                            return;
                        };
                        let page = &mut d.web.items[i];
                        page.blocked += blocked;
                        page.visual.surface = Some(child::Surface::new(html, tx));
                        cx.notify();
                    });
                    Some(rx)
                }
                Err(_) => None,
            };
            loop {
                let event = if let Some(rx) = &events {
                    rx.recv().await.ok()
                } else {
                    Some(Signal::Failed)
                };
                if ticket.strong_count() == 0 {
                    break;
                }
                if let Some(Signal::Fallback(html)) = event {
                    let (sender, commands) = super::worker_commands();
                    let (tx, selections) = async_channel::bounded(1);
                    let _ = desk.update(cx, |d, cx| {
                        let Some(i) = d.web.locate(&life) else {
                            return;
                        };
                        let visual = &mut d.web.items[i].visual;
                        visual.surface = None;
                        visual.worker = Some(Worker {
                            commands: sender,
                            selections,
                        });
                        cx.notify();
                    });
                    events = worker(origin.clone(), html, ticket.clone(), commands, tx).ok();
                    continue;
                }
                let keep = desk.update(cx, |d, cx| {
                    let Some(i) = d.web.locate(&life) else {
                        return false;
                    };
                    if matches!(event, Some(Signal::Move(Op::Find))) {
                        let p = &d.web.items[i];
                        if p.visual.ready
                            && p.presented.get()
                            && p.can_find_page()
                            && (p.host.is_some() || d.web.active == Some(i))
                            && d.web_find_chord("Ctrl+F")
                            && !d.mcp_dialog_open()
                            && !d.jump_busy(cx)
                        {
                            let host = p.host.unwrap_or(d.settings_owner);
                            let p = &mut d.web.items[i];
                            p.find_in_visual(host, cx);
                            // The worker still needs to send its capture.
                            return true;
                        }
                        return true;
                    }
                    let p = &mut d.web.items[i];
                    match event {
                        Some(Signal::Copy(text)) if p.visual.ready && p.presented.get() => {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        }
                        Some(Signal::Ready) => p.visual.ready = true,
                        Some(Signal::Link(index)) if p.visual.ready => {
                            if let Some(url) = p
                                .visual
                                .source
                                .as_ref()
                                .and_then(|s| s.link(index))
                                .map(str::to_owned)
                            {
                                let _ = p.follow_address(url, cx);
                            }
                        }
                        Some(Signal::Move(Op::Reader)) if p.visual.ready => p.return_to_reader(cx),
                        Some(Signal::Move(Op::Reload)) if p.visual.ready => p.load_text(cx),
                        Some(Signal::Move(op)) if p.visual.ready => p.history(op, cx),
                        Some(Signal::Screen) | Some(Signal::Failed) | None => {
                            if !p.visual.ready {
                                p.message = if matches!(event, Some(Signal::Screen)) {
                                    "Второй экран недоступен для WebKit"
                                } else {
                                    "Не удалось открыть WebKit. Доступен режим чтения."
                                }
                                .into();
                            }
                            p.visual.close();
                        }
                        _ => {}
                    }
                    cx.notify();
                    ticket.strong_count() != 0
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
}
