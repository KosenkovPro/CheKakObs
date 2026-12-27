//! WebKit runs in a separate process so GTK/AppKit can own its main loop.
use super::site_worker::{FOCUS, NO_SCREEN, PRINT, PRINT_ERROR, PRINT_RETURNED, READY};
use super::*;
use std::{
    cell::Cell,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    time::Duration,
};

pub(crate) struct Preview {
    process: Option<Child>,
    commands: mpsc::Sender<u8>,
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
        edition: Arc<vault::publish::Edition>,
    ) -> std::io::Result<(Self, async_channel::Receiver<u8>)> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--edition-stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().expect("piped edition input");
        let mut output = child.stdout.take().expect("piped edition status");
        let (commands, rx) = mpsc::channel::<u8>();
        let (send, events) = async_channel::bounded(8);
        let preview = Self {
            process: Some(child),
            commands,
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
    pub(crate) fn print(&self) -> Result<(), String> {
        if !self.printable() {
            return Err("Дождитесь готовности окна печати".into());
        }
        self.commands
            .send(PRINT)
            .map_err(|_| "Окно предпросмотра закрыто".to_owned())?;
        self.printing.set(true);
        Ok(())
    }
    pub(crate) fn focus(&self) -> Result<(), String> {
        self.commands
            .send(FOCUS)
            .map_err(|_| "Окно предпросмотра закрыто".to_owned())
    }
    pub(crate) fn view(&self) -> Div {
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

impl Desk {
    pub(crate) fn toggle_site(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        if p.visual.take().is_some() {
            cx.notify();
            return;
        }
        let Some(edition) = p.edition.clone() else {
            return;
        };
        p.error.clear();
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
