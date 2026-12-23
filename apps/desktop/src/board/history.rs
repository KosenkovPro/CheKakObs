use super::*;
use std::rc::Rc;
use vault::board::{CanvasRestore, CanvasSnapshot};
const ROWS: usize = 12;
const PAGE: usize = 8192;

#[derive(Default)]
pub(super) struct History {
    request: Rc<()>,
    rows: Vec<CanvasSnapshot>,
    start: usize,
    loading: bool,
    error: Option<String>,
    plan: Option<CanvasRestore>,
    page: usize,
    reviewed: bool,
}
#[derive(Clone, Copy)]
enum Action {
    Open,
    Close,
    Choose(usize),
    Back,
    Review,
    Restore,
    Previous,
    Next,
}
#[cfg(all(test, windows))]
impl View {
    pub(crate) fn history_position(&self) -> Option<(usize, usize)> {
        let h = self.history.as_ref()?;
        Some((h.start, h.page))
    }
    pub(crate) fn history_preview(&self) -> Option<&str> {
        Some(self.history.as_ref()?.plan.as_ref()?.report())
    }
    pub(crate) fn history_conflict(&self) -> bool {
        self.history
            .as_ref()
            .and_then(|h| h.error.as_ref())
            .is_some_and(|s| s.contains("Конфликт"))
    }
}
impl Desk {
    fn history_loaded<T>(
        &mut self,
        request: &Rc<()>,
        result: vault::Result<T>,
        apply: impl FnOnce(&mut History, T),
        cx: &mut Context<Self>,
    ) {
        let Some(h) = self.board.as_mut().and_then(|v| v.history.as_mut()) else {
            return;
        };
        if !Rc::ptr_eq(&h.request, request) {
            return;
        }
        h.loading = false;
        match result {
            Ok(value) => apply(h, value),
            Err(e) => h.error = Some(e),
        }
        cx.notify()
    }
    fn canvas_history_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.board else { return };
        if matches!(action, Action::Close) {
            view.history = None;
            self.view_focus.focus(w, cx);
            cx.notify();
            return;
        }
        if !self.workspace.canvas
            || !self.workspace.recovery_enabled
            || view.edit.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return;
        }
        if matches!(action, Action::Open) {
            if view.pending.is_some() || view.error.is_some() || view.history.is_some() {
                return;
            }
            let h = History {
                loading: true,
                ..Default::default()
            };
            let request = h.request.clone();
            view.history = Some(h);
            view.drag = None;
            view.gesture = None;
            view.wire = None;
            view.selected_edge = None;
            self.view_focus.focus(w, cx);
            let vault = self.v.clone();
            let key = view.data.history(&view.path);
            let work = cx
                .background_executor()
                .spawn(async move { vault.canvas_history(&key) });
            cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |s, cx| {
                    s.history_loaded(&request, result, |h, rows| h.rows = rows, cx)
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let Some(h) = &mut view.history else { return };
        if h.loading {
            return;
        }
        match action {
            Action::Choose(index) if h.plan.is_none() => {
                let Some(snapshot) = h.rows.get(index).cloned() else {
                    return;
                };
                let vault = self.v.clone();
                h.request = Rc::new(());
                let request = h.request.clone();
                h.loading = true;
                h.error = None;
                h.page = 0;
                h.reviewed = false;
                let task = cx
                    .background_executor()
                    .spawn(async move { vault.plan_canvas_restore(&snapshot) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |s, cx| {
                        s.history_loaded(&request, result, |h, plan| h.plan = Some(plan), cx)
                    });
                })
                .detach();
            }
            Action::Back => {
                h.plan = None;
                h.error = None;
                h.reviewed = false;
                h.page = 0
            }
            Action::Previous | Action::Next => {
                let next = matches!(action, Action::Next);
                if let Some(plan) = &h.plan {
                    if next && (h.page + 1) * PAGE < plan.report().len() {
                        h.page += 1
                    }
                    if !next {
                        h.page = h.page.saturating_sub(1)
                    }
                } else if next && h.start + ROWS < h.rows.len() {
                    h.start += ROWS
                } else if !next {
                    h.start = h.start.saturating_sub(ROWS)
                }
            }
            Action::Review if h.plan.is_some() => h.reviewed = !h.reviewed,
            Action::Restore if h.reviewed => {
                let Some(plan) = &h.plan else { return };
                match self.v.restore_canvas(plan, h.reviewed) {
                    Ok(()) => {
                        let path = view.path.clone();
                        self.reload_cards(&path, true, cx);
                        self.view_focus.focus(w, cx);
                        self.status =
                            "Холст восстановлен · предыдущая версия сохранена в истории".into()
                    }
                    Err(error) => {
                        h.error = Some(error);
                        h.reviewed = false
                    }
                }
            }
            _ => return,
        }
        cx.notify()
    }
    pub(super) fn history_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.board.as_ref().is_none_or(|v| v.history.is_none()) {
            return false;
        }
        cx.stop_propagation();
        w.prevent_default();
        if e.keystroke.key == "escape" && !e.is_held {
            self.canvas_history_action(Action::Close, w, cx)
        }
        true
    }
    fn history_button(
        &self,
        v: &View,
        key: usize,
        label: String,
        action: Action,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let bounds = v.bounds.clone();
        let request = v.history.as_ref().map(|h| h.request.clone());
        let tint = self.selected();
        let d = div()
            .id(key)
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(tint))
            .child(label)
            .on_click(cx.listener(move |s, _, w, cx| {
                let Some(current) = &s.board else { return };
                if !Rc::ptr_eq(&bounds, &current.bounds) {
                    return;
                }
                if let Some(id) = &request
                    && current
                        .history
                        .as_ref()
                        .is_none_or(|h| !Rc::ptr_eq(id, &h.request))
                {
                    return;
                }
                s.canvas_history_action(action, w, cx)
            }));
        #[cfg(all(test, windows))]
        let d = if self
            .board
            .as_ref()
            .is_some_and(|active| Rc::ptr_eq(&active.bounds, &v.bounds))
        {
            smoke::toolbar_point(d, key)
        } else {
            d
        };
        d
    }
    pub(super) fn history_open(
        &self,
        v: &View,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.history_button(
            v,
            145030,
            if compact { "↶" } else { "История" }.into(),
            Action::Open,
            cx,
        )
    }
    pub(super) fn history_overlay(&self, v: &View, cx: &Context<Self>) -> Option<Div> {
        let h = v.history.as_ref()?;
        let button =
            |key, label: &str, action| self.history_button(v, key, label.to_owned(), action, cx);
        let mut area = div()
            .flex()
            .flex_col()
            .size_full()
            .max_w(px(840.))
            .p_4()
            .gap_2()
            .bg(self.panel())
            .shadow_lg()
            .rounded_lg()
            .child(
                div()
                    .truncate()
                    .child(format!("История холста · {}", v.path)),
            );
        let mut footer = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(button(145031, "Закрыть", Action::Close));
        if let Some(e) = &h.error {
            area = area.child(div().text_color(self.accent()).child(e.clone()))
        }
        let mut content = div()
            .id((
                "canvas-history",
                if h.plan.is_some() { h.page + 1 } else { 0 },
            ))
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .p_2();
        if h.loading {
            content = content.child("Проверяем локальную историю…")
        } else if let Some(plan) = &h.plan {
            let report = plan.report();
            let start = report.floor_char_boundary(h.page * PAGE);
            let end = report.floor_char_boundary((h.page + 1) * PAGE);
            area=area.child("Вы замените весь холст. Текущая версия останется в истории. Проверьте изменения и дополнительные поля.");
            content = content
                .font_family("Consolas")
                .child(report[start..end].to_owned());
            footer = footer.child(button(145032, "К списку", Action::Back));
            if start > 0 {
                footer = footer.child(button(145035, "←", Action::Previous))
            }
            if report.len() > PAGE {
                footer = footer.child(format!("{} / {}", h.page + 1, report.len().div_ceil(PAGE)))
            }
            if end < report.len() {
                footer = footer.child(button(145036, "→", Action::Next))
            }
            footer = footer.child(button(
                145033,
                if h.reviewed {
                    "☑ Изменения и поля проверены"
                } else {
                    "☐ Изменения и поля проверены"
                },
                Action::Review,
            ));
            if h.reviewed {
                footer = footer.child(button(145034, "Восстановить", Action::Restore))
            }
        } else if h.rows.is_empty() {
            if h.error.is_none() {
                content = content.child("Других сохранённых версий пока нет")
            }
        } else {
            area = area.child(format!(
                "Выберите версию для сравнения · всего {}",
                h.rows.len()
            ));
            for (i, s) in h.rows.iter().enumerate().skip(h.start).take(ROWS) {
                content = content.child(button(145040 + i % ROWS, &s.label(), Action::Choose(i)));
            }
            if h.start > 0 {
                footer = footer.child(button(145035, "← Новее", Action::Previous))
            }
            if h.start + ROWS < h.rows.len() {
                footer = footer.child(button(145036, "Старее →", Action::Next))
            }
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .child(area.child(content).child(footer)),
        )
    }
}
