//! Non-editable view of an already reviewed offline edition.
use super::*;

pub(crate) struct Preview {
    _life: Rc<()>,
    browser: Option<Rc<Browser>>,
    events: mpsc::Receiver<Event>,
    loaded: bool,
    error: Option<String>,
}
impl Preview {
    pub(crate) fn printable(&self) -> bool {
        self.loaded && self.browser.is_some() && self.error.is_none()
    }
    pub(crate) fn print(&self) -> Result<(), String> {
        if !self.printable() {
            return Err("Дождитесь загрузки предпросмотра".into());
        }
        self.browser
            .as_ref()
            .ok_or("Нет предпросмотра")?
            .print_preview()
            .map_err(|e| format!("Не удалось открыть печать WebView2 · {e}"))
    }
    fn poll(&mut self) -> bool {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Ready(browser) => self.browser = Some(Rc::new(browser)),
                Event::Loaded(..) => self.loaded = true,
                Event::Failed(msg) => self.error = Some(msg),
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
                "Не удалось открыть HTML · {msg}. Доступен текстовый просмотр."
            ));
        }
        if self.loaded
            && let Some(view) = self.browser.clone()
        {
            return area.child(browser_surface(view));
        }
        area.child("Открываем локальный сайт…")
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
        let Some(edition) = panel.edition.clone() else {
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
                            view.error = Some("WebView2 не ответил".into());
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
