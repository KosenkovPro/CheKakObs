//! Non-editable view of an already reviewed offline edition.
use super::*;

pub(crate) struct Preview {
    lang: vault::UiLanguage,
    _life: Rc<()>,
    browser: Option<Rc<Browser>>,
    events: mpsc::Receiver<Event>,
    loaded: bool,
    error: Option<String>,
}
impl Preview {
    pub(crate) fn separate(&self) -> bool {
        false
    }
    pub(crate) fn printable(&self) -> bool {
        self.loaded && self.browser.is_some() && self.error.is_none()
    }
    pub(crate) fn pdf(
        &self,
        settings: crate::publish::PdfSettings,
    ) -> Result<async_channel::Receiver<vault::Result<Vec<u8>>>, String> {
        if !self.printable() {
            return Err(self
                .lang
                .text(
                    "Дождитесь загрузки предпросмотра",
                    "Wait for the preview to load",
                )
                .into());
        }
        let (tx, rx) = async_channel::bounded(1);
        self.browser
            .as_ref()
            .ok_or(self.lang.text("Нет предпросмотра", "Preview unavailable"))?
            .pdf_stream(tx, settings)
            .map_err(|e| {
                format!(
                    "{} · {e}",
                    self.lang
                        .text("Не удалось создать PDF", "Could not create PDF")
                )
            })?;
        Ok(rx)
    }
    pub(crate) fn print(&self) -> Result<(), String> {
        if !self.printable() {
            return Err(self
                .lang
                .text(
                    "Дождитесь загрузки предпросмотра",
                    "Wait for the preview to load",
                )
                .into());
        }
        self.browser
            .as_ref()
            .ok_or(self.lang.text("Нет предпросмотра", "Preview unavailable"))?
            .print_preview()
            .map_err(|e| {
                format!(
                    "{} · {e}",
                    self.lang.text(
                        "Не удалось открыть печать WebView2",
                        "Could not open WebView2 printing"
                    )
                )
            })
    }
    fn poll(&mut self) -> bool {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Ready(browser) => self.browser = Some(Rc::new(browser)),
                Event::Loaded(..) => self.loaded = true,
                Event::Failed(msg) | Event::EngineFailed(msg) => self.error = Some(msg),
                _ => {}
            }
        }
        self.error.is_some() || (self.loaded && self.browser.is_some())
    }
    pub(crate) fn view(&self) -> Div {
        let area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden();
        if let Some(msg) = &self.error {
            return area.child(format!(
                "{} · {msg}. {}",
                self.lang
                    .text("Не удалось открыть HTML", "HTML preview failed"),
                self.lang
                    .text("Доступен текстовый просмотр.", "Text preview is available.")
            ));
        }
        if self.loaded
            && let Some(view) = self.browser.clone()
        {
            return area.child(browser_surface(view));
        }
        area.child(
            self.lang
                .text("Открываем локальный сайт…", "Opening local preview…"),
        )
    }
}
impl Desk {
    pub(crate) fn toggle_site(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.publish.as_mut() else {
            return;
        };
        if panel.visual.take().is_some() {
            cx.notify();
            return;
        }
        let Some(edition) = panel.print_document(self.appearance.language, cx) else {
            return;
        };
        let life = Rc::new(());
        let weak = Rc::downgrade(&life);
        let (tx, events) = mpsc::channel();
        panel.error.clear();
        if let Err(message) = self.v.web_profile().and_then(|path| {
            native::start(
                w,
                &path,
                String::new(),
                tx,
                &life,
                native::Source::Site(edition),
            )
            .map_err(|e| format!("WebView2 · {e}"))
        }) {
            panel.error = message;
            cx.notify();
            return;
        }
        panel.visual = Some(Preview {
            lang: self.appearance.language,
            _life: life,
            browser: None,
            events,
            loaded: false,
            error: None,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            for n in 0..400 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                if weak.strong_count() == 0 {
                    break;
                }
                let done = this
                    .update(cx, |d, cx| {
                        let Some(view) = d.publish.as_mut().and_then(|p| p.visual.as_mut()) else {
                            return true;
                        };
                        if !weak.ptr_eq(&Rc::downgrade(&view._life)) {
                            return true;
                        }
                        if view.poll() {
                            cx.notify();
                            return true;
                        }
                        if n == 399 {
                            view.error = Some(
                                view.lang
                                    .text("WebView2 не ответил", "WebView2 did not respond")
                                    .into(),
                            );
                            cx.notify();
                        }
                        false
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
    }
}
