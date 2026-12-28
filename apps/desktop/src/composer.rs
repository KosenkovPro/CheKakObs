use super::*;
mod changes;
mod mcp;
pub(super) use changes::Changes;
pub(super) use mcp::versions;
const LIMIT: usize = 32;

use vault::{ComposeRequest, Composition, PlacementMode};

impl Desk {
    pub(super) fn begin_composition(
        &mut self,
        extract: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(&Cmd::Compose(extract)) {
            return;
        }
        if let Some(t) = self.tabs.get(self.active) {
            self.compose_editor(t.e.entity_id(), extract, w, cx);
        }
    }

    pub(super) fn compose_editor(
        &mut self,
        editor: EntityId,
        extract: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.composer
            || self.move_progress.is_some()
            || self.review.is_some()
            || self.picker.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.file_host.is_some()
            || !self.sync(w, cx)
        {
            return;
        }
        let Some(t) = self.tabs.iter().find(|t| t.e.entity_id() == editor) else {
            return;
        };
        if t.conflict.is_some() || t.opening {
            self.status = "Дождитесь открытия окна и разрешите конфликт".into();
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
        if let Some(p) = &mut self.picker {
            p.composition_editor = Some(editor);
        }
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
        self.plan_candidate(req, cx);
    }
    fn plan_candidate(&mut self, req: ComposeRequest, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        p.composition_generation += 1;
        p.composition_diff = None;
        p.composition_changes = None;
        p.pending = true;
        p.rows.clear();
        p.error.clear();
        p.review = None;
        p.composition_page = 0;
        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        p.cancel = Arc::default();
        let token = p.cancel.clone();
        cx.notify();
        let v = self.v.clone();
        let format = self.workspace.links;
        let cancel = token.clone();
        let task = cx.background_executor().spawn(async move {
            v.plan_composition_until(req, format, || {
                cancel.load(std::sync::atomic::Ordering::Relaxed)
            })
        });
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
        p: &picker::Picker,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let version = p.cancel.clone();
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
        let warnings = plan.warnings().len();
        let body = if let Some(changes) = &p.composition_changes {
            self.compose_changes(plan, p, changes, cx)
        } else if let Some((index, part)) = p.composition_diff {
            self.compose_versions(plan, p, index, part, cx)
        } else {
            self.compose_summary(plan, p, cx)
        };
        div()
            .id("compose-review")
            .flex()
            .flex_col()
            .min_h_0()
            .gap_2()
            .child(format!("{target} · {}", req.to))
            .child(effect)
            .when(warnings > 0, |view| {
                view.child(div().text_sm().text_color(self.accent()).child(format!(
                    "Canvas и Bases не изменятся. Предупреждения в начале списка ({warnings})"
                )))
            })
            .child(self.compose_options(req, p, cx))
            .child(body)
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
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.picker
                                    .as_ref()
                                    .is_some_and(|p| Arc::ptr_eq(&version, &p.cancel))
                                {
                                    s.confirm_composition(w, cx)
                                }
                            })),
                    )
                    .child(self.compose_action(
                        "compose-back",
                        "К списку".into(),
                        p,
                        ReviewAction::Back,
                        cx,
                    ))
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
        if self.wait_for_recovery(cx)
            || self.move_progress.is_some()
            || self.review.is_some()
            || !self.workspace.composer
            || !self.sync(w, cx)
        {
            return false;
        }
        if self.tabs.iter().any(|t| t.opening || t.conflict.is_some()) {
            self.status = "Дождитесь открытия окон и разрешите конфликты".into();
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
        if plan.link_format() != self.workspace.links {
            p.error = "Изменился формат ссылок. Повторите выбор".into();
            cx.notify();
            return;
        }
        if !self.tabs.iter().any(|t| {
            p.composition_editor == Some(t.e.entity_id())
                && t.n.path == req.from
                && t.n.rev == req.rev
                && req.selection.as_ref().is_none_or(|r| {
                    t.e.read(cx).selections().len() == 1 && t.e.read(cx).selected_range() == *r
                })
        }) {
            p.error = "Источник или выделение изменились. Повторите команду".into();
            cx.notify();
            return;
        }
        let query = p.input.read(cx).value().to_string();
        let dialog = self.picker.take();
        self.write_vault(
            "Повторная проверка ссылок и сохранение заметок…".into(),
            move |v| {
                // Journal probes can read the entire previous transaction.
                // Keep those reads off the window thread as well.
                match v.apply_composition(plan) {
                    Ok(()) => Ok(req),
                    Err(e) => Err((
                        e,
                        v.pending_composition() == Ok(false) && v.pending_rename() == Ok(false),
                    )),
                }
            },
            move |s, result, w, cx| {
                if let Some(receipt) = &mut s.composition_write
                    && receipt.pending()
                {
                    receipt.finish(result.as_ref().map(|_| None).map_err(|(e, _)| e.clone()));
                }
                match result {
                    Ok(req) => s.composed(req, false, w, cx),
                    Err((e, true)) => {
                        s.picker = dialog;
                        s.filter_picker(query, 0, cx);
                        if let Some(p) = &mut s.picker {
                            p.error =
                                format!("{e}. Выберите назначение ещё раз для новой проверки.");
                            p.input.update(cx, |q, cx| q.focus(w, cx));
                        }
                        s.status = e;
                    }
                    Err((e, false)) => {
                        s.status = e;
                        s.refresh(cx);
                        s.focus_document(w, cx);
                    }
                }
            },
            w,
            cx,
        )
    }
    pub(super) fn undo_composition(
        &mut self,
        expected: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ready_to_compose(w, cx) {
            return;
        }
        self.write_vault(
            "Восстановление заметок и ссылок…".into(),
            move |v| v.undo_composition_checked(expected.as_deref()),
            |s, result, w, cx| {
                if let Some(receipt) = &mut s.undo_write
                    && receipt.pending()
                {
                    receipt.finish(result.as_ref().map(|_| None).map_err(Clone::clone));
                }
                match result {
                    Ok(req) => s.composed(req, true, w, cx),
                    Err(e) => {
                        s.status = e;
                        s.refresh(cx);
                        s.focus_document(w, cx);
                    }
                }
            },
            w,
            cx,
        )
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
        self.close_tags();
        self.status = if undo {
            "Компоновка отменена".into()
        } else {
            format!("{new} · Отмена через палитру команд")
        };
        self.status.push_str(&warning);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ReviewAction {
    Back,
    Summary,
    Open(usize),
    Region(usize, usize, usize),
    Part(usize, usize),
    Placement(PlacementMode),
    Replace(vault::Replacement),
    Template(bool),
}
pub(crate) const PART: usize = 2048;
fn excerpt(text: Option<&str>, page: usize) -> String {
    let Some(text) = text else {
        return "Файла нет".into();
    };
    if text.is_empty() {
        return "Пустая заметка".into();
    }
    let boundary = |pos: usize| {
        let mut i = pos.min(text.len());
        while !text.is_char_boundary(i) {
            i -= 1
        }
        i
    };
    let start = boundary(page * PART);
    if start == text.len() {
        return "Конец текста".into();
    }
    text[start..boundary((page + 1) * PART)].to_owned()
}
impl Desk {
    fn compose_action(
        &self,
        id: impl Into<ElementId>,
        label: String,
        p: &picker::Picker,
        action: ReviewAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let version = p.cancel.clone();
        div()
            .id(id)
            .text_sm()
            .text_color(self.accent())
            .cursor_pointer()
            .py_1()
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| {
                let Some(p) = s.picker.as_mut() else { return };
                if !Arc::ptr_eq(&version, &p.cancel) {
                    return;
                }
                let Some(plan) = &p.review else { return };
                match action {
                    ReviewAction::Back => return s.back_to_destinations(cx),
                    ReviewAction::Summary => {
                        p.composition_diff = None;
                        p.composition_changes = None;
                    }
                    ReviewAction::Part(index, page) => {
                        p.composition_changes = None;
                        p.composition_diff = Some((index, page));
                    }
                    ReviewAction::Open(index) => {
                        let _ = s.show_composition_change(index, 0, 0, cx);
                        return;
                    }
                    ReviewAction::Region(file, index, page) => {
                        let _ = s.show_composition_change(file, index, page, cx);
                        return;
                    }
                    choice => {
                        let mut req = plan.request().clone();
                        let picker::Mode::Compose(original) = &p.mode else {
                            return;
                        };
                        match choice {
                            ReviewAction::Placement(mode) => req.mode = mode,
                            ReviewAction::Replace(value) => req.replacement = value,
                            ReviewAction::Template(on) => {
                                req.template = if on {
                                    original.template.clone()
                                } else {
                                    String::new()
                                }
                            }
                            _ => return,
                        }
                        return s.plan_candidate(req, cx);
                    }
                }
                cx.notify()
            }))
    }
    fn compose_options(&self, req: &ComposeRequest, p: &picker::Picker, cx: &Context<Self>) -> Div {
        use vault::Replacement::*;
        let mut bar = div().flex().flex_wrap().gap_3().items_center().text_sm();
        if req.mode != PlacementMode::New {
            let (label, next) = if req.mode == PlacementMode::Append {
                ("Вставить в начало", PlacementMode::Prepend)
            } else {
                ("Вставить в конец", PlacementMode::Append)
            };
            bar = bar.child(self.compose_action(
                "place",
                label.into(),
                p,
                ReviewAction::Placement(next),
                cx,
            ));
        } else if let picker::Mode::Compose(original) = &p.mode
            && !original.template.is_empty()
        {
            let on = req.template.is_empty();
            let label = if on {
                format!("Применить шаблон · {}", original.template)
            } else {
                format!("Отключить шаблон · {}", req.template)
            };
            bar = bar.child(self.compose_action(
                "template",
                label,
                p,
                ReviewAction::Template(on),
                cx,
            ));
        }
        if req.selection.is_some() {
            bar = bar.child("Оставить");
            for (id, label, value) in [
                ("link", "Ссылку", Link),
                ("embed", "Встраивание", Embed),
                ("empty", "Ничего", Empty),
            ] {
                bar = if value == req.replacement {
                    bar.child(div().rounded_md().bg(self.selected()).p_1().child(label))
                } else {
                    bar.child(self.compose_action(
                        id,
                        label.into(),
                        p,
                        ReviewAction::Replace(value),
                        cx,
                    ))
                };
            }
        }
        bar
    }
    fn compose_summary(&self, plan: &Composition, p: &picker::Picker, cx: &Context<Self>) -> Div {
        let req = plan.request();
        let page = p.composition_page;
        let files = plan.files().len();
        let warnings = plan.warnings().len();
        let count = warnings + files + plan.details().len();
        let pages = count.div_ceil(LIMIT).max(1);
        let page = page.min(pages - 1);
        let start = page * LIMIT;
        let mut pager = div().flex().items_center().gap_2().text_sm().child(format!(
            "Файлов · {files}    Правок ссылок · {}",
            plan.details().len()
        ));
        if pages > 1 {
            pager = pager.child(format!("{} / {pages}", page + 1));
            for (id, label, next) in [
                ("compose-prev", "Назад", page.checked_sub(1)),
                (
                    "compose-next",
                    "Далее",
                    (page + 1 < pages).then_some(page + 1),
                ),
            ] {
                if let Some(next) = next {
                    let version = p.cancel.clone();
                    pager = pager.child(
                        div()
                            .id(id)
                            .cursor_pointer()
                            .text_color(self.accent())
                            .child(label)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.picker
                                    && Arc::ptr_eq(&version, &p.cancel)
                                {
                                    p.composition_page = next;
                                    cx.notify();
                                }
                            })),
                    );
                }
            }
        }
        let mut rows = div()
            .id(("compose-changes", page))
            .overflow_y_scroll()
            .max_h(px(205.))
            .p_2()
            .bg(self.selected())
            .rounded_md();
        let alerts = plan.warnings().iter().skip(start).take(LIMIT);
        let available = LIMIT - alerts.len();
        for alert in alerts {
            rows = rows.child(
                div()
                    .text_sm()
                    .text_color(self.accent())
                    .child(alert.clone()),
            );
        }
        let paths = plan
            .files()
            .enumerate()
            .skip(start.saturating_sub(warnings))
            .take(available);
        let rest = available - paths.len();
        for (index, path) in paths {
            let role = if path == req.to {
                "Назначение"
            } else if path == req.from {
                "Источник"
            } else {
                "Ссылки"
            };
            rows = rows.child(self.compose_action(
                ("compose-file", index),
                format!("Сравнить · {role} · {path}"),
                p,
                ReviewAction::Open(index),
                cx,
            ));
        }
        for detail in plan
            .details()
            .iter()
            .skip(start.saturating_sub(warnings + files))
            .take(rest)
        {
            rows = rows.child(div().text_sm().child(detail.clone()))
        }
        let tail = req.mode == PlacementMode::Append;
        let result = plan.preview();
        let preview = if tail {
            &result[result.char_indices().rev().nth(499).map_or(0, |(i, _)| i)..]
        } else {
            &result[..result
                .char_indices()
                .nth(500)
                .map_or(result.len(), |(i, _)| i)]
        };
        rows = rows
            .child(div().mt_2().text_color(self.accent()).child(if tail {
                "Конец результата"
            } else {
                "Начало результата"
            }))
            .child(preview.to_owned());
        div().flex().flex_col().min_h_0().child(pager).child(rows)
    }

    fn compose_versions(
        &self,
        plan: &Composition,
        p: &picker::Picker,
        index: usize,
        page: usize,
        cx: &Context<Self>,
    ) -> Div {
        let Some(pair) = plan.change(index) else {
            return div();
        };
        self.review_versions(pair, index, page, |id, label, action| {
            self.compose_action(id, label, p, action, cx)
        })
    }

    pub(crate) fn review_versions(
        &self,
        (path, before, after): (&str, Option<&str>, Option<&str>),
        index: usize,
        page: usize,
        button: impl Fn(&'static str, String, ReviewAction) -> Stateful<Div>,
    ) -> Div {
        let mut bar = div().flex().gap_2().items_center().text_sm().child(button(
            "summary",
            "Все изменения".into(),
            ReviewAction::Summary,
        ));
        let pages = before
            .unwrap_or_default()
            .len()
            .max(after.unwrap_or_default().len())
            .div_ceil(PART)
            .max(1);
        let page = page.min(pages - 1);
        bar = bar
            .flex_wrap()
            .child(button(
                "compose-changes",
                "По правкам".into(),
                ReviewAction::Open(index),
            ))
            .child(format!("{} / {pages}", page + 1));
        for (id, label, next) in [
            ("head", "Первая", 0),
            ("prev", "Назад", page.saturating_sub(1)),
            ("next", "Далее", (page + 1).min(pages - 1)),
            ("tail", "Последняя", pages - 1),
        ] {
            if next != page {
                bar = bar.child(button(id, label.into(), ReviewAction::Part(index, next)));
            }
        }
        let mut columns = div().flex().gap_2().min_h_0();
        for (id, label, text) in [("before", "До", before), ("after", "После", after)] {
            columns = columns.child(
                div()
                    .id((id, page))
                    .flex_1()
                    .min_w_0()
                    .max_h(px(205.))
                    .overflow_y_scroll()
                    .bg(self.selected())
                    .p_2()
                    .text_sm()
                    .child(div().text_color(self.accent()).child(label))
                    .child(excerpt(text, page)),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(path.to_owned())
            .child(bar)
            .child(columns)
    }
}
