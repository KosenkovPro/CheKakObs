use super::*;
use gpui_component::input::{Input, InputEvent, InputState};
use std::collections::VecDeque;
use std::rc::Rc;
use vault::board::CanvasStep;
use vault::board::{CanvasRestore, CanvasSnapshot};

mod cards;
pub(super) use cards::CardState;

// Undo belongs to the document. Card presentation and local search belong
// to one view, whose row can change roles while a load is still pending.
struct Local {
    path: String,
    group: std::sync::Weak<()>,
    cards: Option<Box<CardState>>,
    find: Option<find::SavedFind>,
}

#[derive(Default)]
pub(crate) struct Cache(VecDeque<(String, Steps)>, VecDeque<Local>);

impl Cache {
    pub(crate) fn relocate(&mut self, old: &str, new: &str) {
        self.0
            .retain(|(path, _)| vault::relocated(path, new, old).is_none());
        for (path, steps) in &mut self.0 {
            if let Some(next) = vault::relocated(path, old, new) {
                steps.relocate(old, new);
                *path = next;
            }
        }
        // Local card/search anchors contain path-bound revisions.
        self.1.retain(|v| {
            vault::relocated(&v.path, old, new).is_none()
                && vault::relocated(&v.path, new, old).is_none()
        });
    }

    fn take_local(&mut self, path: &str, group: &std::sync::Weak<()>) -> Local {
        if let Some(i) = self
            .1
            .iter()
            .position(|v| v.path == path && v.group.ptr_eq(group))
        {
            return self.1.remove(i).unwrap();
        }
        Local {
            path: path.into(),
            group: group.clone(),
            cards: None,
            find: None,
        }
    }

    fn keep(&mut self, local: Local) {
        self.1.retain(|v| {
            v.group.strong_count() > 0 && !(v.path == local.path && v.group.ptr_eq(&local.group))
        });
        if local.find.is_some() || local.cards.is_some() {
            self.1.push_back(local);
            while self.1.len() > 8 {
                self.1.pop_front();
            }
        }
    }

    pub(super) fn take_find(&mut self, view: &View) -> Option<find::SavedFind> {
        self.1
            .iter_mut()
            .find(|v| v.path == view.path && v.group.ptr_eq(&view.view_group))?
            .find
            .take()
    }

    pub(super) fn stash(&mut self, view: &mut View) {
        let mut local = self.take_local(&view.path, &view.view_group);
        if view.pending.is_none() && (view.find.is_some() || view.deferred_find.is_some()) {
            local.find = view.park_find(None);
        }
        local.cards = view.park_cards();
        self.keep(local);
        self.store(&view.path, std::mem::take(&mut view.steps));
    }

    fn take(&mut self, path: &str) -> Option<Steps> {
        let i = self.0.iter().position(|(key, _)| key == path)?;
        self.0.remove(i).map(|(_, steps)| steps)
    }

    fn store(&mut self, path: &str, steps: Steps) {
        self.0.retain(|(key, _)| key != path);
        if !steps.available(false) && !steps.available(true) {
            return;
        }
        self.0.push_back((path.to_owned(), steps));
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
    pub(crate) fn resume_preview(&self, view: &mut View, group: &Arc<()>) {
        view.view_group = Arc::downgrade(group);
        self.resume_cards(view);
    }

    fn resume_cards(&self, view: &mut View) {
        view.parked_cards = self
            .1
            .iter()
            .find(|v| v.path == view.path && v.group.ptr_eq(&view.view_group))
            .and_then(|v| v.cards.clone());
        // Search and mention destinations are already prepared. No loader
        // completion will run to restore the surrounding cards in this case.
        if view.pending.is_none() && view.parked_cards.is_some() && view.error.is_none() {
            view.restore_parked_cards();
            view.restore_card_folds();
        }
    }

    pub(super) fn resume(&mut self, view: &mut View) {
        self.resume_cards(view);
        // A prepared destination may be transferred again before its first frame.
        if view.pending.is_none()
            && view.marked.is_some()
            && !view.read_only
            && let Some(saved) = self.take_find(view)
        {
            view.defer_find(saved);
        }
        if let Some(steps) = self.take(&view.path)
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

impl Desk {
    pub(crate) fn move_canvas_group(&mut self, path: &str, from_other: bool) {
        let from = Arc::downgrade(&self.main_links[from_other as usize].group);
        let to = Arc::downgrade(&self.main_links[(!from_other) as usize].group);
        if let Some(view) = self
            .board
            .as_mut()
            .filter(|v| v.path == path && v.view_group.ptr_eq(&from))
        {
            view.view_group = to.clone();
        }
        let mut local = self.canvas_cache.take_local(path, &from);
        local.group = to;
        self.canvas_cache.keep(local);
    }

    // Card positions and find state follow one view. Undo steps are bound
    // to exact revisions and may be reused by another view of that revision.
    pub(crate) fn hand_off_canvas_history(
        &mut self,
        path: &str,
        target: &mut Desk,
        group: Option<&std::sync::Weak<()>>,
        cx: &App,
    ) {
        let returning = self.file_host.is_some();
        let source = group
            .filter(|_| !returning)
            .cloned()
            .unwrap_or_else(|| Arc::downgrade(&self.detached_file_row(path).group));
        let destination = group
            .filter(|_| returning)
            .cloned()
            .unwrap_or_else(|| Arc::downgrade(&target.detached_file_row(path).group));
        let mut local = self.canvas_cache.take_local(path, &source);
        if let Some(view) = self
            .board
            .as_mut()
            .filter(|v| v.path == path && v.view_group.ptr_eq(&source))
        {
            if view.pending.is_none() && (view.find.is_some() || view.deferred_find.is_some()) {
                local.find = view.park_find(Some(cx));
            }
            local.cards = view.park_cards();
        }
        local.group = destination.clone();
        target.canvas_cache.keep(local);
        let mut steps = if let Some(view) = self.board.as_mut().filter(|v| v.path == path) {
            if view.view_group.ptr_eq(&source) {
                std::mem::take(&mut view.steps)
            } else {
                view.steps.clone()
            }
        } else {
            self.canvas_cache.take(path).unwrap_or_default()
        };
        if let Some(view) = target
            .board
            .as_mut()
            .filter(|v| v.path == path && !v.view_group.ptr_eq(&destination))
        {
            // A sibling may have its own newer history. Never resume the
            // returning view's camera, cards or search in this sibling.
            if view.edit.is_none()
                && view.history.is_none()
                && view.external.is_none()
                && view.error.is_none()
            {
                // A pending sibling has placeholder data. As in Cache::resume,
                // let the loader validate both stacks against the loaded revision.
                if view.pending.is_none() {
                    view.steps.check(path, &view.data);
                    steps.check(path, &view.data);
                }
                if (steps.available(false) || steps.available(true))
                    && !view.steps.available(false)
                    && !view.steps.available(true)
                {
                    view.steps = steps;
                }
            }
            return;
        }
        if group.is_none() || steps.available(false) || steps.available(true) {
            target.canvas_cache.store(path, steps);
        }
        if let Some(view) = target.board.as_mut().filter(|v| v.path == path) {
            target.canvas_cache.resume(view);
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Steps {
    undo: VecDeque<CanvasStep>,
    redo: VecDeque<CanvasStep>,
}
impl View {
    pub(crate) fn relocate_history(&mut self, old: &str, new: &str) {
        self.steps.relocate(old, new);
        self.write_scope = Arc::default();
    }
}

impl Steps {
    fn relocate(&mut self, old: &str, new: &str) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            step.relocate(old, new);
        }
    }

    fn stack(&self, redo: bool) -> &VecDeque<CanvasStep> {
        if redo { &self.redo } else { &self.undo }
    }
    pub(super) fn len(&self, redo: bool) -> usize {
        self.stack(redo).len()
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
mod live;

fn next_session() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn report_page(report: &str, page: usize) -> &str {
    let start = report.floor_char_boundary(page * PAGE);
    let end = report.floor_char_boundary((page + 1) * PAGE);
    &report[start..end]
}

const ROWS: usize = 12;
const PAGE: usize = 8192;

#[derive(Default)]
pub(super) struct History {
    session: u64,
    snapshot_id: Option<String>,
    request: Rc<()>,
    direction: Option<bool>,
    rows: Vec<(CanvasSnapshot, String)>,
    visible: Vec<usize>,
    filter: Option<Entity<InputState>>,
    _watch: Option<Subscription>,
    lifetime: Arc<()>,
    start: usize,
    loading: bool,
    error: Option<String>,
    plan: Option<CanvasRestore>,
    page: usize,
    pub(super) reviewed: bool,
}
impl History {
    fn refilter(&mut self, text: &str) {
        let query = text.trim().to_ascii_lowercase();
        self.visible = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, (row, label))| {
                (row.id().contains(&query) || label.to_ascii_lowercase().contains(&query))
                    .then_some(i)
            })
            .collect();
        self.start = 0;
        self.snapshot_id = None;
        self.error = None;
        self.request = Rc::new(());
        self.session = next_session();
    }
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
        let lang = self.appearance.language;
        let Some(view) = &mut self.board else { return };
        if matches!(action, Action::Close) {
            view.history = None;
            self.view_focus.focus(w, cx);
            cx.notify();
            return;
        }
        if (view.read_only && matches!(action, Action::Step(_) | Action::Review | Action::Restore))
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
                    lang.text("Нет действий для повтора", "Nothing to redo")
                } else {
                    lang.text("Нет действий для отмены", "Nothing to undo")
                }
                .into();
                cx.notify();
                return;
            };
            let h = History {
                loading: true,
                session: next_session(),
                direction: Some(redo),
                ..Default::default()
            };
            let request = h.request.clone();
            view.history = Some(h);
            self.view_focus.focus(w, cx);
            let vault = self.v.clone();
            let work = cx
                .background_executor()
                .spawn(async move { vault.plan_canvas_step_in(&step, lang) });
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
            let input = cx.new(|cx| {
                InputState::new(w, cx).placeholder(lang.text(
                    "Поиск по дате, времени или ревизии",
                    "Search by date, time or revision",
                ))
            });
            let watch = cx.subscribe(&input, |s, q, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(h) = s.board.as_mut().and_then(|v| v.history.as_mut())
                    && h.filter.as_ref() == Some(&q)
                    && !h.loading
                    && h.plan.is_none()
                {
                    h.refilter(&q.read(cx).value());
                    cx.notify();
                }
            });
            let h = History {
                loading: true,
                session: next_session(),
                filter: Some(input),
                _watch: Some(watch),
                ..Default::default()
            };
            let cancel = Arc::downgrade(&h.lifetime);
            let request = h.request.clone();
            view.history = Some(h);
            view.drag = None;
            view.gesture = None;
            view.wire = None;
            view.selected_edge = None;
            self.view_focus.focus(w, cx);
            let vault = self.v.clone();
            let key = view.data.history(&view.path);
            let work = cx.background_executor().spawn(async move {
                let rows = vault.canvas_history_until(&key, || cancel.strong_count() == 0)?;
                let mut entries = Vec::with_capacity(rows.len());
                for row in rows {
                    if cancel.strong_count() == 0 {
                        return Err(lang
                            .text("Загрузка отменена", "Loading cancelled")
                            .to_owned());
                    }
                    let label = row.label_in(lang);
                    entries.push((row, label));
                }
                Ok(entries)
            });
            cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |s, cx| {
                    s.history_loaded(
                        &request,
                        result,
                        |h, rows| {
                            h.visible = (0..rows.len()).collect();
                            h.rows = rows;
                        },
                        cx,
                    )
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
                if h.filter.as_ref().is_some_and(|q| q.read(cx).is_composing()) {
                    return;
                }
                let Some(snapshot) = h
                    .visible
                    .get(index)
                    .and_then(|i| h.rows.get(*i))
                    .map(|(s, _)| s.clone())
                else {
                    return;
                };
                self.view_focus.focus(w, cx);
                let vault = self.v.clone();
                h.request = Rc::new(());
                let request = h.request.clone();
                h.snapshot_id = Some(snapshot.id().to_owned());
                h.session = next_session();
                h.loading = true;
                h.error = None;
                h.page = 0;
                h.reviewed = false;
                let task = cx
                    .background_executor()
                    .spawn(async move { vault.plan_canvas_restore_in(&snapshot, lang) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |s, cx| {
                        s.history_loaded(&request, result, |h, plan| h.plan = Some(plan), cx)
                    });
                })
                .detach();
            }
            Action::Back => {
                h.request = Rc::new(());
                h.session = next_session();
                h.snapshot_id = None;
                h.plan = None;
                h.error = None;
                h.reviewed = false;
                h.page = 0
            }
            Action::Previous | Action::Next => {
                h.request = Rc::new(());
                h.session = next_session();
                let next = matches!(action, Action::Next);
                if let Some(plan) = &h.plan {
                    if next && (h.page + 1) * PAGE < plan.report().len() {
                        h.page += 1
                    }
                    if !next {
                        h.page = h.page.saturating_sub(1)
                    }
                } else if next && h.start + ROWS < h.visible.len() {
                    h.start += ROWS
                } else if !next {
                    h.start = h.start.saturating_sub(ROWS)
                }
            }
            Action::Review if h.plan.is_some() && view.external.is_none() => {
                h.request = Rc::new(());
                h.session = next_session();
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
                            None => lang.text(
                                "Холст восстановлен · предыдущая версия сохранена в истории",
                                "Canvas restored · previous version saved in history",
                            ),
                            Some(true) => lang.text("Действие повторено", "Action redone"),
                            Some(false) => lang.text("Действие отменено", "Action undone"),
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
            if view.edit.is_some() || !self.view_focus.is_focused(w) {
                return false;
            }
            let Some(redo) = crate::hotkeys::history_redo(&e.keystroke) else {
                return false;
            };
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.canvas_history_action(Action::Step(redo), w, cx)
            }
            return true;
        }
        if let Some(h) = &view.history
            && !h.loading
            && h.plan.is_none()
            && !h.rows.is_empty()
            && let Some(input) = &h.filter
        {
            let k = &e.keystroke;
            let focused = input.read(cx).focus_handle(cx).is_focused(w);
            if focused && input.read(cx).is_composing() {
                return true;
            }
            if crate::hotkeys::chord(k).as_deref() == Some("Ctrl+F") {
                cx.stop_propagation();
                w.prevent_default();
                input.update(cx, |field, cx| field.focus(w, cx));
                return true;
            }
            if focused && !matches!(k.key.as_str(), "escape" | "pageup" | "pagedown") {
                if k.key == "enter" && !e.is_held && h.visible.len() == 1 {
                    cx.stop_propagation();
                    w.prevent_default();
                    self.canvas_history_action(Action::Choose(0), w, cx);
                }
                return true;
            }
        }
        cx.stop_propagation();
        w.prevent_default();
        let key = &e.keystroke;
        if !e.is_held && key.key == "escape" {
            self.canvas_history_action(Action::Close, w, cx)
        } else if !key.modifiers.control
            && !key.modifiers.platform
            && !key.modifiers.alt
            && !key.modifiers.shift
        {
            match key.key.as_str() {
                "pageup" => self.canvas_history_action(Action::Previous, w, cx),
                "pagedown" => self.canvas_history_action(Action::Next, w, cx),
                _ => {}
            }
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
        let lang = self.appearance.language;
        let accessible = match action {
            Action::Open => lang.text("Открыть историю холста", "Open canvas history"),
            Action::Step(true) => lang.text("Проверить повтор", "Preview redo"),
            Action::Step(false) => lang.text("Проверить отмену", "Preview undo"),
            Action::Previous => lang.text("Предыдущая страница", "Previous page"),
            Action::Next => lang.text("Следующая страница", "Next page"),
            _ => label.as_str(),
        }
        .to_owned();
        let d = div()
            .id(key)
            .role(Role::Button)
            .aria_label(accessible)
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
        let lang = self.appearance.language;
        let (id, label) = if redo {
            (145118, lang.text("↷ Повторить", "↷ Redo"))
        } else {
            (145117, lang.text("↶ Отменить", "↶ Undo"))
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
            if compact {
                "◷"
            } else {
                self.appearance.language.text("История", "History")
            }
            .into(),
            Action::Open,
            cx,
        )
    }
    pub(super) fn history_overlay(&self, v: &View, cx: &Context<Self>) -> Option<Div> {
        let h = v.history.as_ref()?;
        let lang = self.appearance.language;
        let (title, apply) = match h.direction {
            Some(true) => (
                lang.text("Повтор действия", "Redo preview"),
                lang.text("Повторить действие", "Redo"),
            ),
            Some(false) => (
                lang.text("Отмена действия", "Undo preview"),
                lang.text("Отменить действие", "Undo"),
            ),
            None => (
                lang.text("История холста", "Canvas history"),
                lang.text("Восстановить", "Restore"),
            ),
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
            .child(button(145031, lang.text("Закрыть", "Close"), Action::Close));
        if let Some(message) = &v.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()))
        }
        if let Some(e) = &h.error {
            area = area.child(div().text_color(self.accent()).child(e.clone()))
        }
        let mut content = div()
            .id((
                "canvas-history",
                if h.plan.is_some() {
                    h.page * 2 + 1
                } else {
                    h.start * 2
                },
            ))
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .p_2();
        if h.loading {
            content =
                content.child(lang.text("Проверяем локальную историю…", "Checking local history…"))
        } else if let Some(plan) = &h.plan {
            let report = plan.report();
            let page = report_page(report, h.page);
            area=area.child(if v.read_only {
                lang.text("Только сравнение. Для восстановления разрешите правки холста.", "Comparison only. Enable canvas edits to restore a version.")
            } else if h.direction.is_some() {
                lang.text("Проверьте изменения и дополнительные поля JSON перед записью холста.", "Review changes and extra JSON fields before saving the canvas.")
            } else {
                lang.text("Вы замените весь холст. Текущая версия останется в истории. Проверьте изменения и дополнительные поля.", "Restoring replaces the entire canvas. The current version stays in history. Review changes and extra fields.")
            });
            area = area.child(plan.impact().to_owned());
            content = content.map(crate::fonts::code_style).child(page.to_owned());
            if h.direction.is_none() {
                footer = footer.child(button(
                    145032,
                    lang.text("К списку", "Back to versions"),
                    Action::Back,
                ));
            }
            if h.page > 0 {
                footer = footer.child(button(145035, "←", Action::Previous))
            }
            if report.len() > PAGE {
                footer = footer.child(format!("{} / {}", h.page + 1, report.len().div_ceil(PAGE)))
            }
            if h.page + 1 < report.len().div_ceil(PAGE) {
                footer = footer.child(button(145036, "→", Action::Next))
            }
            if v.read_only {
                footer = footer.child(self.appearance.language.text("Только чтение", "Read-only"));
            } else if v.external.is_none() {
                footer = footer.child(button(
                    145033,
                    if h.reviewed {
                        lang.text(
                            "☑ Изменения и поля проверены",
                            "☑ Changes and fields reviewed",
                        )
                    } else {
                        lang.text(
                            "☐ Изменения и поля проверены",
                            "☐ Changes and fields reviewed",
                        )
                    },
                    Action::Review,
                ));
            }
            if h.reviewed && !v.read_only && v.external.is_none() {
                footer = footer.child(button(145034, apply, Action::Restore))
            }
        } else if h.rows.is_empty() {
            if h.error.is_none() {
                content = content.child(lang.text(
                    "Других сохранённых версий пока нет",
                    "No other saved versions yet",
                ))
            }
        } else {
            if let Some(input) = &h.filter {
                area = area.child(Input::new(input));
            }
            area = area.child(format!(
                "{} · {} / {}",
                lang.text(
                    "Выберите версию для сравнения",
                    "Choose a version to compare"
                ),
                h.visible.len(),
                h.rows.len()
            ));
            if h.visible.is_empty() {
                content =
                    content.child(lang.text("По этому запросу версий нет", "No matching versions"));
            }
            for (i, index) in h.visible.iter().enumerate().skip(h.start).take(ROWS) {
                content = content.child(button(
                    145040 + i % ROWS,
                    &h.rows[*index].1,
                    Action::Choose(i),
                ));
            }
            if h.start > 0 {
                footer = footer.child(button(
                    145035,
                    lang.text("← Новее", "← Newer"),
                    Action::Previous,
                ))
            }
            if h.start + ROWS < h.visible.len() {
                footer = footer.child(button(
                    145036,
                    lang.text("Старее →", "Older →"),
                    Action::Next,
                ))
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

pub(crate) struct CanvasHistoryScope {
    pub key: vault::board::CanvasHistory,
    write: std::sync::Weak<()>,
    step: Option<(bool, CanvasStep)>,
}
impl CanvasHistoryScope {
    pub fn expired(&self) -> bool {
        self.write.strong_count() == 0
    }

    pub fn step(&self) -> Option<&CanvasStep> {
        self.step.as_ref().map(|(_, step)| step)
    }
}
impl Desk {
    pub(crate) fn canvas_history_scope(
        &self,
        path: &str,
        revision: &str,
        direction: Option<bool>,
        listing: bool,
    ) -> Result<CanvasHistoryScope, &'static str> {
        let view = self
            .board
            .as_ref()
            .filter(|v| {
                self.workspace.canvas
                    && v.path == path
                    && v.data.file_revision() == revision
                    && v.mcp_idle()
                    && (listing || !v.read_only)
            })
            .ok_or("Canvas unavailable, busy or stale")?;
        let step = if let Some(redo) = direction {
            let entry = view
                .steps
                .stack(redo)
                .back()
                .filter(|s| s.matches(path, &view.data))
                .ok_or("No matching Canvas step")?;
            Some((redo, entry.clone()))
        } else {
            if !self.workspace.recovery_enabled {
                return Err("Canvas history disabled");
            }
            None
        };
        Ok(CanvasHistoryScope {
            key: view.data.history(path),
            write: Arc::downgrade(&view.write_scope),
            step,
        })
    }

    pub(crate) fn commit_canvas_history(
        &mut self,
        path: &str,
        scope: CanvasHistoryScope,
        plan: &CanvasRestore,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self
            .board
            .as_mut()
            .filter(|v| {
                self.workspace.canvas
                    && v.path == path
                    && v.mcp_idle()
                    && !v.read_only
                    && scope.write.ptr_eq(&Arc::downgrade(&v.write_scope))
            })
            .ok_or("Canvas changed or busy. Prepare again.")?;
        let direction = if let Some((redo, step)) = scope.step {
            if !view
                .steps
                .stack(redo)
                .back()
                .is_some_and(|s| s.same_step(&step) && s.matches(path, &view.data))
            {
                return Err("Canvas undo history changed. Prepare again.");
            }
            Some(redo)
        } else {
            if !self.workspace.recovery_enabled {
                return Err("Canvas history disabled");
            }
            None
        };
        let inverse = self
            .v
            .restore_canvas_with_undo(plan, true)
            .map_err(|_| "Restore unconfirmed. Re-read the Canvas before retrying.")?;
        view.steps.record(direction, inverse);
        self.reload_cards(path, direction.is_none(), cx);
        let lang = self.appearance.language;
        self.status = match direction {
            None => lang.text("Холст восстановлен через MCP", "Canvas restored via MCP"),
            Some(false) => lang.text(
                "Действие на холсте отменено через MCP",
                "Canvas action undone via MCP",
            ),
            Some(true) => lang.text(
                "Действие на холсте повторено через MCP",
                "Canvas action redone via MCP",
            ),
        }
        .into();
        Ok(())
    }
}

#[cfg(test)]
mod report_tests {
    use super::*;

    #[test]
    fn history_pages_preserve_split_multibyte_text() {
        let report = format!("{}📝{}Я", "x".repeat(PAGE - 1), "a".repeat(PAGE - 4));
        let pages = (0..report.len().div_ceil(PAGE))
            .map(|page| report_page(&report, page))
            .collect::<Vec<_>>();
        assert_eq!(pages.len(), 3);
        assert!(pages[1].starts_with('📝'));
        assert_eq!(pages[2], "Я");
        assert_eq!(pages.concat(), report);
    }
}
