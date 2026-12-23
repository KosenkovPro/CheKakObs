use super::*;
use std::{rc::Rc, sync::mpsc};
#[cfg(windows)]
mod native;
#[cfg(windows)]
use native::Browser;
#[cfg(not(windows))]
struct Browser;

#[derive(Clone, Copy)]
pub(super) enum Op {
    Back,
    Forward,
    Reload,
    Reader,
    Save,
    Close,
}
#[cfg_attr(not(windows), allow(dead_code))]
enum Event {
    Ready(Browser),
    Blocked,
    Loading,
    Loaded(String, String),
    Failed(String),
    Text(u64, Option<String>),
}
#[derive(Default)]
pub(super) struct Tabs {
    pub items: Vec<Page>,
    pub active: Option<usize>,
}
impl Tabs {
    pub fn leave(&mut self) {
        if let Some(i) = self.active.take()
            && let Some(p) = self.items.get(i)
        {
            p.hide()
        }
    }
}
pub(super) struct Page {
    pub url: String,
    pub title: String,
    pub message: String,
    pub text: Option<String>,
    pub loaded: bool,
    pub blocked: usize,
    generation: u64,
    browser: Option<Rc<Browser>>,
    events: mpsc::Receiver<Event>,
    #[cfg(windows)]
    tx: mpsc::Sender<Event>,
    life: Rc<()>,
}
impl Page {
    #[cfg(all(test, windows))]
    pub fn visible(&self) -> bool {
        self.browser.as_ref().is_some_and(|b| b.visible())
    }
    fn hide(&self) {
        #[cfg(windows)]
        if let Some(view) = &self.browser {
            view.place(None)
        }
    }
    fn poll(&mut self) -> bool {
        let mut dirty = false;
        while let Ok(event) = self.events.try_recv() {
            dirty = true;
            match event {
                Event::Ready(browser) => self.browser = Some(Rc::new(browser)),
                Event::Blocked => self.blocked += 1,
                Event::Loading => {
                    self.blocked = 0;
                    self.loaded = false;
                    self.generation = self.generation.wrapping_add(1);
                    self.text = None;
                    self.message = "Загрузка…".into();
                }
                Event::Loaded(url, title) => {
                    self.loaded = true;
                    self.url = url;
                    self.title = title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(100)
                        .collect();
                    self.message.clear()
                }
                Event::Failed(s) => {
                    self.loaded = false;
                    self.message = s;
                    self.text = None;
                }
                Event::Text(g, text) if g == self.generation && self.loaded => {
                    self.text = text;
                    self.message = if self.text.is_none() {
                        "Нет текста для чтения".into()
                    } else {
                        String::new()
                    };
                }
                _ => {}
            }
        }
        dirty
    }
}
impl Desk {
    pub(super) fn open_web(&mut self, raw: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.web {
            self.status = "Веб-просмотр выключен".into();
            cx.notify();
            return;
        }
        let url = match vault::web::address(raw) {
            Ok(s) => s,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };
        if !self.sync(w, cx) {
            return;
        }
        let (tx, events) = mpsc::channel();
        let life = Rc::new(());
        #[cfg(windows)]
        let result = self.v.web_profile().and_then(|path| {
            native::start(w, &path, url.clone(), tx.clone(), &life)
                .map_err(|e| format!("WebView2 · {e}"))
        });
        #[cfg(not(windows))]
        let result: Result<(), String> = Err("Веб-просмотр пока доступен только на Windows".into());
        if let Err(e) = result {
            self.status = e;
            cx.notify();
            return;
        }
        let weak = Rc::downgrade(&life);
        let id = self.web.items.len();
        self.web.items.push(Page {
            title: String::new(),
            url,
            message: "Открытие…".into(),
            loaded: false,
            blocked: 0,
            text: None,
            generation: 0,
            browser: None,
            events,
            #[cfg(windows)]
            tx,
            life,
        });
        self.select_web(id, w, cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                let Some(life) = weak.upgrade() else { break };
                if this
                    .update(cx, |s, cx| {
                        if let Some(p) = s.web.items.iter_mut().find(|p| Rc::ptr_eq(&life, &p.life))
                            && p.poll()
                        {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }
    pub(super) fn select_web(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if i >= self.web.items.len() || !self.sync(w, cx) {
            return;
        }
        self.web.leave();
        self.leave_board();
        self.leave_base();
        self.leave_graph();
        self.web.active = Some(i);
        self.view_focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn web_op(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.web.active else { return };
        let p = &mut self.web.items[i];
        match op {
            Op::Close => {
                let url = p.url.clone();
                self.remember_closed(reopen::Closed::Web(url));
                self.web.leave();
                self.web.items.remove(i);
                if self.web.items.is_empty() {
                    self.focus_document(w, cx)
                } else {
                    self.select_web(i.min(self.web.items.len() - 1), w, cx)
                }
            }
            Op::Reader if p.text.is_some() => {
                p.text = None;
                p.message.clear()
            }
            Op::Save => {
                if let Some(text) = &p.text {
                    match Arc::make_mut(&mut self.v).save_page(&p.url, &p.title, text) {
                        Ok(path) => self.open(path, w, cx),
                        Err(e) => p.message = e,
                    }
                }
            }
            #[cfg(windows)]
            _ => {
                if let Some(view) = &p.browser {
                    if matches!(op, Op::Reader) && !p.loaded {
                        return;
                    }
                    if let Err(e) = view.run(op, p.tx.clone(), p.generation) {
                        p.message = e.to_string()
                    }
                }
            }
            #[cfg(not(windows))]
            _ => {}
        }
        cx.notify()
    }
    pub(super) fn web_view(&self, i: usize, cx: &Context<Self>) -> Div {
        let p = &self.web.items[i];
        let mut bar = div().flex().items_center().gap_1().px_2().bg(self.panel());
        let button = |id, label: &str, op| self.btn(id, label.to_owned(), Cmd::WebOp(op), cx);
        bar = bar
            .child(button(140001, "←", Op::Back))
            .child(button(140002, "→", Op::Forward))
            .child(button(140003, "↻", Op::Reload))
            .child(
                div()
                    .id("web-url")
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .cursor_pointer()
                    .child(p.url.clone())
                    .on_click(cx.listener(|s, _, w, cx| s.action(Cmd::Web, w, cx))),
            )
            .child(button(
                140004,
                if p.text.is_some() {
                    "Страница"
                } else {
                    "Чтение"
                },
                Op::Reader,
            ));
        if self.workspace.bookmarks_enabled && p.loaded {
            let button = self.tool(140007, Icon::Bookmark, Cmd::Bookmark, cx);
            #[cfg(all(test, windows))]
            let button = div().relative().flex_none().child(button).child(
                canvas(
                    |_, _, _| (),
                    |bounds, _, _, _| {
                        crate::smoke::WEB_MARK.with(|p| p.set(Some(bounds.center())));
                    },
                )
                .absolute()
                .inset_0(),
            );
            bar = bar.child(button);
        }
        if p.text.is_some() {
            bar = bar.child(button(140005, "Сохранить копию", Op::Save))
        }
        if p.blocked > 0 {
            bar = bar.child(
                div()
                    .text_xs()
                    .child(format!("Блокировано · {}", p.blocked)),
            )
        }
        bar = bar.child(button(140006, "×", Op::Close));
        let mut area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(bar);
        if !p.message.is_empty() {
            area = area.child(div().px_4().py_2().child(p.message.clone()))
        }
        let hidden = self.mark_edit.is_some()
            || self.picker.is_some()
            || self.manager.is_some()
            || self.zoom.is_some();
        if hidden || p.text.is_some() {
            p.hide()
        }
        if let Some(text) = &p.text {
            area = area.child(
                div()
                    .id(("web-text", i))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .text_size(px(18.))
                    .line_height(px(29.))
                    .child(div().text_2xl().mb_4().child(p.title.clone()))
                    .child(text.clone()),
            )
        }
        #[cfg(windows)]
        if !hidden
            && p.text.is_none()
            && let Some(view) = p.browser.clone()
        {
            area = area.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let scale = |v: Pixels| (f32::from(v) * w.scale_factor()).round() as i32;
                        view.place(
                            (bounds.size.width > px(0.) && bounds.size.height > px(0.)).then(
                                || {
                                    [
                                        scale(bounds.left()),
                                        scale(bounds.top()),
                                        scale(bounds.right()),
                                        scale(bounds.bottom()),
                                    ]
                                },
                            ),
                        )
                    },
                )
                .flex_1()
                .min_h_0()
                .w_full(),
            )
        }
        area
    }
}
