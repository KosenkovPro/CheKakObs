use super::*;
use crate::conflict::{HistoryPage, HistoryPreview};
use gpui_component::WindowExt as _;
use gpui_component::input::Rope;
use mentions::Rail;
use palette::Target;
use serde_json::{Value, json};
use std::sync::Arc;

mod expiry;
const PAGE: usize = 25;
const STALE: &str = "Refresh the selected window's history";

pub(super) struct WindowHistory {
    owner: EntityId,
    path: String,
    revision: String,
    stamp: Arc<()>,
    items: Vec<vault::Snapshot>,
    dates: sidebar::HistoryDates,
    interrupted: bool,
    expiry: Option<expiry::Expiry>,
    planning_expiry: bool,
    base: Option<usize>,
    start: usize,
    scroll: ScrollHandle,
    loading: bool,
    error: Option<String>,
    preview: Option<Preview>,
}

struct Preview {
    left: vault::Snapshot,
    right: Option<vault::Snapshot>,
    editor: Rope,
    cursor: crate::conflict::HistoryCursor,
    data: Option<HistoryPreview>,
    saving: bool,
    saved: Option<String>,
}

#[derive(Clone, Copy)]
enum Action {
    Refresh,
    Period,
    Archive,
    PreviewExpiry,
    ApplyExpiry,
    RecoverExpiry,
    ExpiryPage(bool),
    Dates,
    Day(usize),
    List(usize),
    Base(Option<usize>),
    Inspect(usize, Option<usize>),
    Back,
    Mode(HistoryPage),
    Block(bool),
    SelectBlock(usize),
    Page(usize),
    CopyText(crate::conflict::CopyText),
    Copy,
}

fn comparison(base: Option<usize>, i: usize) -> (&'static str, Action) {
    match base {
        Some(a) if a == i => ("А ×", Action::Base(None)),
        Some(a) => ("Б", Action::Inspect(a, Some(i))),
        None => ("А", Action::Base(Some(i))),
    }
}

impl WindowHistory {
    fn scroll(&self) -> &ScrollHandle {
        if let Some(p) = &self.preview {
            &p.cursor.scroll
        } else if let Some(e) = &self.expiry {
            &e.scroll
        } else {
            &self.scroll
        }
    }
    fn entries(&self) -> &[vault::Snapshot] {
        self.expiry
            .as_ref()
            .map_or(&self.items, |e| e.plan.entries())
    }
    fn matches(&self, t: &Tab) -> bool {
        t.e.entity_id() == self.owner && t.n.path == self.path && t.n.rev == self.revision
    }
    fn count(&self) -> usize {
        if self.dates.open {
            self.dates.rows.len()
        } else {
            self.items.len()
        }
    }
    fn busy(&self) -> bool {
        self.loading || self.preview.as_ref().is_some_and(|p| p.saving)
    }
}

impl Desk {
    pub(super) fn sync_window_history(&mut self, h: AnyWindowHandle, cx: &mut Context<Self>) {
        let id = h.window_id();
        let Some(r) = self.window_mentions.get(&id) else {
            return;
        };
        let Some(t) = r
            .source(self, RightTab::History)
            .filter(|_| r.shows(RightTab::History) && self.workspace.recovery_enabled)
        else {
            self.window_mentions.get_mut(&id).unwrap().history = None;
            return;
        };
        if let Some(state) = &r.history
            && state.matches(t)
        {
            // The pin can keep the same source while a different tab is active.
            // A cleanup confirmation belongs to the original active editor.
            if (state.planning_expiry || state.expiry.is_some())
                && !self.local_history(h, state, cx)
            {
                let state = self
                    .window_mentions
                    .get_mut(&id)
                    .unwrap()
                    .history
                    .as_mut()
                    .unwrap();
                state.stamp = Arc::new(());
                state.expiry = None;
                state.preview = None;
                state.planning_expiry = false;
                state.loading = false;
                state.error = Some(
                    "Очистка отменена. Вернитесь к исходной заметке и проверьте список заново."
                        .into(),
                );
            } else if state.preview.as_ref().is_some_and(|p| {
                p.right.is_none()
                    && !p.saving
                    && p.saved.is_none()
                    && p.editor != *t.e.read(cx).committed_text()
            }) {
                let state = self
                    .window_mentions
                    .get_mut(&id)
                    .unwrap()
                    .history
                    .as_mut()
                    .unwrap();
                state.stamp = Arc::new(());
                state.preview = None;
                state.loading = false;
                state.error =
                    Some("Заметка изменилась. Выберите версию для нового сравнения.".into());
            }
            return;
        }
        let path = t.n.path.clone();
        let state = WindowHistory {
            owner: t.e.entity_id(),
            path: path.clone(),
            revision: t.n.rev.clone(),
            stamp: Arc::new(()),
            items: vec![],
            dates: Default::default(),
            interrupted: false,
            expiry: None,
            planning_expiry: false,
            base: None,
            start: 0,
            scroll: ScrollHandle::new(),
            loading: true,
            error: None,
            preview: None,
        };
        let request = Arc::downgrade(&state.stamp);
        let cancel = request.clone();
        self.window_mentions.get_mut(&id).unwrap().history = Some(state);
        let v = self.v.clone();
        let work = cx.background_executor().spawn(async move {
            sidebar::HistoryDates::load(&v, &path, vault::HistoryQuery::All, || {
                cancel.strong_count() == 0
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |d, cx| {
                let Some(s) = d.history_request(h, &request) else {
                    return;
                };
                s.loading = false;
                match result {
                    Ok((items, pending, dates)) => {
                        s.items = items;
                        s.interrupted = pending;
                        s.dates = dates;
                    }
                    Err(e) => s.error = Some(e),
                }
                s.stamp = Arc::new(());
                cx.notify();
            });
        })
        .detach();
    }

    fn history_request(
        &mut self,
        h: AnyWindowHandle,
        key: &std::sync::Weak<()>,
    ) -> Option<&mut WindowHistory> {
        let id = h.window_id();
        let r = self.window_mentions.get(&id)?;
        let state = r.history.as_ref()?;
        if !self.workspace.recovery_enabled
            || !r.shows(RightTab::History)
            || !key.ptr_eq(&Arc::downgrade(&state.stamp))
            || !state.matches(r.source(self, RightTab::History)?)
        {
            return None;
        }
        self.window_mentions.get_mut(&id)?.history.as_mut()
    }

    fn window_history_action(
        &mut self,
        h: AnyWindowHandle,
        key: &std::sync::Weak<()>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let id = h.window_id();
        if w.window_handle() != h
            || !self.has_window(h)
            || self.jump_busy(cx)
            || w.has_active_dialog(cx)
            || self.history_dialog_busy(w)
            || cx.has_active_drag()
            || self.move_progress.is_some()
            || self.tag_filter_composing(Some(id), cx)
        {
            return Err(STALE);
        }
        let r = self.window_mentions.get(&id).ok_or(STALE)?;
        let t = r.source(self, RightTab::History).ok_or(STALE)?;
        if r.index.composing(cx) || r.report_composing(cx) || t.e.read(cx).is_composing() {
            return Err(STALE);
        }
        let editor = t.e.read(cx).committed_text().clone();
        let s = self.history_request(h, key).ok_or(STALE)?;
        if s.preview.as_ref().is_some_and(|p| {
            p.saving || p.right.is_none() && p.editor != editor && p.saved.is_none()
        }) {
            return Err(STALE);
        }
        let list = s.list_visible();
        let expiry_list = s.expiry.is_some() && s.preview.is_none() && !s.loading;
        match action {
            Action::Archive if list => {
                let path = s.path.clone();
                return self.history_archive(path, w, cx);
            }
            Action::Period if list => {
                self.change_setting(settings::Setting::Retention, w, cx)
                    .map_err(|_| "Could not change retention")?;
                cx.notify();
                return Ok(());
            }
            Action::PreviewExpiry | Action::ApplyExpiry | Action::RecoverExpiry => {
                return self.window_expiry_action(h, key, action, cx);
            }
            Action::ExpiryPage(next) if expiry_list => {
                let e = s.expiry.as_mut().ok_or(STALE)?;
                if next && e.start + PAGE < e.plan.entries().len() {
                    e.start += PAGE
                } else if !next && e.start > 0 {
                    e.start = e.start.saturating_sub(PAGE)
                } else {
                    return Err(STALE);
                }
                e.scroll = ScrollHandle::new();
            }
            Action::Back if s.planning_expiry || expiry_list => {
                s.expiry = None;
                s.planning_expiry = false;
                s.loading = false;
            }

            Action::Refresh => {
                self.window_mentions.get_mut(&id).unwrap().history = None;
                self.sync_window_history(h, cx);
                cx.notify();
                return Ok(());
            }
            Action::Back if s.preview.is_some() || s.dates.open => {
                s.preview = None;
                s.loading = false;
                s.error = None;
                if s.dates.open {
                    s.start = 0;
                    s.scroll = ScrollHandle::new();
                    s.dates.open = false;
                }
            }
            Action::Dates if list && s.dates.rows.len() > 1 => {
                s.dates.open = true;
                s.scroll = ScrollHandle::new();
                s.start = 0;
            }
            Action::Day(i) if s.dates.open => {
                s.start = s.dates.rows.get(i).ok_or(STALE)?.first;
                s.scroll = ScrollHandle::new();
                s.dates.open = false;
            }
            Action::List(start)
                if !s.loading && s.expiry.is_none() && s.preview.is_none() && start < s.count() =>
            {
                s.start = start;
                s.scroll = ScrollHandle::new();
            }
            Action::Base(i) if (list || expiry_list) && i.is_none_or(|i| i < s.entries().len()) => {
                if let Some(e) = &mut s.expiry {
                    e.base = i;
                } else {
                    s.base = i;
                }
            }
            Action::Mode(mode) => {
                let p = s
                    .preview
                    .as_mut()
                    .filter(|p| {
                        p.data.is_some() && (mode != HistoryPage::Right || p.right.is_some())
                    })
                    .ok_or(STALE)?;
                p.cursor.switch(mode);
            }
            Action::Page(page) => {
                let p = s.preview.as_mut().ok_or(STALE)?;
                if !p.cursor.set_page(page, p.data.as_ref().ok_or(STALE)?) {
                    return Err(STALE);
                }
            }
            Action::SelectBlock(index) => {
                let p = s.preview.as_mut().ok_or(STALE)?;
                if !p.cursor.select_block(p.data.as_ref().ok_or(STALE)?, index) {
                    return Err(STALE);
                }
            }
            Action::Block(forward) => {
                let p = s.preview.as_mut().ok_or(STALE)?;
                if !p.cursor.jump(p.data.as_ref().ok_or(STALE)?, forward) {
                    return Err(STALE);
                }
            }
            Action::Inspect(left, right) if (list || expiry_list) && right != Some(left) => {
                let entry = s.entries().get(left).ok_or(STALE)?.clone();
                let other = right
                    .map(|i| s.entries().get(i).cloned().ok_or(STALE))
                    .transpose()?;
                if entry.path != s.path
                    || other
                        .as_ref()
                        .is_some_and(|e| e.path != s.path || e.same_entry(&entry))
                {
                    return Err(STALE);
                }
                s.preview = Some(Preview {
                    left: entry.clone(),
                    right: other.clone(),
                    editor: editor.clone(),
                    cursor: crate::conflict::HistoryCursor::new(),
                    data: None,
                    saving: false,
                    saved: None,
                });
                s.loading = true;
                s.error = None;
                s.stamp = Arc::new(());
                let request = Arc::downgrade(&s.stamp);
                let cancel = request.clone();
                let v = self.v.clone();
                let work = cx.background_executor().spawn(async move {
                    let cancelled = || cancel.strong_count() == 0;
                    if cancelled() {
                        return Err("Просмотр закрыт".into());
                    }
                    let snapshot = v.preview_snapshot(&entry.path, &entry)?;
                    if cancelled() {
                        return Err("Просмотр закрыт".into());
                    }
                    let second = other
                        .as_ref()
                        .map(|e| v.preview_snapshot(&entry.path, e))
                        .transpose()?;
                    if cancelled() {
                        return Err("Просмотр закрыт".into());
                    }
                    HistoryPreview::new(snapshot, second, editor.to_string().into(), cancelled)
                        .ok_or_else(|| String::from("Просмотр закрыт"))
                });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |d, cx| {
                        let Some(s) = d.history_request(h, &request) else {
                            return;
                        };
                        s.loading = false;
                        match result {
                            Ok(data) => s.preview.as_mut().unwrap().data = Some(data),
                            Err(e) => s.error = Some(e),
                        }
                        s.stamp = Arc::new(());
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
                return Ok(());
            }
            Action::CopyText(target) => {
                let p = s.preview.as_ref().ok_or(STALE)?;
                p.data
                    .as_ref()
                    .ok_or(STALE)?
                    .copy_text(&p.cursor, target, cx)?;
            }
            Action::Copy => {
                let p = s
                    .preview
                    .as_ref()
                    .filter(|p| p.saved.is_none())
                    .ok_or(STALE)?;
                let snapshot = p
                    .data
                    .as_ref()
                    .and_then(|d| d.copy_source(p.cursor.mode))
                    .ok_or(STALE)?;
                let path = s.path.clone();
                let job = self
                    .start_recovery(move |v| v.restore_preview_prepared(&path, &snapshot), cx)
                    .map_err(|_| "Recovery unavailable")?;
                let s = self
                    .window_mentions
                    .get_mut(&id)
                    .unwrap()
                    .history
                    .as_mut()
                    .unwrap();
                s.preview.as_mut().unwrap().saving = true;
                s.error = None;
                s.stamp = Arc::new(());
                let request = Arc::downgrade(&s.stamp);
                cx.spawn(async move |this, cx| {
                    let Some(result) = job.await else { return };
                    let _ = this.update(cx, |d, cx| {
                        let Some(s) = d.history_request(h, &request) else {
                            return;
                        };
                        let p = s.preview.as_mut().unwrap();
                        p.saving = false;
                        match result {
                            Ok((path, _)) => p.saved = Some(path),
                            Err(e) => s.error = Some(e),
                        }
                        s.stamp = Arc::new(());
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
                return Ok(());
            }
            _ => return Err(STALE),
        }
        s.stamp = Arc::new(());
        cx.notify();
        Ok(())
    }

    pub(super) fn window_history_view(
        &self,
        h: AnyWindowHandle,
        r: &Rail,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let mut body = div().flex().flex_col().min_h_0().flex_1().gap_1();
        let Some(s) = &r.history else {
            return body.child(lang.text("Загрузка…", "Loading…"));
        };
        let hover = self.chrome_hover();
        let button = |id: usize, label: String, action: Action| {
            let key = Arc::downgrade(&s.stamp);
            div()
                .id(("history-action", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .tab_index(0)
                .focus_visible(|d| d.underline())
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .py_1()
                .hover(move |d| d.bg(hover))
                .child(label)
                .on_click(cx.listener(move |d, _, w, cx| {
                    if d.window_history_action(h, &key, action, w, cx).is_err() {
                        d.status = "История изменилась или занята. Обновите список версий.".into();
                        cx.notify();
                    }
                }))
        };
        let mut bar = div().flex().flex_wrap().gap_1();
        if let Some(message) = &s.error {
            body = body.child(div().text_color(self.accent()).child(message.clone()));
        }
        if s.loading {
            body = body.child(lang.text("Загрузка…", "Loading…"));
        }
        if !s.busy() {
            bar = bar.child(button(
                0,
                lang.text("Обновить", "Refresh").into(),
                Action::Refresh,
            ));
        }
        if (s.planning_expiry || s.expiry.is_some() || s.preview.is_some() || s.dates.open)
            && !s.preview.as_ref().is_some_and(|p| p.saving)
        {
            let label = if s.preview.is_some() && s.expiry.is_some() {
                "К плану очистки"
            } else {
                "К списку"
            };
            bar = bar.child(button(1, label.into(), Action::Back));
        }
        if s.loading {
            return body.child(bar);
        }
        let mut rows = div()
            .id(("history-window", r.id()))
            .track_scroll(s.scroll())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let local = self.local_history(h, s, cx);
        if let Some(expiry) = s.expiry.as_ref().filter(|_| s.preview.is_none()) {
            let plan = &expiry.plan;
            let total = plan.entries().len();
            let end = (expiry.start + PAGE).min(total);
            body = body.child(format!(
                "К удалению · {total} версий · {} Б · {}",
                plan.bytes(),
                plan.retention().label()
            ));
            if total > 0 {
                body = body.child("Удаление безвозвратно. Черновики сохранятся.");
                if expiry.start > 0 {
                    bar = bar.child(button(15, "←".into(), Action::ExpiryPage(false)));
                }
                bar = bar.child(format!("{}–{} / {total}", expiry.start + 1, end));
                if end < total {
                    bar = bar.child(button(16, "→".into(), Action::ExpiryPage(true)));
                } else if local && s.can_apply(self.workspace.retention) {
                    bar = bar.child(button(
                        17,
                        format!("Удалить навсегда · {total}"),
                        Action::ApplyExpiry,
                    ));
                }
                if let Some(i) = expiry.base {
                    bar = bar.child(button(
                        18,
                        format!("А · {} ×", plan.entries()[i].local_time()),
                        Action::Base(None),
                    ));
                }
                for i in expiry.start..end {
                    let e = &plan.entries()[i];
                    let id = 20 + i * 2;
                    let mut row = div().flex().items_center().gap_1();
                    if total > 1 {
                        let (key, act) = comparison(expiry.base, i);
                        row = row.child(button(id, key.into(), act));
                    }
                    rows = rows.child(row.child(button(
                        id + 1,
                        format!("{} · {} Б", e.local_time(), e.bytes),
                        Action::Inspect(i, None),
                    )));
                }
            } else {
                body = body.child("Нет версий старше выбранного срока");
            }
        } else if let Some(p) = &s.preview {
            let right = p.right.as_ref().map_or_else(
                || lang.text("Редактор", "Editor").to_string(),
                |item| item.local_time(),
            );
            body = body.child(format!("{} → {}", p.left.local_time(), right));
            if p.saving {
                return body.child(lang.text("Создаём копию…", "Creating a copy…"));
            }
            let Some(data) = &p.data else {
                return body.child(bar);
            };
            let count = data.page_count(p.cursor.mode);
            for (i, (mode, label)) in [
                (HistoryPage::Diff, lang.text("Различия", "Changes")),
                (HistoryPage::Left, lang.text("Текст А", "Text A")),
                (HistoryPage::Right, lang.text("Текст Б", "Text B")),
                (
                    HistoryPage::Blocks,
                    lang.text("Список изменений", "Change list"),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if mode == HistoryPage::Right && p.right.is_none() {
                    continue;
                }
                let title = if p.cursor.mode == mode {
                    format!("✓ {label}")
                } else {
                    label.into()
                };
                bar = bar.child(button(
                    if i == 3 { 23 } else { 2 + i },
                    title,
                    Action::Mode(mode),
                ));
            }
            if let Some(path) = &p.saved {
                body = body.child(format!("{} · {path}", lang.text("Копия", "Copy")));
            } else if data.copy_source(p.cursor.mode).is_some() {
                let label = match (p.right.is_some(), p.cursor.mode) {
                    (true, HistoryPage::Left) => lang.text("Создать копию А", "Create copy of A"),
                    (true, HistoryPage::Right) => lang.text("Создать копию Б", "Create copy of B"),
                    _ => lang.text("Восстановить копию", "Restore as copy"),
                };
                bar = bar.child(button(5, label.into(), Action::Copy));
            }
            if p.cursor.page > 0 {
                bar = bar.child(button(6, "←".into(), Action::Page(p.cursor.page - 1)));
            }
            bar = bar.child(format!("{} / {}", p.cursor.page + 1, count));
            if p.cursor.page + 1 < count {
                bar = bar.child(button(7, "→".into(), Action::Page(p.cursor.page + 1)));
            }
            if let Some(position) = p.cursor.position(data, lang) {
                bar = bar
                    .child(position)
                    .child(button(
                        21,
                        lang.text("↑ Назад", "↑ Previous").into(),
                        Action::Block(false),
                    ))
                    .child(button(
                        22,
                        lang.text("↓ Далее", "↓ Next").into(),
                        Action::Block(true),
                    ));
            }
            if !p.saving {
                for (i, (target, _)) in data.choices(&p.cursor).into_iter().enumerate() {
                    bar = bar.child(button(
                        30 + i,
                        target.label(lang).into(),
                        Action::CopyText(target),
                    ));
                }
            }
            if p.cursor.mode == HistoryPage::Blocks {
                let labels = data.block_labels(&p.cursor);
                if labels.is_empty() {
                    rows = rows.child(lang.text("Текст совпадает", "Identical text"));
                }
                for (n, (i, label)) in labels.into_iter().enumerate() {
                    rows = rows.child(button(200 + n, label, Action::SelectBlock(i)));
                }
                return body.child(bar).child(rows);
            }
            rows = rows.children(
                data.window_lines(p.cursor.mode, p.cursor.page)
                    .into_iter()
                    .map(|(sign, line, block)| {
                        div()
                            .when(p.cursor.highlight(block), |d| {
                                d.border_l_2().border_color(self.accent())
                            })
                            .px_1()
                            .when(sign > 0, |d| d.bg(rgba(0x429e6328)))
                            .when(sign < 0, |d| d.bg(rgba(0xd3505028)))
                            .child(line)
                    }),
            );
        } else {
            if s.list_visible() {
                bar = bar.child(button(
                    19,
                    self.appearance.language.text("Архив…", "Archive…").into(),
                    Action::Archive,
                ));
                bar = bar.child(button(
                    12,
                    format!("Срок в хранилище · {}", self.workspace.retention.label()),
                    Action::Period,
                ));
                if s.interrupted {
                    body = body.child("Очистка была прервана.");
                    if local {
                        bar = bar.child(button(13, "Вернуть снимки".into(), Action::RecoverExpiry));
                    }
                } else if local && s.can_preview(self.workspace.retention) {
                    bar = bar.child(button(
                        14,
                        "Проверить старые версии".into(),
                        Action::PreviewExpiry,
                    ));
                }
                if !local && (s.interrupted || s.can_preview(self.workspace.retention)) {
                    body=body.child("Для очистки или возврата снимков откройте исходную заметку в этом окне и разрешите конфликты.");
                }
            }
            if !s.loading && s.error.is_none() && s.items.is_empty() {
                body = body.child("Сохранённых версий нет");
            }
            if !s.dates.open && s.dates.rows.len() > 1 {
                bar = bar.child(button(8, "По датам".into(), Action::Dates));
            }
            if let Some(base) = s.base
                && !s.dates.open
            {
                bar = bar.child(button(
                    9,
                    format!("А · {} ×", s.items[base].local_time()),
                    Action::Base(None),
                ));
            }
            let end = (s.start + PAGE).min(s.count());
            if s.start > 0 {
                bar = bar.child(button(
                    10,
                    "←".into(),
                    Action::List(s.start.saturating_sub(PAGE)),
                ));
            }
            if end > 0 {
                bar = bar.child(format!("{}–{} / {}", s.start + 1, end, s.count()));
            }
            if end < s.count() {
                bar = bar.child(button(11, "→".into(), Action::List(end)));
            }
            for i in s.start..end {
                let id = 20 + i * 2;
                if s.dates.open {
                    let day = &s.dates.rows[i];
                    rows = rows.child(button(
                        id,
                        format!("{} · {}", day.date, day.count),
                        Action::Day(i),
                    ));
                } else {
                    let item = &s.items[i];
                    let label = item.version_label(lang);
                    let mut row = div().flex().items_center().gap_1();
                    if s.items.len() > 1 {
                        let (key, act) = comparison(s.base, i);
                        row = row.child(button(id, key.into(), act));
                    }
                    rows = rows.child(row.child(button(
                        id + 1,
                        format!("{} · {label} · {} Б", item.local_time(), item.bytes),
                        Action::Inspect(i, None),
                    )));
                }
            }
        }
        body.child(bar).child(rows)
    }
}

impl Desk {
    fn history_dialog_busy(&self, w: &Window) -> bool {
        self.rename.is_some()
            || self.mcp_other_dialog_except_history()
            || self.sidebar.cleanup.is_some()
            || self
                .window_slides
                .contains_key(&w.window_handle().window_id())
    }

    pub(crate) fn validate_window_history(
        &self,
        id: EntityId,
        slot: Option<usize>,
        pop: &Popout,
        w: &Window,
        cx: &App,
    ) -> Result<(), &'static str> {
        let h = w.window_handle();
        let target = slot.map_or(Target::Editor(id), Target::Blank);
        if !self.has_window(h)
            || Target::current(self, h) != Some(target)
            || !target.note(self, h).is_some_and(|(t, _)| {
                t.e.entity_id() == id && !t.opening && !t.e.read(cx).is_composing()
            })
            || pop.field_sheet.is_some()
            || pop.palette.is_some()
            || pop.link_choice.is_some()
            || pop.picture.is_some()
            || pop.blank.quick.is_some()
            || pop.search.input.read(cx).is_composing()
            || pop.blank.input.read(cx).is_composing()
            || self.history_dialog_busy(w)
        {
            return Err("Focus the requested note and finish input first");
        }
        Ok(())
    }

    pub(crate) fn window_history_mcp(
        &mut self,
        session: &mut recovery_panel::RecoverySession,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let h = w.window_handle();
        let r = self
            .window_mentions
            .get(&h.window_id())
            .filter(|r| r.shows(RightTab::History) && self.workspace.recovery_enabled)
            .ok_or("Select History in the requested window")?;
        let t = r.source(self, RightTab::History).ok_or(STALE)?;
        let s = r.history.as_ref().filter(|s| s.matches(t)).ok_or(STALE)?;
        if s.preview.as_ref().is_some_and(|p| {
            p.right.is_none()
                && !p.saving
                && p.saved.is_none()
                && p.editor != *t.e.read(cx).committed_text()
        }) {
            return Err(STALE);
        }
        let local = self.local_history(h, s, cx);
        let policy = self.workspace.retention;
        let companion = r.companion == Some(RightTab::History);
        let token = session.snapshot(
            &s.stamp,
            json!([
                "popout-history",
                s.path,
                s.revision,
                policy,
                local,
                companion,
                r.pinned_to(RightTab::History, s.owner),
                a["view"]
            ]),
            a,
        )?;
        if name == "desktop_recovery_control" {
            let op = a["operation"].as_str().ok_or(STALE)?;
            if matches!(
                op,
                "applyExpiry" | "recoverExpiry" | "previewExpiry" | "archive"
            ) && !a.as_object().is_some_and(|obj| {
                obj.keys().all(|k| {
                    matches!(k.as_str(), "token" | "operation" | "view")
                        || k == "path" && matches!(op, "applyExpiry" | "recoverExpiry")
                        || k == "confirmCount" && op == "applyExpiry"
                })
            }) {
                return Err("Unexpected history argument");
            }
            if s.expiry.is_some()
                && s.preview.is_none()
                && !matches!(
                    op,
                    "scroll"
                        | "applyExpiry"
                        | "back"
                        | "refresh"
                        | "inspect"
                        | "compare"
                        | "setBase"
                        | "clearBase"
                )
            {
                return Err(STALE);
            }
            let number = |key: &str| {
                a[key]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or(STALE)
            };
            if op == "scroll" && !s.busy() {
                if a.get("axis").is_some_and(|axis| axis != "y") {
                    return Err("Use vertical scrolling for the wrapped history panel");
                }
                let scroll = s.scroll();
                let y = px(number("pixels")? as f32).min(scroll.max_offset().y);
                scroll.set_offset(point(px(0.), -y));
                cx.notify();
                return Ok(json!({"dispatched":true}));
            }
            let action = match a["operation"].as_str() {
                Some("archive") if s.list_visible() => Action::Archive,
                Some("refresh") => Action::Refresh,
                Some("previewExpiry") if local && s.can_preview(policy) => Action::PreviewExpiry,
                Some("applyExpiry")
                    if local
                        && s.can_apply(policy)
                        && a["path"] == s.path
                        && s.expiry.as_ref().is_some_and(|e| {
                            a["confirmCount"] == e.plan.entries().len()
                                && session.expiry_reviewed(&e.plan)
                        }) =>
                {
                    Action::ApplyExpiry
                }
                Some("recoverExpiry")
                    if local && s.interrupted && s.list_visible() && a["path"] == s.path =>
                {
                    Action::RecoverExpiry
                }
                Some("dates") => Action::Dates,
                Some("jumpDate") => Action::Day(number("index")?),
                Some("focus") => Action::List(number("index")?),
                Some("setBase") => Action::Base(Some(number("index")?)),
                Some("clearBase") => Action::Base(None),
                Some("inspect") => Action::Inspect(number("index")?, None),
                Some("compare") => Action::Inspect(number("index")?, Some(number("otherIndex")?)),
                Some("page") => Action::Page(number("page")?),
                Some("nextBlock") => Action::Block(true),
                Some("previousBlock") => Action::Block(false),
                Some("blocks") => Action::Mode(HistoryPage::Blocks),
                Some("selectBlock") => {
                    let data = s
                        .preview
                        .as_ref()
                        .and_then(|p| p.data.as_ref())
                        .ok_or(STALE)?;
                    Action::SelectBlock(data.block_arg(a)?)
                }
                Some("diff") => Action::Mode(HistoryPage::Diff),
                Some("text") => Action::Mode(HistoryPage::Left),
                Some("rightText") => Action::Mode(HistoryPage::Right),
                Some("back") => Action::Back,
                Some("copyText") if !s.busy() && a["path"] == s.path => {
                    let p = s.preview.as_ref().ok_or(STALE)?;
                    Action::CopyText(
                        p.data
                            .as_ref()
                            .ok_or(STALE)?
                            .clipboard_target(&p.cursor, a)?,
                    )
                }
                Some("copy") if a["path"] == s.path => Action::Copy,
                _ => return Err("Unsupported window history action or wrong path"),
            };
            let key = Arc::downgrade(&s.stamp);
            self.window_history_action(h, &key, action, w, cx)?;
            if op == "copyText" {
                return Ok(json!({"copied":true}));
            }
            return Ok(json!({"dispatched":true}));
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let mut out = json!({"panel":"history","token":token,"path":s.path,"revision":s.revision,"companion":companion,
            "pinned":r.pinned_to(RightTab::History, s.owner),"interrupted":s.interrupted,"error":s.error,"retention":policy,
            "scrollY":-f32::from(s.scroll().offset().y),"maxScrollY":f32::from(s.scroll().max_offset().y),
            "canOpenArchive":s.list_visible(),"canPreviewExpiry":local && s.can_preview(policy),"canRecoverExpiry":local && s.list_visible() && s.interrupted});
        if let Some(e) = s.expiry.as_ref().filter(|_| s.preview.is_none()) {
            out["baseIndex"] = json!(e.base);
            let page = session.expiry_page(&e.plan, local && s.can_apply(policy), &token, a)?;
            out.as_object_mut()
                .unwrap()
                .extend(page.as_object().unwrap().clone());
            return Ok(out);
        }
        if let Some(p) = &s.preview {
            let mode = match p.cursor.mode {
                HistoryPage::Left => "text",
                HistoryPage::Right => "rightText",
                HistoryPage::Diff => "diff",
                HistoryPage::Blocks => "blocks",
            };
            let phase = if p.saving {
                "writing"
            } else if p.saved.is_some() {
                "saved"
            } else if s.loading {
                "loading"
            } else if p.data.is_none() {
                "error"
            } else {
                "preview"
            };
            let entry = &p.left;
            out["fromExpiry"] = json!(s.expiry.is_some());
            out["phase"] = json!(phase);
            out["mode"] = json!(mode);
            out["page"] = json!(p.cursor.page);
            out["modified"] = json!(entry.local_time());
            out["draft"] = json!(entry.draft);
            out["interrupted"] = json!(entry.interrupted());
            out["bytes"] = json!(entry.bytes);
            out["other"] =
                json!(p.right.as_ref().map(|e| {
                    json!({"modified":e.local_time(),"draft":e.draft,"interrupted":e.interrupted(),"bytes":e.bytes})
                }));
            out["savedPath"] = json!(p.saved);
            if let Some(data) = &p.data {
                out["pages"] = json!(data.page_count(p.cursor.mode));
                if phase == "preview" && data.copy_source(p.cursor.mode).is_some() {
                    out["copyFrom"] = json!(if p.cursor.mode == HistoryPage::Right {
                        "right"
                    } else {
                        "left"
                    });
                }
                data.describe_page(&p.cursor, a, &mut out)?;
            }
        } else {
            if offset > s.count() {
                return Err(STALE);
            }
            let rows=(offset..s.count()).take(limit).map(|index|{
                if s.dates.open {
                    let day=&s.dates.rows[index];
                    json!({"index":index,"date":day.date,"firstIndex":day.first,"count":day.count})
                }else{
                    let item=&s.items[index];
                    json!({"index":index,"path":item.path,"draft":item.draft,"interrupted":item.interrupted(),"modified":item.local_time(),"bytes":item.bytes})
                }
            });
            let (items, next) = crate::mcp_session::record_page(a, offset, s.count(), rows)?;
            out["phase"] = json!(if s.loading {
                "loading"
            } else if s.dates.open {
                "dates"
            } else {
                "list"
            });
            out["total"] = json!(s.count());
            out["firstIndex"] = json!(s.start);
            out["baseIndex"] = json!(s.base);
            out["dateCount"] = json!(s.dates.rows.len());
            out["items"] = json!(items);
            out["nextOffset"] = json!(next);
        }
        Ok(out)
    }
}
