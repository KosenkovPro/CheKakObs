use super::*;
use std::collections::BTreeSet;
type MoveResult = (Vec<(String, String)>, String);
use gpui_component::menu::PopupMenu;
use vault::{LinkPolicy, relocated};
pub(super) fn menu_item(
    menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    path: &str,
    cx: &App,
) -> PopupMenu {
    if !desk.upgrade().is_some_and(|s| {
        let s = s.read(cx);
        !s.special_view() && (s.v.movable_entry(path) || s.v.contains_note(path))
    }) {
        return menu;
    }
    let owner = desk.clone();
    let name = path.to_owned();
    let multiple = desk.upgrade().is_some_and(|s| {
        let s = s.read(cx);
        s.selection.files.contains(path) && s.selection.files.len() > 1
    });
    menu.item(
        PopupMenuItem::new(if multiple {
            "Переместить выбранные…"
        } else {
            "Переименовать или переместить…"
        })
        .on_click(move |_, w, cx| {
            let _ = owner.update(cx, |s, cx| s.action(Cmd::RenameEntry(name.clone()), w, cx));
        }),
    )
}
enum Revision {
    Ready(String),
    Loading(gpui::Task<vault::Result<String>>),
    Planning,
}
pub(super) struct Rename {
    pub source: String,
    rev: Revision,
    note: bool,
    group: Option<BTreeSet<String>>,
    pub input: Entity<InputState>,
    pub plan: Option<vault::RenamePlan>,
}
#[cfg(test)]
impl Rename {
    pub fn planning(&self) -> bool {
        matches!(self.rev, Revision::Planning)
    }
}
impl Desk {
    pub(super) fn pending_move(&mut self) {
        if self.v.pending_composition().unwrap_or(false) {
            self.status =
                "Компоновка прервана. Выполните «Отменить последнюю компоновку заметок»".into();
        }
        if self.v.pending_rename().unwrap_or(false) {
            self.status = "Переименование прервано. Проверьте журнал и выполните откат".into();
            self.move_log = self.v.rename_report().ok();
        }
    }
    pub(super) fn begin_rename(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        self.rename_input(t.n.path.clone(), Revision::Ready(t.n.rev.clone()), w, cx);
    }
    fn rename_input(
        &mut self,
        source: String,
        rev: Revision,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = source.trim_end_matches('/').rsplit('/').next().unwrap();
        let note = self.v.contains_note(&source);
        let name = if note { &name[..name.len() - 3] } else { name };
        let input = cx.new(|cx| InputState::new(w, cx));
        input.update(cx, |q, cx| {
            q.set_value(name.to_owned(), w, cx);
            q.focus(w, cx);
            q.select_all(w, cx);
        });
        self.rename = Some(Rename {
            source,
            rev,
            note,
            group: None,
            input,
            plan: None,
        });
        self.status = "Введите имя или путь от корня хранилища. Esc — отмена".into();
    }
    pub(super) fn begin_entry(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        self.move_log = None;
        if self.selection.files.contains(&path) && self.selection.files.len() > 1 {
            let files = self.selection.files.clone();
            self.rename_input(
                format!("Файлов · {}", files.len()),
                Revision::Ready(String::new()),
                w,
                cx,
            );
            let r = self.rename.as_mut().unwrap();
            r.group = Some(files);
            r.input.update(cx, |q, cx| {
                q.set_value("/", w, cx);
                q.select_all(w, cx)
            });
            self.status = "Введите папку назначения или / для корня".into();
            return;
        }
        if let Some(t) = self.tabs.iter().find(|t| t.n.path == path) {
            self.rename_input(path, Revision::Ready(t.n.rev.clone()), w, cx);
            return;
        }
        let v = self.v.clone();
        let source = path.clone();
        let job = cx.background_executor().spawn(async move {
            if v.contains_note(&source) {
                v.read(&source).map(|n| n.rev)
            } else {
                v.entry_revision(&source)
            }
        });
        self.rename_input(path, Revision::Loading(job), w, cx);
    }
    pub(super) fn plan_move(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(r) = &mut self.rename else { return };
        if r.input.read(cx).is_composing()
            || r.plan.is_some()
            || matches!(r.rev, Revision::Planning)
        {
            return;
        }
        let group = r.group.clone();
        let note = r.note;
        let mut name = r.input.read(cx).value().trim().replace('\\', "/");
        if name.is_empty() {
            self.status = "Введите имя".into();
            return;
        }
        if !name.contains('/')
            && let Some((folder, _)) = r.source.trim_end_matches('/').rsplit_once('/')
        {
            name = format!("{folder}/{name}")
        }
        if note && !name.to_lowercase().ends_with(".md") {
            name.push_str(&r.source[r.source.len() - 3..])
        }
        let dest = name.strip_prefix("./").unwrap_or(&name);
        let source = r.source.clone();
        let input = r.input.clone();
        let value = input.read(cx).value().to_string();
        let dest = dest.to_owned();
        let v = self.v.clone();
        let pending = std::mem::replace(&mut r.rev, Revision::Planning);
        self.status = "Проверяю файлы и ссылки…".into();
        let job = cx.background_executor().spawn(async move {
            let initial = match pending {
                Revision::Loading(task) => task.await,
                Revision::Ready(rev) => Ok(rev),
                _ => unreachable!(),
            };
            initial.map(|rev| {
                let result = if let Some(files) = group {
                    let folder = if dest == "/" || dest.is_empty() {
                        String::new()
                    } else if dest.ends_with('/') {
                        dest
                    } else {
                        format!("{dest}/")
                    };
                    v.plan_move_files(&files, &folder)
                } else if note {
                    v.plan_note_rename(&source, &dest, &rev)
                } else {
                    v.plan_entry_rename(&source, &dest, &rev)
                };
                (rev, result)
            })
        });
        let window = w.window_handle();
        cx.spawn_in(w, async move |this, cx| {
            let outcome = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    // Reopening the dialog creates a new entity, even for the same path.
                    let Some(r) = s.rename.as_mut().filter(|r| r.input == input) else {
                        return;
                    };
                    match outcome {
                        Ok((rev, result)) => {
                            r.rev = Revision::Ready(rev);
                            if input.read(cx).is_composing()
                                || input.read(cx).value().as_ref() != value
                            {
                                s.status =
                                    "Имя изменилось. Нажмите Enter для повторной проверки".into();
                            } else {
                                s.preview_move(result, w, cx)
                            }
                        }
                        Err(e) => {
                            s.rename = None;
                            s.status = e;
                            s.focus_document(w, cx)
                        }
                    }
                    cx.notify()
                });
            });
        })
        .detach()
    }
    fn preview_move(
        &mut self,
        result: vault::Result<vault::RenamePlan>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &mut self.rename else { return };
        match result {
            Ok(plan) => {
                let auto = self.v.auto_links().unwrap_or(false) && plan.warnings().is_empty();
                r.plan = Some(plan);
                self.status = "Проверьте изменения ссылок".into();
                if auto {
                    self.commit_move(LinkPolicy::Once, w, cx)
                }
            }
            Err(e) => self.status = e,
        }
    }
    pub(super) fn commit_move(
        &mut self,
        policy: LinkPolicy,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(p) = self.rename.take().and_then(|r| r.plan) else {
            return;
        };
        let moves = p.moves();
        let message = if moves.len() > 1 {
            format!(
                "Перемещение файлов · {} · Ссылок {}",
                moves.len(),
                p.count()
            )
        } else {
            format!(
                "Перемещение · {} → {} · Ссылок {}",
                p.from(),
                p.to(),
                p.count()
            )
        };
        self.write_move(
            message,
            move |v| {
                let new = if moves.len() > 1 {
                    format!("Перемещено файлов · {}", moves.len())
                } else {
                    p.to().to_owned()
                };
                let count = p.count();
                let files = p.files().count();
                let report = if policy == LinkPolicy::Skip {
                    let paths = p.files().map(|(p, _)| p).collect::<Vec<_>>().join(", ");
                    format!("Оставлены прежние ссылки · {count} · {paths}")
                } else {
                    format!("Обновлено ссылок · {count}   Файлов · {files}")
                };
                let status = match v.apply_rename(p, policy) {
                    Ok(()) => format!("{new} · {report}"),
                    // Failure to store the auto-link preference may follow a completed transfer.
                    Err(e)
                        if moves.iter().all(|(old, new)| {
                            (!v.contains_note(old) && v.contains_note(new))
                                || (!v.movable_entry(old) && v.movable_entry(new))
                        }) =>
                    {
                        e
                    }
                    Err(e) => return Err(e),
                };
                Ok((moves, status))
            },
            w,
            cx,
        )
    }
    pub(super) fn undo_move(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        self.write_move(
            "Восстановление файлов и ссылок…".into(),
            |v| {
                let moves = v.undo_moves()?;
                let status = if moves.len() > 1 {
                    format!("Перемещение отменено · Файлов {}", moves.len())
                } else {
                    format!("Переименование отменено · {}", moves[0].1)
                };
                Ok((moves, status))
            },
            w,
            cx,
        )
    }
    fn write_move(
        &mut self,
        message: String,
        operation: impl FnOnce(&mut Vault) -> vault::Result<MoveResult> + Send + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review.is_some() || self.tabs.iter().any(|t| t.conflict.is_some()) {
            self.status = "Сначала разрешите конфликт заметки".into();
            return;
        }
        self.move_progress = Some(message);
        self.view_focus.focus(w, cx);
        cx.notify();
        // Keep the published index stable until the transaction has finished.
        let vault = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            let mut next = (*vault).clone();
            let result = operation(&mut next);
            (next, result)
        });
        let window = w.window_handle();
        cx.spawn_in(w, async move |this, cx| {
            let (next, result) = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    s.move_progress = None;
                    s.v = Arc::new(next);
                    match result {
                        Ok((moves, status)) => {
                            let warning = s.moved_many(&moves, w, cx);
                            s.status = format!("{status}{warning}");
                        }
                        Err(e) => {
                            s.status = e;
                            s.refresh(cx);
                            s.focus_document(w, cx);
                        }
                    }
                    cx.notify()
                });
            });
        })
        .detach()
    }
    pub(super) fn moved(
        &mut self,
        old: &str,
        new: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.moved_many(&[(old.into(), new.into())], w, cx)
    }
    fn moved_many(
        &mut self,
        moves: &[(String, String)],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let mut next = self.workspace.clone();
        let mut changed = false;
        self.selection = Default::default();
        for (old, new) in moves {
            let (old, new) = (old.as_str(), new.as_str());
            for p in self
                .recent_documents
                .iter_mut()
                .chain(self.pdf.tabs.iter_mut().map(|t| &mut t.path))
                .chain(self.zoom.iter_mut())
            {
                if let Some(next) = relocated(p, old, new) {
                    *p = next
                }
            }
            self.collapsed = self
                .collapsed
                .iter()
                .map(|p| relocated(p, old, new).unwrap_or_else(|| p.clone()))
                .collect();

            for p in self
                .split
                .iter_mut()
                .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
            {
                p.state.rename(old, new);
            }
            changed |= self.workspace.bookmarks_enabled && next.relocate_bookmarks(old, new);
            if self.tabs.iter().any(|t| t.n.path == new)
                && self.tabs.iter().any(|t| t.n.path == old)
            {
                let i = self.tabs.iter().position(|t| t.n.path == old).unwrap();
                let removed_active = self.active == i;
                self.tabs.remove(i);
                if removed_active {
                    self.active = self.tabs.iter().position(|t| t.n.path == new).unwrap()
                } else if self.active > i {
                    self.active -= 1
                }
            }
            if let Some(tab) = &mut self.graph_tab
                && let Some(next) = tab
                    .options
                    .local
                    .as_ref()
                    .and_then(|p| relocated(p, old, new))
            {
                tab.options.local = Some(next)
            }
            for entry in self.back.iter_mut().chain(&mut self.ahead) {
                let path = entry.path_mut();
                if let Some(next) = relocated(path, old, new) {
                    *path = next
                }
            }
        }
        let mut warning = String::new();
        if changed {
            match self.v.save_workspace(&self.workspace, &next) {
                Ok(()) => self.workspace = next,
                Err(e) => warning = format!(" · Закладки не обновлены · {e}"),
            }
        }
        self.reload_after_move(moves, w, cx);
        warning
    }
    pub(super) fn reload_after_move(
        &mut self,
        renamed: &[(String, String)],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for t in &mut self.tabs {
            let path = renamed
                .iter()
                .find_map(|(old, new)| relocated(&t.n.path, old, new));
            if let Ok(n) = self.v.read(path.as_deref().unwrap_or(&t.n.path)) {
                // A delayed editor callback or a detached window may have changed
                // the buffer while the writer was active. Never replace those edits.
                let editor = t.e.read(cx);
                let dirty = editor.is_composing() || editor.value().as_ref() != t.n.text;
                if dirty && n.text != t.n.text {
                    t.n.path = n.path;
                    t.conflict = Some("Заметка изменилась во время переноса".into());
                    continue;
                }
                if n.text != t.n.text {
                    let reload = |window: &mut Window, app: &mut App| {
                        t.e.update(app, |e, cx| {
                            reload::replace(e, &t.n.text, &n.text, window, cx)
                        })
                    };
                    if let Some(handle) = t.popout {
                        if handle.update(cx, |_, other, cx| reload(other, cx)).is_err() {
                            reload(w, cx);
                        }
                    } else {
                        reload(w, cx)
                    }
                }
                t.n = n;
            }
        }
        self.history = None;

        self.undo_task = None;
        self.redo_task = None;
        self.offset = 0;
        self.refresh(cx);
        self.reload_page(cx);
        self.focus_document(w, cx);
    }
    pub(super) fn rename_view(&self, r: &Rename, cx: &Context<Self>) -> impl IntoElement {
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .p_3()
            .gap_1()
            .bg(self.panel());
        let mut actions = div().flex().gap_1();
        if let Some(p) = &r.plan {
            panel = panel
                .child(if r.group.is_some() {
                    r.source.clone()
                } else {
                    format!("{}  →  {}", p.from(), p.to())
                })
                .child(format!(
                    "Обновить ссылки?   Ссылок · {}   Файлов · {}",
                    p.count(),
                    p.files().count()
                ));
            let mut rows = div().id("changes").max_h(px(124.)).overflow_y_scroll();
            if r.group.is_some() {
                for (from, to) in p.moves() {
                    rows = rows.child(div().child(format!("{from} → {to}")))
                }
            }
            for detail in p.details() {
                rows = rows.child(div().child(detail.clone()))
            }
            for warning in p.warnings() {
                rows = rows.child(
                    div()
                        .text_color(rgb(if self.appearance.light {
                            0x924617
                        } else {
                            0xffcc88
                        }))
                        .child(warning.clone()),
                )
            }
            panel = panel.child(rows);
            for (id, label, policy) in [
                (31, "Только сейчас", LinkPolicy::Once),
                (32, "Всегда обновлять", LinkPolicy::Always),
                (33, "Не обновлять", LinkPolicy::Skip),
            ] {
                actions = actions.child(self.btn(id, label.into(), Cmd::ApplyMove(policy), cx))
            }
        } else {
            panel = panel
                .child(if r.group.is_some() {
                    format!("{} · Папка назначения", r.source)
                } else {
                    format!("Переименовать или переместить · {}", r.source)
                })
                .child(Input::new(&r.input));
            actions = if matches!(r.rev, Revision::Planning) {
                actions.child("Проверяю файлы и ссылки…")
            } else {
                actions.child(self.btn(34, "Продолжить   Enter".into(), Cmd::PlanMove, cx))
            };
        }
        panel.child(actions.child(self.btn(35, "Отмена".into(), Cmd::Cancel, cx)))
    }
}
