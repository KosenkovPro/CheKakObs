use super::*;
use vault::{ComposeRequest, Composition, PlacementMode};

impl Desk {
    pub(super) fn begin_composition(
        &mut self,
        extract: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(&Cmd::Compose(extract)) || !self.sync(w, cx) {
            return;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        if t.conflict.is_some() || t.popout.is_some() {
            self.status = "Проверьте конфликт и верните вкладку в основное окно".into();
            return;
        }
        let selection = if extract {
            let e = t.e.read(cx);
            let range = e.selected_range();
            if e.selections().len() != 1 || range.is_empty() {
                self.status = "Выделите один фрагмент заметки".into();
                return;
            }
            Some(range)
        } else {
            None
        };
        let req = ComposeRequest {
            from: t.n.path.clone(),
            rev: t.n.rev.clone(),
            to: String::new(),
            selection,
            mode: PlacementMode::Append,
            replacement: self.workspace.extract_replacement,
            template: self.workspace.journal.composer_template.clone(),
        };
        self.start_picker(picker::Mode::Compose(req), w, cx);
    }
    pub(super) fn prepare_composition(
        &mut self,
        mut path: String,
        mode: PlacementMode,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let picker::Mode::Compose(request) = &p.mode else {
            return;
        };
        if p.input.read(cx).is_composing() {
            return;
        }
        if path.is_empty() || path.ends_with('/') {
            p.error = "Введите имя заметки".into();
            cx.notify();
            return;
        }
        if !path.to_ascii_lowercase().ends_with(".md") {
            path.push_str(".md")
        }
        let mut req = request.clone();
        req.mode = mode;
        req.to = path.strip_prefix("./").unwrap_or(&path).into();
        p.pending = true;
        p.rows.clear();
        p.error.clear();
        p.review = None;
        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        p.cancel = Arc::default();
        let token = p.cancel.clone();
        cx.notify();
        let v = self.v.clone();
        let format = self.workspace.links;
        let task = cx
            .background_executor()
            .spawn(async move { v.plan_composition_with(req, format) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.picker
                    && Arc::ptr_eq(&token, &p.cancel)
                {
                    p.pending = false;
                    match result {
                        Ok(plan) => p.review = Some(plan),
                        Err(e) => p.error = e,
                    }
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(super) fn composition_review(
        &self,
        plan: &Composition,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let req = plan.request();
        let target = match req.mode {
            PlacementMode::New => "Новая заметка",
            PlacementMode::Append => "В конец",
            PlacementMode::Prepend => "В начало",
        };
        let effect = if req.selection.is_none() {
            "Исходная заметка переместится в корзину"
        } else {
            match req.replacement {
                vault::Replacement::Link => "На месте выделения останется ссылка",
                vault::Replacement::Embed => "На месте выделения останется встраивание",
                vault::Replacement::Empty => "Выделенный фрагмент будет удалён из источника",
            }
        };
        let mut rows = div()
            .id("compose-changes")
            .overflow_y_scroll()
            .max_h(px(205.))
            .p_2()
            .bg(self.selected())
            .rounded_md()
            .child(format!("Файлов · {}", plan.files().count()));
        for path in plan.files() {
            rows = rows.child(div().child(path.to_owned()))
        }
        for detail in plan.details() {
            rows = rows.child(div().text_sm().child(detail.clone()))
        }
        rows = rows
            .child(
                div()
                    .mt_2()
                    .text_color(self.accent())
                    .child("Начало результата"),
            )
            .child(plan.preview().chars().take(500).collect::<String>());
        div()
            .id("compose-review")
            .flex()
            .flex_col()
            .min_h_0()
            .gap_2()
            .child(format!("{target} · {}", req.to))
            .child(effect)
            .child(rows)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("compose-commit")
                            .cursor_pointer()
                            .bg(rgb(0x7253b3))
                            .text_color(rgb(0xffffff))
                            .rounded_md()
                            .py_2()
                            .px_3()
                            .child(if req.selection.is_none() {
                                "Объединить"
                            } else {
                                "Извлечь"
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.confirm_composition(w, cx))),
                    )
                    .child(
                        div()
                            .id("compose-cancel")
                            .cursor_pointer()
                            .py_2()
                            .px_3()
                            .child("Отмена")
                            .on_click(cx.listener(|s, _, w, cx| s.dismiss_picker(w, cx))),
                    ),
            )
    }
    fn ready_to_compose(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.workspace.composer || !self.sync(w, cx) {
            return false;
        }
        if self
            .tabs
            .iter()
            .any(|t| t.popout.is_some() || t.conflict.is_some())
        {
            self.status = "Закройте вынесенные редакторы и разрешите конфликты".into();
            cx.notify();
            return false;
        }
        true
    }
    pub(super) fn confirm_composition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_to_compose(w, cx) {
            return;
        }
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.input.read(cx).is_composing() {
            return;
        }
        let Some(plan) = p.review.take() else { return };
        let req = plan.request().clone();
        if !self.tabs.get(self.active).is_some_and(|t| {
            t.n.path == req.from
                && t.n.rev == req.rev
                && req
                    .selection
                    .as_ref()
                    .is_none_or(|r| t.e.read(cx).selected_range() == *r)
        }) {
            p.error = "Источник или выделение изменились. Повторите команду".into();
            cx.notify();
            return;
        }
        let query = p.input.read(cx).value().to_string();
        match Arc::make_mut(&mut self.v).apply_composition(plan) {
            Ok(()) => {
                self.dismiss_picker(w, cx);
                self.composed(req, false, w, cx);
            }
            Err(e) => {
                // Keep the search text but require a new preview. Interrupted
                // operations must be recovered before another attempt.
                if self.v.pending_composition() == Ok(false) && self.v.pending_rename() == Ok(false)
                {
                    self.filter_picker(query, 0, cx);
                    if let Some(p) = &mut self.picker {
                        p.error = format!("{e}. Выберите назначение ещё раз для новой проверки.");
                    }
                } else {
                    self.dismiss_picker(w, cx);
                }
                self.status = e;
            }
        }
        cx.notify()
    }
    pub(super) fn undo_composition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_to_compose(w, cx) {
            return;
        }
        match Arc::make_mut(&mut self.v).undo_composition() {
            Ok(req) => self.composed(req, true, w, cx),
            Err(e) => self.status = e,
        }
        cx.notify()
    }
    fn composed(
        &mut self,
        req: ComposeRequest,
        undo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (old, new) = if undo {
            (&req.to, &req.from)
        } else {
            (&req.from, &req.to)
        };
        let warning = if !self.v.contains_note(old) {
            self.moved(old, new, w, cx)
        } else {
            self.reload_after_move(&[], w, cx);
            String::new()
        };
        self.open(new.clone(), w, cx);
        self.sync_mirror(w, cx);
        self.tags = None;
        self.status = if undo {
            "Компоновка отменена".into()
        } else {
            format!("{new} · Отмена через палитру команд")
        };
        self.status.push_str(&warning);
    }
}
