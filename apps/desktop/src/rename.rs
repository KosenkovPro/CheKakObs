use super::*;
mod conflicts;
mod mcp;
mod review;
const PAGE: usize = 48;
use std::collections::BTreeSet;
type MoveResult = (
    Vec<(String, String)>,
    String,
    Option<String>,
    BTreeSet<String>,
);
use gpui_component::menu::PopupMenu;
use vault::{LinkPolicy, relocated};
// A destination viewer can outlive a removed file, even when the source
// has no open tab. Apply the same rule to forward and inverse moves.
fn occupies_destination(path: &str, moves: &[(String, String)]) -> bool {
    moves
        .iter()
        .any(|(old, new)| old != new && relocated(path, new, old).is_some())
}

pub(super) fn menu_item(
    menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    path: &str,
    cx: &App,
) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    let lang = s.appearance.language;
    if !s.can_move_tree() || !s.v.movable_entry(path) {
        return menu;
    }
    let item = |label: &'static str, browse: bool| {
        let owner = desk.clone();
        let name = path.to_owned();
        let source = Arc::downgrade(&s.v);
        PopupMenuItem::new(label).on_click(move |_, w, cx| {
            let _ = owner.update(cx, |s, cx| {
                // Multiple rows use tree_menu::file_items. Never promote a stale
                // single-folder action to a batch after a selection change.
                if !source.ptr_eq(&Arc::downgrade(&s.v))
                    || !s.term.is_empty()
                    || !s.tree_rows_current()
                    || !tree_selection::selectable(&s.v, &name, &s.collapsed)
                    || (s.selection.files.contains(&name) && s.selection.files.len() > 1)
                    || !s.can_move_tree()
                    || !s.v.movable_entry(&name)
                    || s.mcp_dialog_open()
                    || s.jump_busy(cx)
                {
                    return;
                }
                if browse {
                    s.review_folder_picker(name.clone(), None, w, cx);
                } else {
                    s.action(Cmd::RenameEntry(name.clone()), w, cx);
                }
            });
        })
    };
    menu.item(item(
        lang.text("Переименовать папку…", "Rename folder…"),
        false,
    ))
    .item(item(
        lang.text("Переместить папку в…", "Move folder to…"),
        true,
    ))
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
    pub(crate) bookmark_warning: Option<String>,
}

impl LayoutImpact {
    fn preview(
        before: &vault::Layouts,
        workspace: &vault::Workspace,
        plan: &vault::RenamePlan,
    ) -> Self {
        let moves = plan.moves();
        let mut impact = Self::for_moves(before, &moves);
        impact.bookmark_warning = workspace.bookmark_move_warning(&moves);
        impact
    }

    pub(crate) fn for_moves(before: &vault::Layouts, moves: &[(String, String)]) -> Self {
        match before.relocated_paths(moves) {
            Ok(Some(next)) => Self {
                named: next
                    .named
                    .iter()
                    .filter(|(name, layout)| before.named.get(*name) != Some(*layout))
                    .map(|(name, _)| name.clone())
                    .collect(),
                last: before.last != next.last,
                recent: before.recent != next.recent,
                warning: None,
                bookmark_warning: None,
            },
            Ok(None) => Self::default(),
            Err(message) => Self {
                warning: Some(message),
                ..Self::default()
            },
        }
    }
}

pub(super) enum TitleTarget {
    Group(PaneTarget),
    Window(AnyWindowHandle, EntityId, Entity<InputState>),
    // Keep basename-only semantics when handing a detached draft to the owner.
    Submitted,
}

pub(super) struct Rename {
    layouts: LayoutImpact,
    pub source: String,
    pub inline: Option<TitleTarget>,
    rev: Revision,
    note: bool,
    group: Option<BTreeSet<String>>,
    roots: std::collections::BTreeMap<String, usize>,
    selection_page: Option<usize>,
    omitted: std::collections::BTreeMap<String, Vec<String>>,
    review_destination: bool,
    review_page: usize,
    changes: Option<composer::Changes>,
    versions: Option<(usize, usize)>,
    plan_generation: u64,
    rejected_write: Option<String>,
    reviewed_input: Option<gpui_component::input::Rope>,
    conflicts: Option<conflicts::Report>,
    pub input: Entity<InputState>,
    pub plan: Option<vault::RenamePlan>,
}
impl Rename {
    fn discard_review(&mut self) {
        self.plan = None;
        self.reviewed_input = None;
        self.review_destination = true;
        self.plan_generation += 1;
        self.changes = None;
        self.versions = None;
        self.layouts = Default::default();
        self.review_page = 0;
        self.conflicts = None;
    }

    pub(super) fn window_title(&self) -> Option<(AnyWindowHandle, EntityId, &Entity<InputState>)> {
        match &self.inline {
            Some(TitleTarget::Window(h, id, input)) => Some((*h, *id, input)),
            _ => None,
        }
    }

    pub(super) fn active_input(&self) -> &Entity<InputState> {
        self.window_title()
            .map_or(&self.input, |(_, _, field)| field)
    }

    fn transfer_title(&mut self, w: &mut Window, cx: &mut App) {
        let Some((_, _, field)) = self.window_title() else {
            return;
        };
        let field = field.clone();
        // A window can disappear mid-composition. Never turn its provisional
        // IME candidate into a destination for a later rename.
        let name = field.read(cx).committed_text().to_string();
        self.inline = Some(TitleTarget::Submitted);
        self.review_destination = true;
        field.update(cx, |previous, cx| {
            self.input.update(cx, |q, cx| {
                q.set_value(name, w, cx);
                q.adopt_field_history(previous, cx);
                q.focus(w, cx);
            });
        });
    }
}

#[cfg(test)]
impl Rename {
    pub fn planning(&self) -> bool {
        matches!(self.rev, Revision::Planning)
    }
}
impl Desk {
    pub(super) fn can_move_tree(&self) -> bool {
        self.file_host.is_none() && self.graph.is_none() && self.move_progress.is_none()
    }

    pub(super) fn begin_rename(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(t) = self.visible_note() else {
            return;
        };
        self.rename_input(t.n.path.clone(), Revision::Ready(t.n.rev.clone()), w, cx);
    }
    pub(super) fn review_kanban_move(
        &mut self,
        request: vault::bases::KanbanMove,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_move_tree()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !self.sync(w, cx)
        {
            return false;
        }
        let path = request.path().to_owned();
        let dest = request.destination().to_owned();
        let v = self.v.clone();
        let job = cx
            .background_executor()
            .spawn(async move { request.revision(&v) });
        self.rename_input(path, Revision::Loading(job), w, cx);
        if let Some(r) = &mut self.rename {
            // Moving a Kanban card only requests a review, even with auto-links enabled.
            r.review_destination = true;
            r.input
                .update(cx, |q, cx| q.set_value(format!("./{dest}"), w, cx));
            self.plan_move(w, cx);
            return true;
        }
        false
    }

    fn rename_input(
        &mut self,
        source: String,
        rev: Revision,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mount_rename_input(source, rev, true, w, cx);
    }

    fn mount_rename_input(
        &mut self,
        source: String,
        rev: Revision,
        focus: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = source.trim_end_matches('/').rsplit('/').next().unwrap();
        let note = self.v.contains_note(&source);
        let name = if note { &name[..name.len() - 3] } else { name };
        let input = cx.new(|cx| InputState::new(w, cx));
        input.update(cx, |q, cx| {
            q.set_value(name.to_owned(), w, cx);
            if focus {
                q.focus(w, cx);
                q.select_all(w, cx);
            }
        });
        self.rename = Some(Rename {
            layouts: Default::default(),
            source,
            rev,
            note,
            group: None,
            roots: Default::default(),
            selection_page: Some(0),
            omitted: Default::default(),
            review_destination: false,
            review_page: 0,
            changes: None,
            versions: None,
            plan_generation: 0,
            rejected_write: None,
            reviewed_input: None,
            conflicts: None,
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

    pub(super) fn review_folder_picker(
        &mut self,
        path: String,
        group: Option<BTreeSet<String>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.rename.is_some() || self.picker.is_some() || !self.can_move_tree() {
            return false;
        }
        self.review_window_entry(path, group, None, w, cx);
        if self.rename.is_none() {
            return false;
        }
        self.browse_destination(w, cx);
        cx.notify();
        self.picker.is_some()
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
            r.rebuild_roots();
            r.review_destination = true;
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
        inline: Option<TitleTarget>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.rename.is_some() {
            return false;
        }
        if self.sync(w, cx) && self.v.contains_note(&path) {
            self.move_log = None;
            if let Some(TitleTarget::Window(child, id, _)) = &inline {
                let Some(tab) = self.tabs.iter().find(|t| {
                    t.e.entity_id() == *id
                        && t.in_window(*child)
                        && t.n.path == path
                        && !t.opening
                        && t.conflict.is_none()
                }) else {
                    return false;
                };
                self.mount_rename_input(
                    path.clone(),
                    Revision::Ready(tab.n.rev.clone()),
                    false,
                    w,
                    cx,
                );
            } else {
                self.begin_single_entry(path.clone(), w, cx);
            }
            if !self
                .rename
                .as_ref()
                .is_some_and(|r| r.source == path && r.group.is_none())
            {
                return false;
            }
            if let Some(target) = inline
                && let Some(r) = &mut self.rename
            {
                r.inline = Some(target);
                self.status = self
                    .appearance
                    .language
                    .text(
                        "Введите имя без расширения · Enter — продолжить · Esc — отменить",
                        "Enter a name without the extension · Enter to continue · Esc to cancel",
                    )
                    .into();
            }
            return true;
        }
        false
    }
    pub(super) fn restore_title_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.rename else { return };
        let Some((child, id, _)) = r.window_title() else {
            return;
        };
        if self.workspace.show_title()
            && self.has_window(child)
            && self.selected_window_note(child).is_some_and(|(t, visit)| {
                visit.is_none() && t.e.entity_id() == id && t.n.path == r.source
            })
        {
            return;
        }
        // No write or plan on a tab switch. Keep the text attached to its original path.
        self.rename.as_mut().unwrap().transfer_title(w, cx);
    }

    pub(super) fn title_target(&self, r: &Rename) -> Option<PaneTarget> {
        if r.plan.is_some() || !self.workspace.show_title() || self.graph.is_some() {
            return None;
        }
        let TitleTarget::Group(target) = *r.inline.as_ref()? else {
            return None;
        };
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
        let excluded = r
            .group
            .iter()
            .flatten()
            .chain(r.group.is_none().then_some(&r.source))
            .filter(|path| path.ends_with('/'))
            .cloned()
            .collect();
        self.start_picker(
            picker::Mode::Destination {
                input,
                excluded: Arc::new(excluded),
            },
            w,
            cx,
        );
    }

    pub(crate) fn destination_value(
        &self,
        p: &picker::Picker,
        folder: &str,
        cx: &App,
    ) -> Option<String> {
        let picker::Mode::Destination { input, excluded } = &p.mode else {
            return None;
        };
        if !folder.is_empty()
            && (!self.v.all_folder_paths().contains(folder)
                || folder
                    .match_indices('/')
                    .any(|(i, _)| excluded.contains(&folder[..=i])))
        {
            return None;
        }
        if p.choosing_creation_folder() {
            return p.creation_folder_value(folder, cx);
        }
        let r = self.rename.as_ref().filter(|r| {
            &r.input == input
                && r.plan.is_none()
                && r.inline.is_none()
                && !matches!(r.rev, Revision::Planning)
                && !input.read(cx).is_composing()
        })?;
        let value = if r.group.is_some() {
            if folder.is_empty() {
                "/".to_owned()
            } else {
                folder.to_owned()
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
        Some(value)
    }

    pub(crate) fn choose_destination(
        &mut self,
        folder: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        let p = self.picker.as_ref().ok_or("Picker closed")?;
        let Some(value) = self.destination_value(p, folder, cx) else {
            if let Some(p) = &mut self.picker {
                p.error = self
                    .appearance
                    .language
                    .text(
                        "Папка недоступна. Выберите другую папку",
                        "Folder unavailable. Choose another folder",
                    )
                    .into();
            }
            cx.notify();
            return Err("Selection changed. Refresh the folder picker.");
        };
        if p.choosing_creation_folder() {
            self.return_to_creation(Some(folder), w, cx)?;
        } else {
            let r = self.rename.as_mut().ok_or("Rename dialog closed")?;
            r.review_destination = true;
            let input = r.input.clone();
            self.dismiss_picker(w, cx);
            input.update(cx, |q, cx| {
                q.replace_all(value.clone(), w, cx);
                q.focus(w, cx);
                q.set_selected_range(value.len()..value.len(), cx);
            });
            self.status = self
                .appearance
                .language
                .text(
                    "Проверьте путь. Enter — показать изменения ссылок",
                    "Check the path. Press Enter to review link changes",
                )
                .into();
            cx.notify();
        }
        Ok(value)
    }

    pub(super) fn refresh_move(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rename.as_mut() else {
            return;
        };
        if r.plan.is_none() || r.input.read(cx).is_composing() {
            return;
        }
        r.discard_review();
        self.plan_move(w, cx);
        cx.notify();
    }

    pub(super) fn edit_move(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.rename
            && r.plan.is_some()
        {
            r.discard_review();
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
        if r.active_input().read(cx).is_composing()
            || r.plan.is_some()
            || matches!(r.rev, Revision::Planning)
        {
            return;
        }
        if r.window_title().is_some() {
            r.transfer_title(w, cx);
            w.activate_window();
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
        let requested = input.read(cx).text().clone();
        let dest = dest.to_owned();
        let v = self.v.clone();
        let layouts = self.layouts.clone();
        let workspace = self.workspace.clone();
        r.conflicts = None;
        r.review_page = 0;
        r.rejected_write = None;
        r.plan_generation += 1;
        let pending = std::mem::replace(&mut r.rev, Revision::Planning);
        self.status = "Проверяю файлы и ссылки…".into();
        let job = cx.background_executor().spawn(async move {
            let initial = match pending {
                Revision::Loading(task) => task.await,
                Revision::Ready(rev) => Ok(rev),
                _ => unreachable!(),
            };
            initial.map(|rev| {
                let (result, conflicts) = if let Some(files) = group {
                    let folder = if dest == "/" || dest.is_empty() {
                        String::new()
                    } else if dest.ends_with('/') {
                        dest
                    } else {
                        format!("{dest}/")
                    };
                    v.review_move_files(&files, &folder)
                } else if note {
                    (v.plan_note_rename(&source, &dest, &rev), Vec::new())
                } else {
                    (v.plan_entry_rename(&source, &dest, &rev), Vec::new())
                };
                let impact = result
                    .as_ref()
                    .map(|plan| LayoutImpact::preview(&layouts, &workspace, plan))
                    .unwrap_or_default();
                (rev, result, impact, conflicts)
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
                        Ok((rev, result, impact, conflicts)) => {
                            r.rev = Revision::Ready(rev);
                            if input.read(cx).is_composing()
                                || !ropey::extra::esoterica::ropes_are_instances(
                                    input.read(cx).text(),
                                    &requested,
                                )
                            {
                                s.status =
                                    "Имя изменилось. Нажмите Enter для повторной проверки".into();
                            } else {
                                r.layouts = impact;
                                if !conflicts.is_empty() {
                                    r.selection_page = None;
                                    r.set_move_conflicts(requested, conflicts);
                                }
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
                    && r.layouts.warning.is_none()
                    && r.layouts.bookmark_warning.is_none();
                r.changes = None;
                r.versions = None;
                r.review_page = 0;
                r.plan_generation += 1;
                r.reviewed_input = Some(r.input.read(cx).text().clone());
                r.plan = Some(plan);
                self.status = "Проверьте изменения ссылок".into();
                if auto {
                    self.start_reviewed_move(LinkPolicy::Once, true, w, cx)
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
        self.start_reviewed_move(policy, false, w, cx)
    }

    fn start_reviewed_move(
        &mut self,
        policy: LinkPolicy,
        automatic: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.wait_for_recovery(cx) || !self.sync(w, cx) {
            return;
        }
        let Some(r) = self.rename.as_ref() else {
            return;
        };
        if r.plan.is_none() || self.move_progress.is_some() || r.input.read(cx).is_composing() {
            return;
        }
        if self.review.is_some() || self.tabs.iter().any(|t| t.conflict.is_some()) {
            self.status = "Сначала разрешите конфликт заметки".into();
            cx.notify();
            return;
        }
        if !r.reviewed_input.as_ref().is_some_and(|snapshot| {
            ropey::extra::esoterica::ropes_are_instances(r.input.read(cx).text(), snapshot)
        }) {
            self.refresh_move(w, cx);
            return;
        }
        let moves = r.plan.as_ref().unwrap().moves();
        let occupied = self
            .file_items()
            .into_iter()
            .map(|(p, _)| p)
            .chain(
                self.tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .map(|t| t.n.path.as_str()),
            )
            .chain(self.files_out.keys().map(String::as_str))
            .chain(self.file_openings.keys().map(String::as_str))
            .find(|path| occupies_destination(path, &moves))
            .map(str::to_owned);
        if let Some(path) = occupied {
            self.status = format!("Закройте вкладку назначения «{path}» перед переносом");
            cx.notify();
            return;
        }
        if !self.guard_move_windows(Some(&moves), cx) {
            return;
        }
        let mut draft = self.rename.take().unwrap();
        let p = draft.plan.take().unwrap();
        draft.discard_review();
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
            Some(draft),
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
                let changes = if policy == LinkPolicy::Skip {
                    BTreeSet::new()
                } else {
                    p.rewritten_paths()
                };
                let warning = if automatic {
                    v.apply_automatic_rename(p)?
                } else {
                    v.apply_reviewed_rename(p, policy)?
                };
                Ok((moves, format!("{new} · {report}"), warning, changes))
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
        if !self.guard_move_windows(None, cx) {
            return;
        }
        let open: BTreeSet<_> = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .map(|t| t.n.path.clone())
            .chain(self.file_items().into_iter().map(|(p, _)| p.to_owned()))
            .chain(self.files_out.keys().cloned())
            .chain(self.file_openings.keys().cloned())
            .collect();
        let protected: BTreeSet<_> = self
            .linked_sources
            .values()
            .filter(|t| {
                t.conflict.is_some() || t.e.read(cx).is_composing() || t.committed_dirty(cx)
            })
            .map(|t| t.n.path.clone())
            .collect();
        self.write_move(
            "Восстановление файлов и ссылок…".into(),
            None,
            move |v| {
                let (moves, changes) = v
                    .undo_moves_guarded(expected.as_deref(), |moves| {
                        if let Some(path) = open.iter().find(|p| occupies_destination(p, moves)) {
                            return Err(format!(
                                "Закройте вкладку назначения «{path}» перед отменой"
                            ));
                        }
                        for path in &protected {
                            if moves
                                .iter()
                                .any(|(old, new)| relocated(path, old, new).is_some())
                            {
                                return Err(format!(
                                    "Сначала проверьте связанную заметку «{path}»"
                                ));
                            }
                        }
                        Ok(())
                    })
                    .map_err(vault::RenameFailure::Transaction)?;
                let status = if moves.is_empty() {
                    "Подготовка отменена без изменения файлов".into()
                } else if moves.len() > 1 {
                    format!("Перемещение отменено · Объектов {}", moves.len())
                } else {
                    format!("Переименование отменено · {}", moves[0].1)
                };
                Ok((moves, status, None, changes))
            },
            w,
            cx,
        )
    }
    fn guard_move_windows(
        &mut self,
        moves: Option<&[(String, String)]>,
        cx: &mut Context<Self>,
    ) -> bool {
        // Linked readers can outlive the writable tab. A move must not
        // detach their only checkpoint while a conflict is unresolved.
        if let Some(tab) = self.linked_sources.values().find(|t| {
            (t.conflict.is_some() || t.e.read(cx).is_composing() || t.committed_dirty(cx))
                && moves.is_some_and(|roots| {
                    roots
                        .iter()
                        .any(|(old, new)| relocated(&t.n.path, old, new).is_some())
                })
        }) {
            self.status = format!("Сначала проверьте связанную заметку «{}»", tab.n.path);
            cx.notify();
            return false;
        }
        let pending = |desk: &Desk| {
            let path = desk
                .board
                .as_ref()
                .map(|v| &v.path)
                .or_else(|| desk.base.as_ref().map(|v| &v.path))?;
            if moves.is_some_and(|roots| {
                !roots
                    .iter()
                    .any(|(old, new)| relocated(path, old, new).is_some())
            }) {
                return None;
            }
            (desk.board_move_pending() || desk.base.as_ref().is_some_and(|v| v.data.is_none()))
                .then(|| path.clone())
        };
        if let Some(path) = pending(self).or_else(|| {
            self.files_out
                .values()
                .find_map(|link| pending(link.view.read(cx)))
        }) {
            self.status =
                format!("Завершите действие или дождитесь загрузки «{path}» перед переносом");
            cx.notify();
            return false;
        }
        if self
            .files_out
            .values()
            .any(|link| link.view.read(cx).move_progress.is_some())
        {
            self.status = "Дождитесь завершения операции в отдельном окне".into();
            cx.notify();
            return false;
        }
        self.guard_window_fields(cx)
    }

    fn write_move(
        &mut self,
        message: String,
        draft: Option<Rename>,
        operation: impl FnOnce(&mut Vault) -> Result<MoveResult, vault::RenameFailure> + Send + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review.is_some() || self.tabs.iter().any(|t| t.conflict.is_some()) {
            self.status = "Сначала разрешите конфликт заметки".into();
            return;
        }
        if self.move_progress.is_some() {
            return;
        }
        // Detached document editors have their own Desk and input handlers.
        // Freeze edits from the last field check through publication or rollback.
        let mut locked = Vec::new();
        for link in self.files_out.values() {
            link.view.update(cx, |child, cx| {
                child.move_progress = Some(message.clone());
                cx.notify();
            });
            locked.push(link.view.downgrade());
        }
        let before = self.layouts.clone();
        let session = self.vault_session.clone();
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
            move |s, result, w, cx| {
                for view in locked {
                    let _ = view.update(cx, |child, cx| {
                        child.move_progress = None;
                        cx.notify();
                    });
                }
                match result {
                    Ok(((moves, status, preference, changes), before, saved)) => {
                        if !changes.is_empty() {
                            s.cancel_search_rebuild();
                            s.search_index = s.search_index.after_rewrite(&changes);
                            s.forget_graph_rewrites(&changes, cx);
                        }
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
                    Err(failure) => {
                        let rejected = matches!(failure, vault::RenameFailure::Rejected(_));
                        let e = failure.into_message();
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
                        if rejected && Arc::ptr_eq(&session, &s.vault_session)
                            && s.rename.is_none()
                            && let Some(mut draft) = draft
                        {
                            if draft.inline.is_some() {
                                draft.inline = Some(TitleTarget::Submitted);
                            }
                            draft.rejected_write = Some(s.status.chars().take(1024).collect());
                            let input = draft.input.clone();
                            s.rename = Some(draft);
                            input.update(cx, |q, cx| q.focus(w, cx));
                        } else {
                            s.focus_document(w, cx);
                        }
                    }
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
        if moves.is_empty() {
            return String::new();
        }
        let mut warning = self.remap_open_paths(moves, relocate_settings, cx);
        self.reload_after_move(moves, w, cx);
        warning.push_str(&self.editor_refresh_warning());
        warning
    }

    pub(super) fn editor_refresh_warning(&self) -> String {
        let mut warning = String::new();
        let mut conflicts = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .filter_map(|t| t.conflict.as_ref().map(|error| (&t.n.path, error)));
        if let Some((path, error)) = conflicts.next() {
            let count = 1 + conflicts.count();
            warning.push_str(&format!(
                " · Проверьте заметки ({count}) · {path} · {error}"
            ));
        }
        warning
    }
    pub(super) fn relocate_file_views(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        self.pdf.invalidate_move(old, new, cx);
        self.canvas_cache.relocate(old, new);
        if let Some(view) = &mut self.board
            && relocated(&view.path, old, new).is_some()
        {
            view.relocate_history(old, new);
        }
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
                *rule = candidate;
            }
            skipped_rules = next.restore_invalid_clip_moves(&self.workspace, &self.v);
            changed |= next.clip_rules != self.workspace.clip_rules;
        }
        self.selection = Default::default();
        self.relocate_graph_views(moves, cx);
        self.relocate_window_history(moves, cx);
        self.relocate_file_windows(moves, cx);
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
            self.relocate_file_views(old, new, cx);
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
                if let Some(preview) = &mut p.file {
                    preview.relocate(old, new);
                }
            }
            for entry in self.back.iter_mut().chain(&mut self.ahead) {
                let path = entry.path_mut();
                if let Some(next) = relocated(path, old, new) {
                    *path = next
                }
            }
        }
        let mut seen = BTreeSet::new();
        self.recent_documents
            .retain(|path| seen.insert(path.clone()));
        let mut warning = String::new();
        match next.relocate_bookmark_paths(moves) {
            Ok(updated) => changed |= updated,
            Err(e) => warning.push_str(&format!(" · Закладки не обновлены · {e}")),
        }
        if changed {
            match self.v.save_workspace(&self.workspace, &next) {
                Ok(()) => self.workspace = next,
                Err(e) => warning.push_str(&format!(
                    " · Настройки путей или закладки не обновлены · {e}"
                )),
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
            if let Some(target) = path.filter(|p| p != &t.n.path) {
                // Both the revision chain and checkpoint filename are path-bound.
                // Keep the old checkpoint on disk for recovery.
                if let Err(e) = self.v.relocate_editor_base(&mut t.n, &target) {
                    t.protect_external_conflict(&self.v, e, cx);
                    continue;
                }
                t.local_saves = Default::default();
                t.draft = None;
            }
            // Keep late keystrokes on an unchanged base. Rewritten links and
            // format-only changes need the same protection as external edits.
            let result = self
                .v
                .read_if_changed(&t.n.path, &t.n.rev)
                .and_then(|next| {
                    if let Some(next) = next {
                        t.install_observed(&self.v, next, w, cx)?;
                    }
                    Ok(())
                });
            if let Err(e) = result {
                t.protect_external_conflict(
                    &self.v,
                    format!("Не удалось обновить редактор после переноса · {e}"),
                    cx,
                );
                continue;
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
        self.sidebar.catalog.invalidate();
        self.sidebar.cache = None;
        self.quick_alias_epoch = Arc::default();
        self.window_search_epoch = Arc::default();
        self.sync_tag_views(cx);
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
        // Canvas and Bases revisions include the path, even for byte-identical moves.
        self.poll_boards(cx);
        self.poll_bases(cx);
        self.watch_backlinks(cx);
        self.poll_graph(cx);
        self.poll_graph_windows(cx);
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
        if !r.omitted.is_empty() {
            panel = panel.child(self.omitted_moves(r, cx));
        }
        if let Some(p) = &r.plan {
            let lang = self.appearance.language;
            panel = panel
                .child(if let Some(group) = &r.group {
                    let roots = p.batch_moves().len();
                    format!(
                        "{} · {}   {} · {roots}   {} · {}   {}",
                        lang.text("Выбрано", "Selected"),
                        group.len(),
                        lang.text("Переместить", "Move"),
                        lang.text("Папок", "Folders"),
                        p.batch_moves()
                            .filter(|(from, _)| from.ends_with('/'))
                            .count(),
                        lang.text(
                            "Вложенные объекты переносятся вместе с папками",
                            "Contents move with their folders"
                        )
                    )
                } else {
                    format!("{}  →  {}", p.from(), p.to())
                })
                .child(format!(
                    "{}   {} · {}   {} · {}",
                    lang.text("Обновить ссылки?", "Update links?"),
                    lang.text("Ссылок", "Links"),
                    p.count(),
                    lang.text("Файлов", "Files"),
                    p.files().count()
                ));
            for (kind, from, to) in self.workspace.destination_changes(p) {
                let label = match kind {
                    vault::Destination::Note => lang.text("Новые заметки", "New notes"),
                    vault::Destination::Attachment => lang.text("Вложения", "Attachments"),
                    vault::Destination::Canvas => lang.text("Холсты", "Canvases"),
                    vault::Destination::Web => lang.text("Веб-копии", "Web clips"),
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
                    "{} · {rule_count} · {}",
                    lang.text("Правила веб-вырезок", "Web Clipper rules"),
                    lang.text(
                        "Обновятся только доступные",
                        "Only available rules will be updated"
                    )
                )));
            }
            let bookmarks = self.workspace.planned_bookmarks(p);
            let fields = self.workspace.journal.planned_fields(p);
            if bookmarks > 0 || !fields.is_empty() {
                let mut affected = Vec::new();
                if bookmarks > 0 {
                    affected.push(format!(
                        "{} · {bookmarks}",
                        lang.text("Закладки", "Bookmarks")
                    ));
                }
                for field in fields {
                    affected.push(
                        match field {
                            "dailyFolder" => lang.text("Папка дневника", "Daily notes folder"),
                            "dailyTemplate" => lang.text("Шаблон дневника", "Daily note template"),
                            "templateFolder" => lang.text("Папка шаблонов", "Templates folder"),
                            "uniqueFolder" => {
                                lang.text("Папка уникальных заметок", "Unique notes folder")
                            }
                            "uniqueTemplate" => {
                                lang.text("Шаблон уникальной заметки", "Unique note template")
                            }
                            "composerTemplate" => {
                                lang.text("Шаблон компоновщика", "Composer template")
                            }
                            "excluded" => lang.text("Исключённые пути", "Excluded paths"),
                            _ => field,
                        }
                        .to_owned(),
                    );
                }
                panel = panel.child(div().text_sm().child(affected.join(" · ")));
            }
            if let Some(message) = &r.layouts.bookmark_warning {
                panel = panel.child(div().text_sm().text_color(self.accent()).child(format!(
                    "{} · {message}",
                    lang.text(
                        "Закладки останутся без изменений",
                        "Bookmarks will stay unchanged"
                    )
                )));
            }
            if let Some(message) = &r.layouts.warning {
                panel = panel.child(div().text_sm().text_color(self.accent()).child(format!(
                    "{} · {message}",
                    lang.text(
                        "Раскладки не будут обновлены",
                        "Workspace paths will not be updated"
                    )
                )));
            } else if r.layouts.last || r.layouts.recent || !r.layouts.named.is_empty() {
                let mut affected = Vec::new();
                if r.layouts.last {
                    affected.push(lang.text("Последний сеанс", "Last session").to_owned());
                }
                if r.layouts.recent {
                    affected.push(
                        lang.text("Недавние документы", "Recent documents")
                            .to_owned(),
                    );
                }
                affected.extend(r.layouts.named.iter().map(|name| format!("«{name}»")));
                panel = panel.child(
                    div()
                        .id("rename-layouts")
                        .text_sm()
                        .max_h(px(64.))
                        .overflow_y_scroll()
                        .child(format!(
                            "{} · {}",
                            lang.text("Обновить пути", "Update paths"),
                            affected.join(" · ")
                        )),
                );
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
                let lang = self.appearance.language;
                let links = p.document_links();
                let moves_at = warnings.len() + links.len();
                for link in &links[start.saturating_sub(warnings.len()).min(links.len())
                    ..end.saturating_sub(warnings.len()).min(links.len())]
                {
                    let clean = |s: &str| s.replace(char::is_control, " ");
                    let location = format!("{} · {}", clean(&link.path), clean(&link.place));
                    let row = div().py_1().child(location);
                    if link.target.is_empty() {
                        rows = rows.child(row.child(div().text_color(alert).child(lang.text(
                            "Адрес требует ручной проверки",
                            "Check the address manually",
                        ))));
                        continue;
                    }
                    let missing = lang.text("не определена", "unresolved");
                    let before = clean(link.before.as_deref().unwrap_or(missing));
                    let after = clean(link.after.as_deref().unwrap_or(missing));
                    let mut row =
                        row.child(format!("{} · {} → {after}", clean(&link.target), before));
                    if let Some(expected) = &link.expected {
                        let caption = lang.text("Ожидаемая цель", "Expected target");
                        row = row.child(format!("{caption} · {}", clean(expected)));
                    }
                    if let Some(path) = &link.alternative_before {
                        let caption =
                            lang.text("Другая цель до переноса", "Another match before move");
                        row = row.child(format!("{caption} · {}", clean(path)));
                    }
                    if let Some(path) = &link.alternative_after {
                        let caption =
                            lang.text("Другая цель после переноса", "Another match after move");
                        row = row.child(format!("{caption} · {}", clean(path)));
                    }
                    if link.expected != link.after
                        || link.alternative_before.is_some()
                        || link.alternative_after.is_some()
                    {
                        row = row.text_color(alert);
                    }
                    rows = rows.child(row);
                }
                let first_move = start.saturating_sub(moves_at);
                let last_move = end.saturating_sub(moves_at);
                for (from, to) in p
                    .batch_moves()
                    .skip(first_move)
                    .take(last_move - first_move)
                {
                    rows = rows.child(div().child(format!("{from} → {to}")));
                }
                let files_at = moves_at + p.batch_moves().len();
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
                let matches_at = details_at + p.details().len();
                for detail in &p.details()[start.min(matches_at).saturating_sub(details_at)
                    ..end.min(matches_at).saturating_sub(details_at)]
                {
                    rows = rows.child(div().child(detail.clone()));
                }
                for (path, before, after) in &p.name_matches()
                    [start.saturating_sub(matches_at)..end.saturating_sub(matches_at)]
                {
                    let status = match (*before, *after) {
                        (true, true) => lang.text("До и после", "Before and after"),
                        (true, false) => lang.text("Только до", "Before only"),
                        _ => lang.text("Только после", "After only"),
                    };
                    let path = path.replace(char::is_control, " ");
                    let name = path.rsplit('/').next().unwrap_or(&path);
                    let kind = match vault::RenamePlan::match_kind(&path) {
                        "note" => lang.text("Заметка", "Note"),
                        "canvas" => "Canvas",
                        "base" => "Bases",
                        _ => lang.text("Вложение", "Attachment"),
                    };
                    rows = rows.child(div().child(format!("{kind} · {name} · {status} · {path}")));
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
                            .flex_wrap()
                            .when(!p.name_matches().is_empty() && end <= matches_at, |d| {
                                d.child(turn(
                                    lang.text("Совпадения имён", "Name matches"),
                                    matches_at / PAGE,
                                ))
                            })
                            .when(start > 0, |d| {
                                d.child(turn(
                                    lang.text("← Назад", "← Back"),
                                    r.review_page.saturating_sub(1),
                                ))
                            })
                            .child(format!(
                                "{}–{end} {} {total}",
                                start + 1,
                                lang.text("из", "of")
                            ))
                            .when(end < total, |d| {
                                d.child(turn(lang.text("Далее →", "Next →"), r.review_page + 1))
                            }),
                    );
                }
                panel = panel.child(rows);
            }
            actions = actions.child(self.btn(80087, "Обновить план".into(), Cmd::RefreshMove, cx));
            actions = actions.child(self.btn(80084, "Изменить путь".into(), Cmd::EditMove, cx));
            for (id, label, policy) in [
                (31, "Только сейчас", LinkPolicy::Once),
                (32, "Всегда обновлять", LinkPolicy::Always),
                (33, "Не обновлять", LinkPolicy::Skip),
            ] {
                actions = actions.child(self.btn(id, label.into(), Cmd::ApplyMove(policy), cx))
            }
        } else {
            let lang = self.appearance.language;
            panel = panel
                .child(if let Some(group) = &r.group {
                    format!(
                        "{} · {}   {}",
                        lang.text("Выбрано", "Selected"),
                        group.len(),
                        lang.text("Папка назначения", "Destination folder")
                    )
                } else {
                    let title = if r.inline.is_some() {
                        lang.text("Имя без расширения", "Name without extension")
                    } else {
                        lang.text("Переименовать или переместить", "Rename or move")
                    };
                    format!("{title} · {}", r.source)
                })
                .child(Input::new(&r.input));
            if r.group.is_some() && matches!(r.rev, Revision::Ready(_)) {
                panel = panel.child(self.selected_moves(r, cx));
            }
            if let Some(reason) = &r.rejected_write {
                let label = lang.text(
                    "Перенос не начат. Проверьте путь и заново просмотрите план.",
                    "Move did not start. Check the path and review the plan again.",
                );
                panel = panel.child(div().text_sm().text_color(self.accent()).child(format!(
                    "{label} · {}",
                    reason.chars().take(240).collect::<String>()
                )));
            }
            if !r.move_conflicts(cx).is_empty() {
                panel = panel.child(self.move_conflict_panel(r, cx));
            }
            actions = if matches!(r.rev, Revision::Planning) {
                actions.child(lang.text("Проверяю файлы и ссылки…", "Checking files and links…"))
            } else {
                actions
                    .when(r.inline.is_none(), |d| {
                        d.child(self.btn(
                            80085,
                            hotkeys::display_chord(
                                self.appearance.language.text(
                                    "Выбрать папку   Ctrl+Enter",
                                    "Choose folder   Ctrl+Enter",
                                ),
                            ),
                            Cmd::BrowseDestination,
                            cx,
                        ))
                    })
                    .child(self.btn(
                        34,
                        lang.text("Продолжить   Enter", "Continue   Enter").into(),
                        Cmd::PlanMove,
                        cx,
                    ))
            };
        }
        panel.child(actions.child(self.btn(
            35,
            self.appearance.language.text("Отмена", "Cancel").into(),
            Cmd::Cancel,
            cx,
        )))
    }
}

#[cfg(test)]
mod move_destination_tests {
    use super::occupies_destination;

    #[test]
    fn undo_protects_destination_even_without_a_source_tab() {
        let moves = [
            ("New/".into(), "Old/".into()),
            ("B.md".into(), "A.md".into()),
        ];
        assert!(occupies_destination("Old/sub/file.pdf", &moves));
        assert!(occupies_destination("A.md", &moves));
        assert!(!occupies_destination("Old-copy/file.pdf", &moves));
        assert!(!occupies_destination("New/sub/file.pdf", &moves));
        assert!(!occupies_destination("A.md.bak", &moves));
    }
}
