use super::*;
use crate::composer::{Changes, PART, ReviewAction};
use std::sync::atomic::{AtomicU64, Ordering};
use vault::{UndoPlan, UndoState};

mod mcp;
const PAGE: usize = 32;
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Rename,
    Composition,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::Composition => "composition",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Rename => "Журнал переименования",
            Self::Composition => "Журнал компоновки",
        }
    }
}

pub(super) struct Log {
    id: u64,
    kind: Kind,
    result: Option<vault::Result<UndoPlan>>,
    page: usize,
    changes: Option<Changes>,
    versions: Option<(usize, usize)>,
}

fn total(p: &UndoPlan) -> usize {
    p.warnings.len() + p.moves.len() + p.files.len() + p.details.len()
}
fn file_start(p: &UndoPlan) -> usize {
    p.warnings.len() + p.moves.len()
}

impl Log {
    fn new(kind: Kind) -> Self {
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            kind,
            result: None,
            page: 0,
            changes: None,
            versions: None,
        }
    }
    pub(super) fn loaded(kind: Kind, result: vault::Result<UndoPlan>) -> Self {
        Self {
            result: Some(result),
            ..Self::new(kind)
        }
    }
    fn plan(&self) -> Option<&UndoPlan> {
        self.result.as_ref()?.as_ref().ok()
    }
}

impl Desk {
    pub(super) fn pending_move(&mut self, w: &Window, cx: &mut Context<Self>) {
        let window = w.window_handle();
        let startup = self.daily_pending.then(|| self.workspace.journal.clone());
        self.log_scan = Arc::default();
        let scan = self.log_scan.clone();
        let session = self.vault_session.clone();
        let v = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            let rename = v.interrupted_rename();
            if matches!(rename, Ok(Some(_))) {
                return (Kind::Rename, rename);
            }
            let composition = v.interrupted_composition();
            if matches!(composition, Ok(Some(_))) || rename.is_ok() {
                (Kind::Composition, composition)
            } else {
                (Kind::Rename, rename)
            }
        });
        cx.spawn(async move |this, cx| {
            let (kind, result) = task.await;
            let plan = match result {
                Ok(None) => {
                    if let Some(startup) = startup {
                        let _ = window.update(cx, |_, w, cx| {
                            let _ = this.update(cx, |desk, cx| {
                                if Arc::ptr_eq(&session, &desk.vault_session)
                                    && Arc::ptr_eq(&scan, &desk.log_scan)
                                    && std::mem::take(&mut desk.daily_pending)
                                    && desk.workspace.journal == startup
                                {
                                    desk.open_startup_daily(w, cx);
                                }
                            });
                        });
                    }
                    return;
                }
                Ok(Some(plan)) => Ok(plan),
                Err(message) => Err(message),
            };
            let _ = this.update(cx, |desk, cx| {
                if !Arc::ptr_eq(&session, &desk.vault_session)
                    || !Arc::ptr_eq(&scan, &desk.log_scan)
                    || desk.move_log.is_some()
                    || desk.move_progress.is_some()
                {
                    return;
                }
                desk.daily_pending = false;
                desk.status = if plan.is_err() {
                    format!("{} · Не удалось проверить журнал", kind.title())
                } else {
                    format!(
                        "{} · Операция прервана. Проверьте восстановление",
                        kind.title()
                    )
                };
                desk.move_log = Some(Log::loaded(kind, plan));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_undo_log(&mut self, kind: Kind, w: &mut Window, cx: &mut Context<Self>) {
        if self.move_progress.is_some() || self.rename.is_some() || self.picker.is_some() {
            return;
        }
        self.log_scan = Arc::default();
        let log = Log::new(kind);
        let id = log.id;
        self.move_log = Some(log);
        self.view_focus.focus(w, cx);
        let v = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            match kind {
                Kind::Rename => v.rename_undo_plan(),
                Kind::Composition => v.composition_undo_plan(),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |desk, cx| {
                if let Some(log) = desk.move_log.as_mut().filter(|l| l.id == id) {
                    log.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn undo_from_log(&mut self, kind: Kind, w: &mut Window, cx: &mut Context<Self>) {
        if self.move_progress.is_some() {
            return;
        }
        let expected = if let Some(log) = &self.move_log {
            let Some(plan) = log
                .plan()
                .filter(|p| log.kind == kind && p.state != UndoState::Undone)
            else {
                self.status = "Проверьте открытый журнал перед отменой".into();
                cx.notify();
                return;
            };
            Some(plan.revision.clone())
        } else {
            None
        };
        match kind {
            Kind::Rename => self.undo_move(expected, w, cx),
            Kind::Composition => self.undo_composition(expected, w, cx),
        }
        if self.move_progress.is_some() {
            self.move_log = None
        }
        cx.notify();
    }

    fn show_undo(
        &mut self,
        action: ReviewAction,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let log = self.move_log.as_mut().ok_or("Log closed")?;
        let p = log
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .ok_or("Log not ready")?;
        match action {
            ReviewAction::Summary => {
                log.changes = None;
                log.versions = None;
            }
            ReviewAction::Part(i, page) => {
                let (_, a, b) = p.change(i).ok_or("Unknown file")?;
                if page
                    >= a.unwrap_or_default()
                        .len()
                        .max(b.unwrap_or_default().len())
                        .div_ceil(PART)
                        .max(1)
                {
                    return Err("Unknown page");
                }
                log.versions = Some((i, page));
                log.changes = None;
                log.page = (file_start(p) + i) / PAGE;
            }
            ReviewAction::Open(i) | ReviewAction::Region(i, _, _) => {
                let (index, part) = match action {
                    ReviewAction::Region(_, n, page) => (n, page),
                    _ => (0, 0),
                };
                Changes::show(
                    &mut log.changes,
                    p.change(i),
                    i,
                    index,
                    part,
                    |s| s.move_log.as_mut()?.changes.as_mut(),
                    cx,
                )?;
                log.page = (file_start(p) + i) / PAGE;
                log.versions = None;
            }
            _ => return Err("Unsupported review action"),
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn turn_undo_page(&mut self, forward: bool, file: bool, cx: &mut Context<Self>) {
        let Some(log) = &mut self.move_log else {
            return;
        };
        let Some(p) = log.result.as_ref().and_then(|r| r.as_ref().ok()) else {
            return;
        };
        let step = |at: usize| {
            if forward {
                at + 1
            } else {
                at.saturating_sub(1)
            }
        };
        if file {
            let n = p.files.len();
            if n == 0 {
                return;
            }
            let i = log
                .changes
                .as_ref()
                .map(|c| c.file)
                .or(log.versions.map(|v| v.0))
                .map_or(if forward { 0 } else { n - 1 }, step);
            if i >= n {
                return;
            }
            let action = if log.versions.is_some() {
                ReviewAction::Part(i, 0)
            } else {
                ReviewAction::Open(i)
            };
            let _ = self.show_undo(action, cx);
        } else if let Some((i, page)) = log.versions {
            let _ = self.show_undo(ReviewAction::Part(i, step(page)), cx);
        } else if let Some(changes) = &mut log.changes {
            changes.turn(forward);
        } else {
            log.page = step(log.page).min(total(p).saturating_sub(1) / PAGE);
        }
        cx.notify();
    }

    pub(super) fn undo_log_view(&self, log: &Log, cx: &Context<Self>) -> impl IntoElement {
        let id = log.id;
        let kind = log.kind;
        let mut panel = div()
            .id("rename-report")
            .max_h(px(385.))
            .overflow_y_scroll()
            .bg(self.panel())
            .p_3();
        let mut header = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(kind.title())
            .child(
                div()
                    .id("log-close")
                    .role(Role::Button)
                    .cursor_pointer()
                    .px_2()
                    .child("Закрыть")
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        if desk.move_log.as_ref().is_some_and(|l| l.id == id) {
                            desk.move_log = None;
                            desk.focus_document(w, cx);
                            cx.notify();
                        }
                    })),
            );
        let p = match &log.result {
            None => return panel.child(header).child("Чтение журнала…"),
            Some(Err(message)) => return panel.child(header).child(message.clone()),
            Some(Ok(p)) => p,
        };
        let state = match p.state {
            UndoState::Complete => "Выполнено",
            UndoState::Interrupted => "Прервано · фактические версии могут отличаться",
            UndoState::Undone => "Уже отменено",
        };
        header = header.child(state);
        if p.state != UndoState::Undone && (kind == Kind::Rename || self.workspace.composer) {
            header = header.child(
                div()
                    .id("undo-reviewed")
                    .role(Role::Button)
                    .cursor_pointer()
                    .bg(self.selected())
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(if kind == Kind::Rename {
                        "Отменить перенос"
                    } else {
                        "Отменить компоновку"
                    })
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        if desk.move_log.as_ref().is_some_and(|l| l.id == id) {
                            desk.undo_from_log(kind, w, cx)
                        }
                    })),
            );
        }
        let summary = if kind == Kind::Composition && p.source == p.destination {
            format!(
                "Переименование заголовка · {} · Файлы {} · Предупреждения {}",
                p.source,
                p.files.len(),
                p.warnings.len()
            )
        } else {
            format!(
                "{} → {} · Обратные перемещения {} · Файлы {} · Предупреждения {}",
                p.source,
                p.destination,
                p.moves.len(),
                p.files.len(),
                p.warnings.len()
            )
        };
        panel = panel.child(header).child(div().text_sm().child(summary));
        if p.skipped_links {
            panel = panel.child("Ссылки не менялись. В журнале перечислены предложенные замены.")
        }
        let button = |key: ElementId, label: String, action: ReviewAction| {
            div()
                .id(key)
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .text_sm()
                .text_color(self.accent())
                .py_1()
                .hover(|d| d.underline())
                .child(label)
                .on_click(cx.listener(move |desk, _, _, cx| {
                    if desk.move_log.as_ref().is_some_and(|l| l.id == id) {
                        let _ = desk.show_undo(action, cx);
                    }
                }))
        };
        if log.versions.is_some() || log.changes.is_some() {
            panel = panel.child(
                div()
                    .text_sm()
                    .child("До · результат операции по журналу     После · исходная версия"),
            );
        }
        if let Some((i, page)) = log.versions
            && let Some(pair) = p.change(i)
        {
            return panel.child(
                self.review_versions(pair, i, page, |key, label, a| button(key.into(), label, a)),
            );
        }
        if let Some(c) = &log.changes
            && let Some(pair) = p.change(c.file)
        {
            return panel.child(
                self.review_changes(pair, p.files.len(), c, |key, label, a| {
                    button(key.into(), label, a)
                }),
            );
        }
        let pages = total(p).div_ceil(PAGE).max(1);
        let mut nav = div()
            .flex()
            .gap_2()
            .text_sm()
            .child(format!("Восстановление · {} / {pages}", log.page + 1));
        for (next, label) in [(false, "← Назад"), (true, "Далее →")] {
            if if next {
                log.page + 1 < pages
            } else {
                log.page > 0
            } {
                nav = nav.child(
                    div()
                        .id(label)
                        .role(Role::Button)
                        .cursor_pointer()
                        .text_color(self.accent())
                        .child(label)
                        .on_click(cx.listener(move |desk, _, _, cx| {
                            if desk.move_log.as_ref().is_some_and(|l| {
                                l.id == id && l.versions.is_none() && l.changes.is_none()
                            }) {
                                desk.turn_undo_page(next, false, cx)
                            }
                        })),
                );
            }
        }
        panel = panel.child(nav);
        for n in log.page * PAGE..((log.page + 1) * PAGE).min(total(p)) {
            if let Some(message) = p.warnings.get(n) {
                panel = panel.child(div().text_sm().child(format!("⚠ {message}")));
            } else if let Some((from, to)) = p.moves.get(n - p.warnings.len()) {
                panel = panel.child(div().text_sm().child(format!("Вернуть · {from} → {to}")));
            } else {
                let i = n - file_start(p);
                if let Some(f) = p.files.get(i) {
                    let label = match (&f.published, &f.original) {
                        (None, Some(_)) => "Восстановить",
                        (Some(_), None) => "Удалить созданный файл",
                        _ => "Вернуть содержимое",
                    };
                    panel = panel.child(button(
                        ("log-file", i).into(),
                        format!("{label} · {}", f.path),
                        ReviewAction::Open(i),
                    ));
                } else {
                    panel = panel.child(
                        div()
                            .text_sm()
                            .child(format!("Исходный план · {}", p.details[i - p.files.len()])),
                    );
                }
            }
        }
        panel
    }
}
