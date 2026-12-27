use super::*;
use std::collections::VecDeque;
use std::rc::Rc;
use vault::board::CanvasStep;
use vault::board::{CanvasRestore, CanvasSnapshot};

#[derive(Default)]
pub(crate) struct Cache(VecDeque<(String, Steps)>);
impl Cache {
    pub(super) fn stash(&mut self, view: &mut View) {
        self.0.retain(|(path, _)| path != &view.path);
        if !view.steps.available(false) && !view.steps.available(true) {
            return;
        }
        self.0
            .push_back((view.path.clone(), std::mem::take(&mut view.steps)));
        while self.0.len() > 16
            || self
                .0
                .iter()
                .flat_map(|(_, s)| s.undo.iter().chain(&s.redo))
                .map(CanvasStep::bytes)
                .sum::<usize>()
                > 32 * 1024 * 1024
        {
            self.0.pop_front();
        }
    }
    pub(super) fn resume(&mut self, view: &mut View) {
        if let Some(i) = self.0.iter().position(|(path, _)| path == &view.path)
            && let Some((_, steps)) = self.0.remove(i)
            && !view.steps.available(true)
            && !view.steps.available(false)
        {
            view.steps = steps;
            if view.pending.is_none() {
                view.steps.check(&view.path, &view.data);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Steps {
    undo: VecDeque<CanvasStep>,
    redo: VecDeque<CanvasStep>,
}
impl Steps {
    fn stack(&self, redo: bool) -> &VecDeque<CanvasStep> {
        if redo { &self.redo } else { &self.undo }
    }
    pub(super) fn available(&self, redo: bool) -> bool {
        !self.stack(redo).is_empty()
    }
    pub(super) fn check(&mut self, path: &str, board: &Board) {
        if [self.undo.back(), self.redo.back()]
            .into_iter()
            .flatten()
            .any(|s| !s.matches(path, board))
        {
            *self = Self::default();
        }
    }
    pub(super) fn record(&mut self, direction: Option<bool>, step: Option<CanvasStep>) {
        let Some(step) = step else { return };
        match direction {
            None => self.redo.clear(),
            Some(true) => {
                self.redo.pop_back();
            }
            Some(false) => {
                self.undo.pop_back();
            }
        }
        let (target, other) = if direction == Some(false) {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        target.push_back(step);
        let mut bytes: usize = target
            .iter()
            .chain(other.iter())
            .map(CanvasStep::bytes)
            .sum();
        while target.len() + other.len() > 100 || bytes > 32 * 1024 * 1024 {
            let removed = if other.len() > target.len() {
                other.pop_front()
            } else {
                target.pop_front()
            };
            let Some(removed) = removed else { break };
            bytes -= removed.bytes();
        }
    }
}
const ROWS: usize = 12;
const PAGE: usize = 8192;

#[derive(Default)]
pub(super) struct History {
    request: Rc<()>,
    direction: Option<bool>,
    rows: Vec<CanvasSnapshot>,
    start: usize,
    loading: bool,
    error: Option<String>,
    plan: Option<CanvasRestore>,
    page: usize,
    pub(super) reviewed: bool,
}
#[derive(Clone, Copy)]
enum Action {
    Open,
    Step(bool),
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
        if view.read_only
            || !self.workspace.canvas
            || (!self.workspace.recovery_enabled
                && !matches!(action, Action::Step(_))
                && view.history.as_ref().is_none_or(|h| h.direction.is_none()))
            || view.edit.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return;
        }
        if let Action::Step(redo) = action {
            if view.pending.is_some()
                || view.error.is_some()
                || view.history.is_some()
                || view.external.is_some()
                || view.drag.is_some()
                || view.wire.is_some()
                || view.gesture.is_some()
            {
                return;
            }
            view.steps.check(&view.path, &view.data);
            let Some(step) = view.steps.stack(redo).back().cloned() else {
                self.status = if redo {
                    "Нет действий для повтора"
                } else {
                    "Нет действий для отмены"
                }
                .into();
                cx.notify();
                return;
            };
            let h = History {
                loading: true,
                direction: Some(redo),
                ..Default::default()
            };
            let request = h.request.clone();
            view.history = Some(h);
            self.view_focus.focus(w, cx);
            let vault = self.v.clone();
            let work = cx
                .background_executor()
                .spawn(async move { vault.plan_canvas_step(&step) });
            cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |s, cx| {
                    s.history_loaded(&request, result, |h, p| h.plan = Some(p), cx)
                });
            })
            .detach();
            cx.notify();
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
            Action::Review if h.plan.is_some() && view.external.is_none() => {
                h.reviewed = !h.reviewed
            }
            Action::Restore if h.reviewed && view.external.is_none() => {
                let Some(plan) = &h.plan else { return };
                match self.v.restore_canvas_with_undo(plan, h.reviewed) {
                    Ok(step) => {
                        let direction = h.direction;
                        view.steps.record(direction, step);
                        let path = view.path.clone();
                        self.reload_cards(&path, direction.is_none(), cx);
                        self.view_focus.focus(w, cx);
                        self.status = match direction {
                            None => "Холст восстановлен · предыдущая версия сохранена в истории",
                            Some(true) => "Действие повторено",
                            Some(false) => "Действие отменено",
                        }
                        .into()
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
        let Some(view) = self.board.as_ref() else {
            return false;
        };
        if view.history.is_none() {
            let m = e.keystroke.modifiers;
            if view.edit.is_some()
                || !self.view_focus.is_focused(w)
                || !(m.control || m.platform)
                || m.alt
            {
                return false;
            }
            let redo = match e.keystroke.key.as_str() {
                "z" => m.shift,
                "y" if !m.shift => true,
                _ => return false,
            };
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.canvas_history_action(Action::Step(redo), w, cx)
            }
            return true;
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
    pub(super) fn step_button(&self, v: &View, redo: bool, cx: &Context<Self>) -> impl IntoElement {
        let (id, label) = if redo {
            (145118, "↷ Повторить")
        } else {
            (145117, "↶ Отменить")
        };
        self.history_button(
            v,
            id,
            if v.bounds.get().size.width < px(1150.) {
                if redo { "↷" } else { "↶" }
            } else {
                label
            }
            .into(),
            Action::Step(redo),
            cx,
        )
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
            if compact { "◷" } else { "История" }.into(),
            Action::Open,
            cx,
        )
    }
    pub(super) fn history_overlay(&self, v: &View, cx: &Context<Self>) -> Option<Div> {
        let h = v.history.as_ref()?;
        let (title, apply) = match h.direction {
            Some(true) => ("Повтор действия", "Повторить действие"),
            Some(false) => ("Отмена действия", "Отменить действие"),
            None => ("История холста", "Восстановить"),
        };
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
            .child(div().truncate().child(format!("{title} · {}", v.path)));
        let mut footer = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(button(145031, "Закрыть", Action::Close));
        if let Some(message) = &v.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()))
        }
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
            area=area.child(if h.direction.is_some() {
                "Проверьте изменения и дополнительные поля JSON перед записью холста."
            } else {
                "Вы замените весь холст. Текущая версия останется в истории. Проверьте изменения и дополнительные поля."
            });
            area = area.child(plan.impact().to_owned());
            content = content
                .font_family(crate::fonts::mono())
                .child(report[start..end].to_owned());
            if h.direction.is_none() {
                footer = footer.child(button(145032, "К списку", Action::Back));
            }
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
            if h.reviewed && v.external.is_none() {
                footer = footer.child(button(145034, apply, Action::Restore))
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
