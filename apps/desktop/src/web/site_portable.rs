//! Embed the reviewed edition. A separate WebKit process handles PDF export
//! and provides a fallback on systems without a usable child surface.
use super::site_worker::{FOCUS, NO_SCREEN, PRINT, PRINT_ERROR, PRINT_RETURNED, READY};
use super::visual::{Signal, child::Surface};
use super::*;
use std::{
    cell::Cell,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    time::Duration,
};

pub(crate) struct Preview {
    edition: Arc<crate::publish::PrintDocument>,
    process: Option<Child>,
    commands: Option<Rc<mpsc::Sender<u8>>>,
    embedded: Option<(Rc<Surface>, async_channel::Sender<Signal>)>,
    life: Rc<()>,
    loaded: bool,
    printing: Cell<bool>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        // Dropping commands closes stdin once the writer has finished. Reap
        // the worker even if WebKit stalled in a print dialog or during load.
        if let Some(mut child) = self.process.take() {
            std::thread::spawn(move || {
                for _ in 0..40 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

impl Preview {
    fn start(
        edition: Arc<crate::publish::PrintDocument>,
    ) -> std::io::Result<(Self, async_channel::Receiver<u8>)> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--edition-stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().expect("piped edition input");
        let mut output = child.stdout.take().expect("piped edition status");
        let (commands, rx) = super::worker_commands();
        let (send, events) = async_channel::bounded(8);
        let preview = Self {
            edition: edition.clone(),
            process: Some(child),
            commands: Some(commands),
            embedded: None,
            life: Rc::new(()),
            loaded: false,
            printing: Cell::new(false),
        };
        std::thread::Builder::new()
            .name("edition-input".into())
            .spawn(move || {
                let bytes = edition.html().as_bytes();
                if input
                    .write_all(&(bytes.len() as u32).to_le_bytes())
                    .is_err()
                    || input.write_all(bytes).is_err()
                {
                    return;
                }
                drop(edition);
                for command in rx {
                    if input.write_all(&[command]).is_err() {
                        break;
                    }
                }
            })?;
        std::thread::Builder::new()
            .name("edition-events".into())
            .spawn(move || {
                let mut status = [0; 1];
                while output.read_exact(&mut status).is_ok() {
                    if send.send_blocking(status[0]).is_err() {
                        break;
                    }
                }
            })?;
        Ok((preview, events))
    }
    pub(crate) fn printable(&self) -> bool {
        self.loaded && !self.printing.get()
    }
    pub(crate) fn pdf(
        &self,
        settings: crate::publish::PdfSettings,
    ) -> Result<async_channel::Receiver<vault::Result<Vec<u8>>>, String> {
        if !self.printable() {
            return Err("Дождитесь готовности окна печати".into());
        }
        let edition = self.edition.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::Builder::new()
            .name("edition-pdf".into())
            .spawn(move || {
                let result = render_pdf(edition, settings, &tx).map_err(|e| format!("PDF · {e}"));
                let _ = tx.try_send(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
    pub(crate) fn print(&self) -> Result<(), String> {
        if !self.printable() {
            return Err("Дождитесь готовности окна печати".into());
        }
        if let Some((_, tx)) = &self.embedded {
            tx.try_send(Signal::Print)
                .map_err(|_| "Предпросмотр недоступен")?;
        } else {
            self.send(PRINT)?;
        }
        self.printing.set(true);
        Ok(())
    }
    pub(crate) fn focus(&self) -> Result<(), String> {
        self.send(FOCUS)
    }
    pub(crate) fn key(&self, event: &gpui::KeyDownEvent) -> bool {
        self.printable()
            && self
                .embedded
                .as_ref()
                .is_some_and(|(surface, _)| surface.key(event))
    }
    pub(crate) fn separate(&self) -> bool {
        self.embedded.is_none()
    }
    fn send(&self, command: u8) -> Result<(), String> {
        self.commands
            .as_ref()
            .ok_or("Нет отдельного окна")?
            .send(command)
            .map_err(|_| "Окно предпросмотра закрыто".to_owned())
    }
    pub(crate) fn view(&self) -> Div {
        if let Some((surface, _)) = &self.embedded {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(surface.element());
        }
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .child(if !self.loaded {
                "Открываем окно WebKit…"
            } else if self.printing.get() {
                "Открыт диалог печати…"
            } else {
                "Предпросмотр открыт в отдельном окне WebKit."
            })
    }
}

// Render the reviewed snapshot separately. The preview keeps its own print
// preferences. Never pass a vault path or the chosen destination to WebKit.
fn render_pdf(
    edition: Arc<crate::publish::PrintDocument>,
    settings: crate::publish::PdfSettings,
    tx: &async_channel::Sender<vault::Result<Vec<u8>>>,
) -> std::io::Result<Vec<u8>> {
    use std::io::Error;
    use vault::publish::PDF_LIMIT;
    let scratch = tempfile::tempdir()?;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--edition-pdf-stdio")
        .env("TMPDIR", scratch.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().expect("piped edition");
    let output = child.stdout.take().expect("piped PDF");
    let transfer = std::thread::Builder::new()
        .name("edition-pdf-stream".into())
        .spawn(move || {
            let bytes = edition.html().as_bytes();
            input.write_all(&settings.encode())?;
            input.write_all(&(bytes.len() as u32).to_le_bytes())?;
            input.write_all(bytes)?;
            drop(input);
            let mut data = Vec::new();
            output.take(PDF_LIMIT as u64 + 1).read_to_end(&mut data)?;
            if data.len() > PDF_LIMIT || !data.starts_with(b"%PDF-") {
                return Err(Error::other("WebKit не вернул допустимый PDF"));
            }
            Ok(data)
        });
    let start = std::time::Instant::now();
    while transfer.is_ok() && !tx.is_closed() && start.elapsed() < Duration::from_secs(85) {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return transfer?
                    .join()
                    .map_err(|_| Error::other("Поток PDF остановлен"))?;
            }
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(Error::other("Не удалось завершить экспорт PDF"))
}

impl Desk {
    pub(crate) fn toggle_site(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        if p.visual.take().is_some() {
            cx.notify();
            return;
        }
        let Some(edition) = p.print_document(self.appearance.language, cx) else {
            return;
        };
        p.error.clear();
        let (tx, rx) = async_channel::bounded(16);
        let surface = Surface::new(edition.html().to_owned(), tx.clone());
        let target = Rc::downgrade(&surface);
        let life = Rc::new(());
        let weak = Rc::downgrade(&life);
        p.visual = Some(Preview {
            edition,
            process: None,
            commands: None,
            embedded: Some((surface, tx)),
            life,
            loaded: false,
            printing: Cell::new(false),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                // AppKit/GTK can enter a nested loop. Release GPUI and surface
                // borrows before opening the native print dialog.
                let printed = if matches!(&event, Signal::Print) {
                    let Some(surface) = target.upgrade() else {
                        break;
                    };
                    let view = surface.print_target();
                    drop(surface);
                    Some(view.is_some_and(|view| view.print().is_ok()))
                } else {
                    None
                };
                let keep = this.update(cx, |d, cx| {
                    let Some(p) = d.publish.as_mut() else {
                        return false;
                    };
                    let Some(v) = p
                        .visual
                        .as_mut()
                        .filter(|v| weak.ptr_eq(&Rc::downgrade(&v.life)))
                    else {
                        return false;
                    };
                    match event {
                        Signal::Ready => v.loaded = true,
                        Signal::Print => {
                            v.printing.set(false);
                            if printed != Some(true) {
                                p.error = "Не удалось открыть диалог печати".into();
                            }
                        }
                        Signal::Copy(text) if v.loaded => {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text))
                        }
                        Signal::Failed | Signal::Fallback(_) => {
                            p.visual = None;
                            d.start_separate_site(cx);
                            return false;
                        }
                        _ => {}
                    }
                    cx.notify();
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
    fn start_separate_site(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        let Some(edition) = p.print_document(self.appearance.language, cx) else {
            return;
        };
        let (view, events) = match Preview::start(edition) {
            Ok(v) => v,
            Err(e) => {
                p.error = format!("Не удалось открыть WebKit · {e}");
                cx.notify();
                return;
            }
        };
        let weak = Rc::downgrade(&view.life);
        let timeout = weak.clone();
        p.visual = Some(view);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(30))
                .await;
            let _ = this.update(cx, |d, cx| {
                if let Some(p) = d.publish.as_mut()
                    && p.visual
                        .as_ref()
                        .is_some_and(|v| !v.loaded && timeout.ptr_eq(&Rc::downgrade(&v.life)))
                {
                    p.visual = None;
                    p.error = "WebKit не ответил. Доступен текстовый просмотр.".into();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                let event = events.recv().await.ok();
                let done = this.update(cx, |d, cx| {
                    let Some(p) = d.publish.as_mut() else { return true };
                    let Some(v) = p.visual.as_mut().filter(|v| weak.ptr_eq(&Rc::downgrade(&v.life))) else { return true };
                    match event {
                        Some(READY) => v.loaded = true,
                        Some(PRINT) if v.printable() && !p.busy => {
                            if p.edition.as_ref().is_some_and(|e| e.strict_line_breaks()==d.workspace.strict_line_breaks) {
                                p.error = v.print().err().unwrap_or_default();
                            } else {
                                p.error = "Обновите просмотр после изменения режима переносов".into();
                            }
                        }
                        Some(PRINT_RETURNED) => v.printing.set(false),
                        Some(PRINT_ERROR) =>{
                            v.printing.set(false);
                            p.error = "Не удалось открыть диалог печати".into();
                        }
                        Some(NO_SCREEN) => {
                            p.error = "Второй экран недоступен для предпросмотра в текущей оконной системе.".into();
                            p.visual = None;
                        }
                        None => {
                            if !v.loaded {
                                p.error = "Не удалось загрузить HTML в WebKit. Доступен текстовый просмотр.".into();
                            }
                            p.visual = None;
                        }
                        _ => return false,
                    }
                    cx.notify();
                    p.visual.is_none()
                }).unwrap_or(true);
                if done {break;}
            }
        }).detach();
    }
}
