use super::*;
mod mcp;
mod review;
const PAGE: usize = 48;
use std::collections::BTreeSet;
type MoveResult = (Vec<(String, String)>, String, Option<String>);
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
#[derive(Default, PartialEq, Clone)]
pub(crate) struct LayoutImpact {
    pub(crate) named: Vec<String>,
    pub(crate) last: bool,
    pub(crate) recent: bool,
    pub(crate) warning: Option<String>,
}

impl LayoutImpact {
    fn preview(before: &vault::Layouts, plan: &vault::RenamePlan) -> Self {
        Self::for_moves(before, &plan.moves())
    }

    pub(crate) fn for_moves(before: &vault::Layouts, moves: &[(String,String)]) -> Self {
        match before.relocated_paths(moves) {
            Ok(Some(next)) => Self {
                named: next.named.iter()
                    .filter(|(name, layout)| before.named.get(*name) != Some(*layout))
                    .map(|(name, _)| name.clone()).collect(),
                last: before.last != next.last,
                recent: before.recent != next.recent,
                warning: None,
            },
            Ok(None) => Self::default(),
            Err(message) => Self { warning: Some(message), ..Self::default() },
        }
    }
}

pub(super) struct Rename {
    layouts: LayoutImpact,
    pub source: String,
    pub inline: Option<PaneTarget>,
    rev: Revision,
    note: bool,
    group: Option<BTreeSet<String>>,
    review_destination: bool,
    review_page: usize,
    changes: Option<composer::Changes>,
    versions: Option<(usize, usize)>,
    plan_generation: u64,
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
    pub(super) fn begin_rename(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(t) = self.visible_note() else {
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
            layouts: Default::default(),
            source,
            rev,
            note,
            group: None,
            review_destination: false,
            review_page: 0,
            changes: None,
            versions: None,
            plan_generation: 0,
            inline: None,
            input,
            plan: None,
        });
        self.status = "Введите имя или путь от корня хранилища. Esc — отмена".into();
    }
    pub(super) fn begin_entry(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let group = (self.selection.files.len() > 1 && self.selection.files.contains(&path))
            .then(|| self.selection.files.clone());
        self.begin_entry_group(path, group, w, cx)
    }

    pub(super) fn review_window_entry(
        &mut self,
        path: String,
        group: Option<BTreeSet<String>>,
        destination: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rename.is_some() || !self.sync(w, cx) {
            return;
        }
        self.begin_entry_group(path, group, w, cx);
        if let Some(r) = &mut self.rename {
            // Both explorer windows can receive MCP drops. Always review the plan.
            r.review_destination = true;
            if let Some(value) = destination {
                r.input
                    .update(cx, |field, cx| field.set_value(value, w, cx));
                self.plan_move(w, cx);
            }
        }
    }

    fn begin_entry_group(
        &mut self,
        path: String,
        group: Option<BTreeSet<String>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_log = None;
        if let Some(files) = group {
            self.rename_input(
                format!("Выбрано объектов · {}", files.len()),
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
        self.begin_single_entry(path, w, cx)
    }
    // The title always addresses one note, regardless of the file tree selection.
    pub(super) fn rename_title(
        &mut self,
        path: String,
        inline: Option<PaneTarget>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sync(w, cx) && self.v.contains_note(&path) {
            self.move_log = None;
            self.begin_single_entry(path, w, cx);
            if let Some(target) = inline
                && let Some(r) = &mut self.rename
            {
                r.inline = Some(target);
                self.status =
                    "Введите имя без расширения · Enter — продолжить · Esc — отменить".into();
            }
        }
    }
    pub(super) fn title_target(&self, r: &Rename) -> Option<PaneTarget> {
        if r.plan.is_some() || !self.workspace.show_title() || self.graph.is_some() {
            return None;
        }
        let target = r.inline?;
        let visible = match target {
            PaneTarget::Active => {
                !self.special_view()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.n.path == r.source)
            }
            _ => target.pane(self).is_some_and(|p| {
                p.state.selected == r.source
                    && p.file.is_none()
                    && !p.state.empty_tabs.contains(&true)
            }),
        };
        visible.then_some(target)
    }
    fn begin_single_entry(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn browse_destination(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.rename else { return };
        if r.inline.is_some()
            || r.plan.is_some()
            || matches!(r.rev, Revision::Planning)
            || r.input.read(cx).is_composing()
            || self.picker.is_some()
        {
            return;
        }
        let input = r.input.clone();
        let source = r.source.clone();
        input.update(cx, |q, cx| q.focus(w, cx));
        self.start_picker(picker::Mode::Destination { input, source }, w, cx);
    }

    pub(super) fn choose_destination(
        &mut self,
        input: Entity<InputState>,
        folder: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.rename.as_mut().filter(|r| {
            r.input == input && r.plan.is_none() && !matches!(r.rev, Revision::Planning)
        }) else {
            self.dismiss_picker(w, cx);
            return;
        };
        if !folder.is_empty()
            && (!self.v.all_folder_paths().contains(&folder)
                || (r.source.ends_with('/') && folder.starts_with(&r.source))
                || r.group
                    .as_ref()
                    .is_some_and(|g| g.iter().any(|p| p.ends_with('/') && folder.starts_with(p))))
        {
            if let Some(p) = &mut self.picker {
                p.error = "Папка недоступна. Выберите другую папку".into();
            }
            cx.notify();
            return;
        }
        let value = if r.group.is_some() {
            if folder.is_empty() {
                "/".to_owned()
            } else {
                folder
            }
        } else {
            let original = r.source.trim_end_matches('/').rsplit('/').next().unwrap();
            let typed = input.read(cx).value().trim().replace('\\', "/");
            let leaf = typed
                .rsplit('/')
                .next()
                .filter(|s| !matches!(*s, "" | "." | ".."))
                .unwrap_or(original);
            // Preserve the original extension, including notes such as "name.md.md".
            let name = if r.note && leaf == &original[..original.len() - 3] {
                original
            } else {
                leaf
            };
            format!("./{folder}{name}")
        };
        r.review_destination = true;
        self.dismiss_picker(w, cx);
        input.update(cx, |q, cx| {
            q.set_value(value.clone(), w, cx);
            q.focus(w, cx);
            q.set_selected_range(value.len()..value.len(), cx);
        });
        self.status = "Проверьте путь. Enter — показать изменения ссылок".into();
        cx.notify();
    }

    pub(super) fn edit_move(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.rename
            && r.plan.take().is_some()
        {
            r.changes = None;
            r.versions = None;
            r.review_destination = true;
            r.layouts = Default::default();
            if r.inline.take().is_some() && r.note {
                let name = r.input.read(cx).value().trim().to_owned();
                if name.to_ascii_lowercase().ends_with(".md") {
                    let ext = &r.source[r.source.len() - 3..];
                    r.input
                        .update(cx, |q, cx| q.set_value(format!("{name}{ext}"), w, cx));
                }
            }
            r.input.update(cx, |q, cx| q.focus(w, cx));
            self.status = "Измените путь или выберите другую папку".into();
            cx.notify()
        }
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
        if r.inline.is_some() {
            if name.contains('/') || matches!(name.as_str(), "." | "..") {
                self.status = "Введите только имя. Для переноса используйте меню заголовка".into();
                return;
            }
            if r.source
                .rsplit('/')
                .next()
                .is_some_and(|base| base.get(..base.len().saturating_sub(3)) == Some(name.as_str()))
            {
                self.rename = None;
                self.status = "Имя не изменилось".into();
                self.focus_document(w, cx);
                return;
            }
        }
        if !name.contains('/')
            && let Some((folder, _)) = r.source.trim_end_matches('/').rsplit_once('/')
        {
            name = format!("{folder}/{name}")
        }
        if note && (r.inline.is_some() || !name.to_lowercase().ends_with(".md")) {
            name.push_str(&r.source[r.source.len() - 3..])
        }
        let dest = name.strip_prefix("./").unwrap_or(&name);
        let source = r.source.clone();
        let input = r.input.clone();
        let value = input.read(cx).value().to_string();
        let dest = dest.to_owned();
        let v = self.v.clone();
        let layouts = self.layouts.clone();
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
                let impact = result.as_ref().map(|plan| LayoutImpact::preview(&layouts, plan)).unwrap_or_default();
                (rev, result, impact)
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
                        Ok((rev, result, impact)) => {
                            r.rev = Revision::Ready(rev);
                            if input.read(cx).is_composing()
                                || input.read(cx).value().as_ref() != value
                            {
                                s.status =
                                    "Имя изменилось. Нажмите Enter для повторной проверки".into();
                            } else {
                                r.layouts = impact;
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
                let auto = !r.review_destination
                    && self.v.auto_links().unwrap_or(false)
                    && plan.warnings().is_empty()
                    && r.layouts.warning.is_none();
                r.changes = None;
                r.versions = None;
                r.review_page = 0;
                r.plan_generation += 1;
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
        if self.wait_for_recovery(cx) || !self.sync(w, cx) {
            return;
        }
        let Some(p) = self.rename.take().and_then(|r| r.plan) else {
            return;
        };
        let moves = p.moves();
        let message = if moves.len() > 1 {
            format!(
                "Перемещение объектов · {} · Ссылок {}",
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
                    format!("Перемещено объектов · {}", moves.len())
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
                let warning = v.apply_rename_report(p, policy)?;
                Ok((moves, format!("{new} · {report}"), warning))
            },
            w,
            cx,
        )
    }
    pub(super) fn undo_move(
        &mut self,
        expected: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.wait_for_recovery(cx) || !self.sync(w, cx) {
            return;
        }
        self.write_move(
            "Восстановление файлов и ссылок…".into(),
            move |v| {
                let moves = v.undo_moves_checked(expected.as_deref())?;
                let status = if moves.len() > 1 {
                    format!("Перемещение отменено · Объектов {}", moves.len())
                } else {
                    format!("Переименование отменено · {}", moves[0].1)
                };
                Ok((moves, status, None))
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
        let before = self.layouts.clone();
        self.write_vault(
            message,
            move |v| {
                operation(v).map(|result| {
                    // The vault transaction has already committed. Keep any
                    // profile failure separate so undo still refers to that move.
                    let saved = before.relocated_paths(&result.0).and_then(|next| {
                        if let Some(next) = &next {
                            v.save_layouts(&before, next)?;
                        }
                        Ok(next)
                    });
                    (result, before, saved)
                })
            },
            |s, result, w, cx| match result {
                Ok(((moves, status, preference), before, saved)) => {
                    let mut warning = s.moved_many(&moves, true, w, cx);
                    match saved {
                        Ok(Some(next)) if s.layouts == before => s.layouts = next,
                        Ok(Some(_)) => warning.push_str(" · Раскладки изменились во время переноса. Откройте хранилище заново"),
                        Ok(None) => {}
                        Err(e) => warning.push_str(&format!(" · Пути в сохранённых раскладках не обновлены · {e}")),
                    }
                    if let Some(message) = preference {
                        warning.push_str(" · ");
                        warning.push_str(&message);
                    }
                    s.status = format!("{status}{warning}");
                    if let Some(receipt) = &mut s.undo_write
                        && receipt.pending()
                    {
                        receipt.finish(Ok((!warning.is_empty()).then(|| warning.clone())));
                    }
                    if let Some(receipt) = &mut s.rename_write
                        && receipt.pending()
                    {
                        receipt.finish(Ok((!warning.is_empty())
                            .then(|| warning.trim_start_matches(" · ").to_owned())));
                    }
                }
                Err(e) => {
                    if let Some(receipt) = &mut s.rename_write
                        && receipt.pending()
                    {
                        receipt.finish(Err(e.clone()));
                    }
                    if let Some(receipt) = &mut s.undo_write
                        && receipt.pending()
                    {
                        receipt.finish(Err(e.clone()));
                    }
                    s.status = e;
                    s.refresh(cx);
                    s.focus_document(w, cx);
                }
            },
            w,
            cx,
        )
    }

    pub(super) fn write_vault<T: Send + 'static>(
        &mut self,
        message: String,
        operation: impl FnOnce(&mut Vault) -> T + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.move_progress.is_some() {
            return;
        }
        self.log_scan = Arc::default();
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
                    finish(s, result, w, cx);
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
        self.moved_many(&[(old.into(), new.into())], false, w, cx)
    }
    fn moved_many(
        &mut self,
        moves: &[(String, String)],
        relocate_settings: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let warning = self.remap_open_paths(moves, relocate_settings, cx);
        self.reload_after_move(moves, w, cx);
        warning
    }
    pub(super) fn remap_open_paths(
        &mut self,
        moves: &[(String, String)],
        relocate_settings: bool,
        cx: &mut Context<Self>,
    ) -> String {
        let mut next = self.workspace.clone();
        let mut changed = false;
        let mut skipped_rules = 0;
        if relocate_settings {
            changed |= next.journal.relocate_paths(moves);
            changed |= next.relocate_destinations(moves);
            for rule in next.clip_rules.values_mut() {
                let Some(candidate) = rule.relocated(moves) else {
                    continue;
                };
                if candidate
                    .template
                    .as_ref()
                    .is_some_and(|path| path.len() > 4096)
                    || self.v.check_clip_rule(&next.journal, &candidate).is_err()
                {
                    skipped_rules += 1;
                    continue;
                }
                *rule = candidate;
                changed = true;
            }
        }
        self.selection = Default::default();
        self.relocate_window_history(moves, cx);
        self.relocate_media_windows(moves, cx);
        self.relocate_video_pages(moves, cx);
        self.file_openings.retain(|path, _| {
            !moves
                .iter()
                .any(|(old, new)| relocated(path, old, new).is_some())
        });
        for (old, new) in moves {
            for row in self.main_links.iter_mut().chain(
                self.grid
                    .branches
                    .iter_mut()
                    .map(|(_, p)| &mut p.branch_links),
            ) {
                row.file_pins = row
                    .file_pins
                    .iter()
                    .map(|p| relocated(p, old, new).unwrap_or_else(|| p.clone()))
                    .collect();
                for q in row.quick_tabs.values() {
                    q.borrow_mut().relocate(old, new);
                }
            }
            for entry in &mut self.closed {
                entry.relocate(old, new);
            }
            let (old, new) = (old.as_str(), new.as_str());
            for p in self
                .recent_documents
                .iter_mut()
                .chain(self.file_slots.iter_mut().map(|(p, _)| p))
                .chain(self.boards.iter_mut().map(|t| &mut t.path))
                .chain(self.bases.iter_mut().map(|t| &mut t.path))
                .chain(self.board.iter_mut().map(|t| &mut t.path))
                .chain(self.base.iter_mut().map(|t| &mut t.path))
                .chain(self.pdf.active.iter_mut().map(|t| &mut t.path))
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
            for tab in self
                .graph
                .iter_mut()
                .chain(&mut self.graph_tab)
                .chain(&mut self.extra_graphs)
            {
                tab.options.relocate(old, new);
            }
            for link in self.graph_windows.values() {
                link.view.update(cx, |child, cx| {
                    if let Some(graph) = &mut child.graph {
                        graph.options.relocate(old, new);
                        cx.notify();
                    }
                });
            }
            for entry in self.back.iter_mut().chain(&mut self.ahead) {
                let path = entry.path_mut();
                if let Some(next) = relocated(path, old, new) {
                    *path = next
                }
            }
        }
        let mut seen = BTreeSet::new();
        self.recent_documents.retain(|path| seen.insert(path.clone()));
        let mut warning = String::new();
        if changed {
            match self.v.save_workspace(&self.workspace, &next) {
                Ok(()) => self.workspace = next,
                Err(e) => warning = format!(" · Настройки путей или закладки не обновлены · {e}"),
            }
        }
        if skipped_rules > 0 {
            warning.push_str(&format!(
                " · Проверьте правила веб-вырезок в настройках · Не обновлено {skipped_rules}"
            ));
        }
        warning
    }
    pub(super) fn reload_after_move(
        &mut self,
        renamed: &[(String, String)],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for t in self.tabs.iter_mut().chain(self.linked_sources.values_mut()) {
            let path = renamed
                .iter()
                .find_map(|(old, new)| relocated(&t.n.path, old, new));
            let next = match self.v.read(path.as_deref().unwrap_or(&t.n.path)) {
                Ok(n) => n,
                Err(e) => {
                    if let Some(path) = path {
                        t.n.path = path;
                    }
                    t.conflict = Some(e);
                    continue;
                }
            };
            // A detached editor may have received input while the writer ran.
            // Rebase a local edit only when the on-disk text is unchanged.
            if next.text == t.n.text {
                t.n = next;
            } else {
                let target = next.path.clone();
                if let Err(e) = t.install_external(next, w, cx) {
                    t.n.path = target;
                    t.conflict = Some(format!("Не удалось обновить редактор после переноса · {e}"));
                    continue;
                }
            }
            if let Some(tags) = &mut self.tags {
                tags.update_note(&t.n);
            }
        }
        self.refresh_after_move(renamed, w, cx);
    }

    pub(super) fn refresh_after_move(
        &mut self,
        renamed: &[(String, String)],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history = None;

        self.task_trail = Default::default();
        self.offset = 0;
        // Only reveal the destination when the explorer is already visible.
        // Keep a moved folder's own fold state and leave searches untouched.
        let mut target = None;
        if self.left
            && self.workspace.files_enabled
            && !self.bookmarks
            && !self.search_open
            && self.term.is_empty()
        {
            let active = self.active_tree_path();
            let moved = renamed.iter().map(|(_, to)| to);
            if let Some(path) = moved
                .clone()
                .find(|to| Some(to.as_str()) == active)
                .or_else(|| moved.into_iter().next())
            {
                let folded = self.collapsed.contains(path);
                if self.v.expand_tree_path(path, &mut self.collapsed).is_ok() {
                    if path.ends_with('/') {
                        if folded {
                            self.collapsed.insert(path.clone());
                        }
                        self.selection.revealed_folder = Some(path.clone());
                    }
                    target = Some(path.clone());
                }
            }
        }
        self.refresh_at(self.v.clone(), target, cx);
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
        let mut actions = div().flex().flex_wrap().gap_1();
        if let Some(p) = &r.plan {
            panel = panel
                .child(if let Some(group)=&r.group {
                    let roots=p.batch_moves().len();
                    format!("Выбрано · {}   Переместить · {}   Папок · {}   Вложенные объекты переносятся вместе с папками", group.len(),roots,p.batch_moves().filter(|(from,_)|from.ends_with('/')).count())
                } else {
                    format!("{}  →  {}", p.from(), p.to())
                })
                .child(format!(
                    "Обновить ссылки?   Ссылок · {}   Файлов · {}",
                    p.count(),
                    p.files().count()
                ));
            for (kind, from, to) in self.workspace.destination_changes(p) {
                let label = match kind {
                    vault::Destination::Note => "Новые заметки",
                    vault::Destination::Attachment => "Вложения",
                    vault::Destination::Canvas => "Холсты",
                    vault::Destination::Web => "Веб-копии",
                };
                panel = panel.child(div().text_sm().child(format!("{label} · {from} → {to}")));
            }
            let rule_count = self
                .workspace
                .clip_rules
                .values()
                .filter(|rule| rule.planned(p).is_some())
                .count();
            if rule_count > 0 {
                panel = panel.child(div().text_sm().child(format!(
                    "Папки и шаблоны веб-вырезок · Затронуто правил {rule_count} · Обновятся только доступные"
                )));
            }
            let lang = self.appearance.language;
            if let Some(message) = &r.layouts.warning {
                panel = panel.child(div().text_sm().text_color(self.accent()).child(format!(
                    "{} · {message}", lang.text("Раскладки не будут обновлены", "Workspace paths will not be updated")
                )));
            } else if r.layouts.last || r.layouts.recent || !r.layouts.named.is_empty() {
                let mut affected = Vec::new();
                if r.layouts.last { affected.push(lang.text("Последний сеанс", "Last session").to_owned()); }
                if r.layouts.recent { affected.push(lang.text("Недавние документы", "Recent documents").to_owned()); }
                affected.extend(r.layouts.named.iter().map(|name| format!("«{name}»")));
                panel = panel.child(div().id("rename-layouts").text_sm().max_h(px(64.)).overflow_y_scroll()
                    .child(format!("{} · {}", lang.text("Обновить пути", "Update paths"), affected.join(" · "))));
            }
            if (r.changes.is_some() || r.versions.is_some()) && !p.warnings().is_empty() {
                panel = panel.child(div().text_sm().text_color(self.accent()).child(format!(
                    "Предупреждения · {} · Откройте «Все изменения» перед записью",
                    p.warnings().len()
                )));
            }
            if let Some((file, page)) = r.versions
                && let Some(pair) = review::pair(p, file)
            {
                panel = panel.child(self.review_versions(pair, file, page, |id, label, action| {
                    self.rename_review_button(r, id, label, action, cx)
                }));
            } else if let Some(changes) = &r.changes
                && let Some(pair) = review::pair(p, changes.file)
            {
                panel = panel.child(self.review_changes(
                    pair,
                    p.files().len(),
                    changes,
                    |id, label, action| self.rename_review_button(r, id, label, action, cx),
                ));
            } else {
                let warnings = p.warnings();
                let total = review::total(p);
                let start = (r.review_page * PAGE).min(total.saturating_sub(1) / PAGE * PAGE);
                let end = (start + PAGE).min(total);
                let alert = rgb(if self.appearance.light {
                    0x924617
                } else {
                    0xffcc88
                });
                let mut rows = div()
                    .id(("changes", r.review_page))
                    .max_h(px(144.))
                    .overflow_y_scroll();
                // The first page always starts with warnings. Build only visible page rows.
                for message in warnings.iter().skip(start).take(PAGE) {
                    rows = rows.child(div().text_color(alert).child(message.clone()));
                }
                let first_move = start.saturating_sub(warnings.len());
                let last_move = end.saturating_sub(warnings.len());
                for (from, to) in p
                    .batch_moves()
                    .skip(first_move)
                    .take(last_move - first_move)
                {
                    rows = rows.child(div().child(format!("{from} → {to}")));
                }
                let files_at = warnings.len() + p.batch_moves().len();
                for (file, (path, count)) in p
                    .files()
                    .enumerate()
                    .skip(start.saturating_sub(files_at))
                    .take(end.saturating_sub(files_at) - start.saturating_sub(files_at))
                {
                    rows = rows.child(self.rename_review_button(
                        r,
                        ("rename-file", file),
                        format!("Сравнить · {path} · ссылок {count}"),
                        composer::ReviewAction::Open(file),
                        cx,
                    ));
                }
                let details_at = files_at + p.files().len();
                for detail in
                    &p.details()[start.saturating_sub(details_at)..end.saturating_sub(details_at)]
                {
                    rows = rows.child(div().child(detail.clone()));
                }
                if total > PAGE || !warnings.is_empty() {
                    let turn = |label: &'static str, page: usize| {
                        let input = r.input.clone();
                        let generation = r.plan_generation;
                        div()
                            .id(label)
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .bg(self.selected())
                            .child(label)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(r) = s.rename.as_mut().filter(|r| {
                                    r.input == input
                                        && r.plan_generation == generation
                                        && r.plan.is_some()
                                        && r.changes.is_none()
                                        && r.versions.is_none()
                                }) {
                                    r.review_page = page;
                                    cx.notify()
                                }
                            }))
                    };
                    panel = panel.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .when(!warnings.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_color(alert)
                                        .child(format!("Предупреждения · {}", warnings.len())),
                                )
                            })
                            .when(start > 0, |d| {
                                d.child(turn("← Назад", r.review_page.saturating_sub(1)))
                            })
                            .child(format!("{}–{end} из {total}", start + 1))
                            .when(end < total, |d| d.child(turn("Далее →", r.review_page + 1))),
                    );
                }
                panel = panel.child(rows);
            }
            actions = actions.child(self.btn(80084, "Изменить путь".into(), Cmd::EditMove, cx));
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
                actions
                    .child(self.btn(
                        80085,
                        "Выбрать папку   Ctrl+Enter".into(),
                        Cmd::BrowseDestination,
                        cx,
                    ))
                    .child(self.btn(34, "Продолжить   Enter".into(), Cmd::PlanMove, cx))
            };
        }
        panel.child(actions.child(self.btn(35, "Отмена".into(), Cmd::Cancel, cx)))
    }
}
