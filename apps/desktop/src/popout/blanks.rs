use super::*;

pub(super) struct Start {
    pub(super) input: Entity<InputState>,
    pub(super) active: Option<usize>,
    hits: Vec<vault::quick::Hit>,
    selected: usize,
    token: Arc<()>,
    pending: bool,
    error: Option<String>,
}
impl Start {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Popout>) -> Self {
        let input =
            cx.new(|cx| InputState::new(w, cx).placeholder("Название или псевдоним заметки"));
        cx.subscribe(
            &input,
            |s, _, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && s.blank.active.is_some()
                {
                    s.search(cx);
                }
            },
        )
        .detach();
        Self {
            input,
            active: None,
            hits: vec![],
            selected: 0,
            token: Arc::new(()),
            pending: false,
            error: None,
        }
    }
}
impl Desk {
    pub(crate) fn has_window(&self, h: AnyWindowHandle) -> bool {
        self.popouts
            .iter()
            .any(|other| other.window_id() == h.window_id())
    }
    pub(super) fn forget_window(&mut self, h: AnyWindowHandle) {
        self.window_rows.remove(&h.window_id());
        self.popouts
            .retain(|other| other.window_id() != h.window_id());
        self.window_blanks.remove(&h.window_id());
    }
    pub(crate) fn take_blank(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.forget_blank_rank(i);
        self.empty_tabs.remove(i);
        self.empty_slots.remove(i);
        if self
            .split
            .as_ref()
            .is_some_and(|p| p.state.current.is_empty())
        {
            self.settle_groups(w, cx);
            return;
        }
        self.status = self
            .tabs
            .get(self.active)
            .map(|t| t.n.path.clone())
            .unwrap_or_default();
        self.focus_document(w, cx);
        cx.notify();
    }
    pub(crate) fn send_blank(
        &mut self,
        h: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.empty_index() else { return };
        if !self.has_window(h)
            || self
                .window_tab(h)
                .is_some_and(|t| t.e.read(cx).is_composing())
            || h.update(cx, |_, other, _| other.activate_window()).is_err()
        {
            return;
        }
        self.take_blank(i, w, cx);
        let blanks = self.window_blanks.entry(h.window_id()).or_default();
        blanks.fill(false);
        blanks.push(true);
    }
}

impl Popout {
    fn search(&mut self, cx: &mut Context<Self>) {
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        let index = d.quick_index.clone();
        let v = d.v.clone();
        let recent = d.recent_documents.clone();
        let excluded = vault::Exclusions::parse(&d.workspace.search.excluded).unwrap_or_default();
        let query = self.blank.input.read(cx).value().to_string();
        self.blank.token = Arc::new(());
        #[cfg(test)]
        {
            smoke::WINDOW_SEARCH.with_borrow_mut(|q| *q = Some(self.blank.input.clone()));
            smoke::WINDOW_FIRST.with_borrow_mut(|p| *p = None);
        }
        self.blank.pending = true;
        self.blank.error = None;
        self.blank.selected = 0;
        self.blank.hits.clear();
        let token = Arc::downgrade(&self.blank.token);
        cx.spawn(async move |this, cx| {
            let task = token.clone();
            let hits = cx
                .background_executor()
                .spawn(async move {
                    index.find_notes(
                        &v,
                        &vault::quick::Request {
                            query: &query,
                            recent: &recent,
                            excluded: &excluded,
                            canvas: false,
                            bases: false,
                            offset: 0,
                            limit: 100,
                        },
                        || task.strong_count() == 0,
                    )
                })
                .await;
            if token.upgrade().is_some() {
                let _ = this.update(cx, |s, cx| {
                    s.blank.pending = false;
                    #[cfg(test)]
                    smoke::WINDOW_FIRST
                        .with_borrow_mut(|p| *p = hits.first().map(|h| h.path.clone()));
                    s.blank.hits = hits;
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn blank_focus(
        &mut self,
        active: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank.active == active {
            return;
        }
        self.blank.active = active;
        self.blank.token = Arc::new(());
        self.blank.hits.clear();
        if active.is_some() {
            self.blank.input.update(cx, |q, cx| {
                q.set_value("", w, cx);
                q.focus(w, cx);
            });
            self.search(cx);
        }
    }

    pub(super) fn pick_blank(
        &mut self,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let _ = self.desk.update(cx, |d, cx| {
            if !d.has_window(h) || d.window_tab(h).is_some_and(|t| t.e.read(cx).is_composing()) {
                return;
            }
            let tabs = d.window_blanks.entry(h.window_id()).or_default();
            if index.is_some_and(|i| i >= tabs.len()) {
                return;
            }
            tabs.fill(false);
            if let Some(i) = index {
                tabs[i] = true
            } else {
                tabs.push(true)
            }
            cx.notify();
        });
    }

    pub(super) fn close_blank(&mut self, send_back: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let owner = self.owner;
        let desk = self.desk.clone();
        let _ = self.desk.update(cx, |d, cx| {
            let Some(tabs) = d.window_blanks.get_mut(&h.window_id()) else {
                return;
            };
            let Some(i) = tabs.iter().position(|&b| b) else {
                return;
            };
            if let Some(row) = d.window_rows.get_mut(&h.window_id()) {
                row.slots.remove(i);
            }
            tabs.remove(i);
            self.blank.active = None;
            if !tabs.is_empty() {
                let next = i.min(tabs.len() - 1);
                tabs[next] = true;
            } else {
                d.window_blanks.remove(&h.window_id());
                self.resume_editor = true;
            }
            if send_back {
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |_, main, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            s.action(Cmd::NewTab, main, cx);
                            main.activate_window();
                        });
                    });
                });
            }
            cx.notify();
        });
    }

    pub(super) fn open_from_blank(&self, path: Option<String>, w: &Window, cx: &mut Context<Self>) {
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let desk = self.desk.clone();
        let owner = self.owner;
        let weak = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    let Some(i) = d
                        .window_blanks
                        .get(&h.window_id())
                        .and_then(|tabs| tabs.iter().position(|&b| b))
                    else {
                        return;
                    };
                    if !d.has_window(h)
                        || d.review.is_some()
                        || d.move_progress.is_some()
                        || !d.sync(main, cx)
                    {
                        return;
                    }
                    let result = match path {
                        Some(path) => Ok(path),
                        None => Arc::make_mut(&mut d.v)
                            .untitled()
                            .inspect(|_| d.refresh(cx)),
                    };
                    let error = match result {
                        Ok(path) => {
                            let already = d.window_tabs(h).iter().any(|t| t.n.path == path);
                            d.send_tree_notes(&[path.clone()].into(), &path, h, main, cx);
                            if d.window_tab(h).is_some_and(|t| t.n.path == path)
                                && let Some(tabs) = d.window_blanks.get_mut(&h.window_id())
                                && !tabs[i]
                            {
                                if !already {
                                    tabs.remove(i);
                                    if let Some(at) = d
                                        .window_rows
                                        .get_mut(&h.window_id())
                                        .and_then(|r| r.slots.replace_with_note(i))
                                    {
                                        let id = d.window_tab(h).unwrap().e.entity_id();
                                        let before =
                                            d.window_tabs(h).get(at).map(|t| t.e.entity_id());
                                        d.reorder_window(h, id, before, cx);
                                    }
                                }
                                cx.notify();
                                return;
                            }
                            format!("Не удалось открыть «{path}». {}", d.status)
                        }
                        Err(e) => e,
                    };
                    let _ = weak.update(cx, |s, cx| {
                        s.blank.error = Some(error);
                        cx.notify();
                    });
                });
            });
        });
    }

    pub(super) fn blank_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.blank.input.read(cx).is_composing() {
            return true;
        }
        let n = self.blank.hits.len();
        match e.keystroke.key.as_str() {
            "enter" => {
                if !e.is_held
                    && let Some(hit) = self.blank.hits.get(self.blank.selected)
                {
                    self.open_from_blank(Some(hit.path.clone()), w, cx);
                }
            }
            "escape" => self.close_blank(false, w, cx),
            "up" if n > 0 => self.blank.selected = (self.blank.selected + n - 1) % n,
            "down" if n > 0 => self.blank.selected = (self.blank.selected + 1) % n,
            _ => return false,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
        true
    }

    pub(super) fn start_page(&self, d: &Desk, cx: &Context<Self>) -> Div {
        let hover = d.selected();
        let accent = d.accent();
        let start = self.blank.selected.saturating_sub(6);
        let message = if let Some(error) = &self.blank.error {
            error.as_str()
        } else if self.blank.pending {
            "Поиск…"
        } else if self.blank.hits.is_empty() {
            "Заметки не найдены"
        } else {
            "Быстрый переход"
        };
        div().flex_1().min_h_0().flex().justify_center().child(
            div()
                .id("window-start")
                .w_full()
                .max_w(px(540.))
                .p_6()
                .overflow_y_scroll()
                .child(div().text_xl().py_3().child(stack::EMPTY_TITLE))
                .child(
                    div()
                        .id("new-note")
                        .py_2()
                        .px_3()
                        .rounded_md()
                        .cursor_pointer()
                        .text_color(accent)
                        .hover(move |d| d.bg(hover))
                        .child("+ Новая заметка")
                        .on_click(cx.listener(|s, _, w, cx| s.open_from_blank(None, w, cx))),
                )
                .child(div().py_2().child(Input::new(&self.blank.input)))
                .child(
                    div()
                        .text_xs()
                        .py_2()
                        .text_color(accent)
                        .child(message.to_owned()),
                )
                .children(self.blank.hits.iter().enumerate().skip(start).take(12).map(
                    |(i, hit)| {
                        let path = hit.path.clone();
                        let text = match &hit.alias {
                            Some(a) => format!("{a}   ·   {path}"),
                            None => path.trim_end_matches(".md").replace('/', "  /  "),
                        };
                        div()
                            .id(("window-hit", i))
                            .px_3()
                            .py_2()
                            .truncate()
                            .cursor_pointer()
                            .rounded_md()
                            .when(i == self.blank.selected, |d| d.bg(hover))
                            .hover(move |d| d.bg(hover))
                            .child(text)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.open_from_blank(Some(path.clone()), w, cx)
                            }))
                    },
                )),
        )
    }
}
