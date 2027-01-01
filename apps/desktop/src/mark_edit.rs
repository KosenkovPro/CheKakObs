use super::*;
pub(crate) mod mcp;
use vault::{MarkChange, MarkItem};

#[derive(Clone)]
pub(super) enum Action {
    Rename(MarkItem),
    Fold(MarkItem),
    Remove(MarkItem),
    Choose(Option<u64>),
    Apply,
    Cancel,
}

#[derive(Clone)]
pub(crate) enum Heading {
    Main(EntityId, Arc<()>),
    Window {
        window: AnyWindowHandle,
        token: Arc<()>,
        revision: String,
    },
}
impl Heading {
    fn source<'a>(&self, d: &'a Desk, cx: &App) -> Option<&'a Tab> {
        match self {
            Self::Main(owner, token) if d.can_mark_heading(*owner, token, cx) => {
                d.panel_note(RightTab::Outline)
            }
            Self::Window {
                window,
                token,
                revision,
                ..
            } => d.window_heading_source(*window, token, revision, cx),
            _ => None,
        }
    }
    pub(crate) fn bookmark_item(
        &self,
        d: &Desk,
        row: usize,
        cx: &App,
    ) -> Option<(vault::Bookmark, &'static str)> {
        let t = self.source(d, cx)?;
        if t.e.read(cx).is_composing() {
            return None;
        }
        let mark = vault::Bookmark::heading(&t.n.path, &t.n.text, row).ok()?;
        let label = if d.workspace.targets.contains(&mark) {
            d.appearance
                .language
                .text("Изменить закладку…", "Edit bookmark…")
        } else {
            d.appearance
                .language
                .text("Добавить в закладки…", "Bookmark…")
        };
        Some((mark, label))
    }

    pub(crate) fn open_bookmark(
        &self,
        d: &mut Desk,
        row: usize,
        expected: &vault::Bookmark,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if d.mark_edit.is_some()
            || d.jump_busy(cx)
            || matches!(self, Self::Window { window, .. } if *window != w.window_handle())
            || !self
                .bookmark_item(d, row, cx)
                .is_some_and(|(mark, _)| &mark == expected)
        {
            return false;
        }
        d.place_marks(vec![MarkItem::Target(expected.clone())], w, cx);
        let Some(edit) = &mut d.mark_edit else {
            return false;
        };
        edit.outline = Some(self.clone());
        true
    }

    pub(crate) fn menu(
        &self,
        menu: gpui_component::menu::PopupMenu,
        desk: &WeakEntity<Desk>,
        row: usize,
        w: &mut Window,
        cx: &mut Context<gpui_component::menu::PopupMenu>,
    ) -> gpui_component::menu::PopupMenu {
        let Some(entity) = desk.upgrade() else {
            return menu;
        };
        let d = entity.read(cx);
        let menu = match outline::actions::Target::from_menu(self, d, cx) {
            Some(target) => {
                let menu = target.menu(menu, d, desk, row, w, cx);
                target.level_menu(menu, desk, row, w, cx)
            }
            None => menu,
        };
        let d = entity.read(cx);
        let Some((mark, label)) = self.bookmark_item(d, row, cx) else {
            return menu;
        };
        let origin = self.clone();
        let desk = desk.clone();
        menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
            let _ = desk.update(cx, |d, cx| {
                origin.open_bookmark(d, row, &mark, w, cx);
            });
        }))
    }
}

struct BlockInsertion {
    editor: EntityId,
    at: usize,
    line: usize,
    marker: String,
}

struct CursorSource {
    insertion: Option<BlockInsertion>,
    writer: EntityId,
    path: String,
    revision: String,
    text: gpui_component::input::Rope,
}

impl CursorSource {
    fn current(&self, d: &Desk, cx: &App) -> bool {
        d.link_source(self.writer).is_some_and(|t| {
            let e = t.e.read(cx);
            !t.opening
                && t.conflict.is_none()
                && !e.is_composing()
                && t.n.path == self.path
                && t.n.rev == self.revision
                && e.committed_text() == &self.text
        })
    }
}

// End offsets are exclusive. A selection ending at column zero must not
// include the next paragraph or heading, even in a reversed selection.
fn bookmark_spans(editor: &EditorState, text: &str) -> Vec<(usize, usize)> {
    let line = |byte| editor.text().byte_to_line_idx(byte, ropey::LineType::LF);
    editor
        .selections()
        .into_iter()
        .map(|(range, _)| {
            let last = if range.is_empty() {
                range.start
            } else {
                text.floor_char_boundary(range.end - 1)
            };
            (line(range.start), line(last))
        })
        .collect()
}

struct ReadingSource {
    path: String,
    revision: String,
}

impl ReadingSource {
    // Match the exact bytes behind the displayed row. A completed autosave
    // of that same buffer is safe, as is closing an unchanged embedded note.
    fn current(&self, d: &Desk, cx: &App) -> bool {
        let Some(t) = d
            .tabs
            .iter()
            .chain(d.linked_sources.values())
            .find(|t| t.n.path == self.path)
        else {
            return !d.v.changed(&self.path, &self.revision);
        };
        let field = t.e.read(cx);
        !t.opening
            && t.conflict.is_none()
            && !field.is_composing()
            && !d.v.changed(&self.path, &t.n.rev)
            && d.v
                .buffer_revision(&t.n, &field.value())
                .is_ok_and(|rev| rev == self.revision)
    }
}

pub(super) struct Edit {
    reading_source: Option<ReadingSource>,
    cursor_source: Option<CursorSource>,
    pub window: AnyWindowHandle,
    focus: FocusHandle,
    outline: Option<Heading>,
    launch: Option<(vault::launch::BookmarkRequest, Option<String>)>,
    pub input: Entity<InputState>,
    pub key: Option<MarkItem>,
    pub title: String,
    pub removing: bool,
    pub items: Vec<MarkItem>,
    pub parent: Option<u64>,
    pub error: String,
    scroll: ScrollHandle,
    rows: Vec<vault::MarkRow>,
}

impl Edit {
    fn insertion(&self) -> Option<&BlockInsertion> {
        self.cursor_source.as_ref()?.insertion.as_ref()
    }
    pub(crate) fn in_window(&self, w: &Window) -> bool {
        self.window == w.window_handle()
    }

    pub(super) fn pending(&self, cx: &App) -> bool {
        let input = self.input.read(cx);
        input.is_composing()
            || input.value().as_ref() != self.title
            || self.parent
                != self
                    .key
                    .as_ref()
                    .and_then(|k| vault::mark_parent(&self.rows, k))
    }

    pub(super) fn can_choose_parent(&self) -> bool {
        !self.removing && (self.key.is_none() || !self.items.is_empty())
    }
    pub(super) fn removal_count(&self) -> Option<usize> {
        if !self.removing {
            return None;
        }
        let at = self
            .rows
            .iter()
            .position(|row| Some(&row.item) == self.key.as_ref())?;
        Some(
            1 + self.rows[at + 1..]
                .iter()
                .take_while(|r| r.depth > self.rows[at].depth)
                .count(),
        )
    }
    pub fn step(&mut self, down: bool) {
        let groups = std::iter::once(None)
            .chain(self.rows.iter().filter_map(|row| match row.item {
                MarkItem::Group(id) => Some(Some(id)),
                _ => None,
            }))
            .collect::<Vec<_>>();
        let current = groups
            .iter()
            .position(|id| *id == self.parent)
            .unwrap_or_default();
        let next = if down {
            (current + 1).min(groups.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        self.parent = groups[next];
        self.scroll.scroll_to_item(next);
        self.error.clear();
    }
}

#[derive(Clone)]
pub(super) struct Drag {
    pub snapshot: std::rc::Weak<bookmarks::Rows>,
    pub item: MarkItem,
    pub label: String,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .max_w(px(260.))
            .truncate()
            .child(self.label.clone())
    }
}
impl Desk {
    pub(crate) fn guard_mark_close(
        &mut self,
        w: &Window,
        all: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.mark_edit.as_mut() else {
            return true;
        };
        if (!all && !edit.in_window(w)) || !edit.pending(cx) {
            return true;
        }
        edit.error = self
            .appearance
            .language
            .text(
                "Сохраните изменения закладки или отмените редактирование перед закрытием",
                "Save or cancel the bookmark changes before closing",
            )
            .into();
        if !edit.in_window(w) {
            let owner = edit.window;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |_, w, _| w.activate_window());
            });
        }
        cx.notify();
        false
    }

    pub(crate) fn mark_form_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(edit) = &mut self.mark_edit {
            if !edit.in_window(w) {
                return false;
            }
            if edit.can_choose_parent()
                && !edit.input.read(cx).is_composing()
                && matches!(e.keystroke.key.as_str(), "up" | "down")
            {
                cx.stop_propagation();
                w.prevent_default();
                edit.step(e.keystroke.key == "down");
                cx.notify();
                return true;
            }
            if !edit.input.read(cx).is_composing()
                && (e.keystroke.key == "escape" || (!edit.removing && e.keystroke.key == "enter"))
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    let action = if e.keystroke.key == "escape" {
                        mark_edit::Action::Cancel
                    } else {
                        mark_edit::Action::Apply
                    };
                    self.change_mark(action, w, cx);
                    cx.notify();
                }
            }
            return true;
        }
        false
    }

    fn finish_mark_focus(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.has_window(w.window_handle()) {
            crate::popout::restore_bookmark_focus(w, cx);
        } else {
            self.focus_document(w, cx);
        }
    }

    pub(super) fn organize_marks(&mut self, change: MarkChange, cx: &mut Context<Self>) {
        self.save_mark_change(change, cx);
    }
    pub(super) fn save_mark_change(&mut self, change: MarkChange, cx: &mut Context<Self>) -> bool {
        self.commit_marks(change, None, cx)
    }

    fn commit_marks(
        &mut self,
        change: MarkChange,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.bookmarks_enabled {
            return false;
        }
        let carry = if matches!(change, MarkChange::Fold(_) | MarkChange::FoldAll(_)) {
            self.mark_transfer
                .as_ref()
                .filter(|drag| self.valid_mark_drag(drag))
                .cloned()
        } else {
            None
        };
        let mut next = self.workspace.clone();
        let result = next.organize(change).and_then(|_| {
            let insert = window.is_some()
                && self
                    .mark_edit
                    .as_ref()
                    .and_then(|e| e.insertion())
                    .is_some();
            if let Some(w) = window.filter(|_| insert) {
                self.insert_bookmark_id(w, cx)?;
            }
            self.v
                .save_workspace(&self.workspace, &next)
                .map_err(|error| {
                    if insert {
                        format!(
                            "{} · {error}",
                            self.appearance.language.text(
                                "ID добавлен в редактор, закладка не сохранена",
                                "ID added to editor, bookmark not saved"
                            )
                        )
                    } else {
                        error
                    }
                })
        });
        let saved = result.is_ok();
        match result {
            Ok(()) => {
                self.workspace = next;
                self.mark_transfer = carry.map(|source| {
                    let mut drag = (*source).clone();
                    drag.snapshot = std::rc::Rc::downgrade(&self.visible_marks());
                    std::rc::Rc::new(drag)
                });
                self.mark_edit = None;
                self.status = self
                    .appearance
                    .language
                    .text("Закладки обновлены", "Bookmarks updated")
                    .into();
            }
            Err(e) => {
                if let Some(edit) = self.mark_edit.as_mut() {
                    edit.error = e.clone();
                }
                self.status = e;
            }
        }
        cx.notify();
        saved
    }
    fn bookmark_source_clean(&self, item: &MarkItem, rev: Option<&str>, cx: &App) -> bool {
        let Some(rev) = rev else { return true };
        let MarkItem::Target(
            vault::Bookmark::Heading { path, .. } | vault::Bookmark::Block { path, .. },
        ) = item
        else {
            return false;
        };
        self.tabs
            .iter()
            .chain(self.linked_sources.values())
            .filter(|tab| &tab.n.path == path)
            .all(|tab| {
                tab.n.rev == rev
                    && !tab.opening
                    && tab.conflict.is_none()
                    && tab.draft.is_none()
                    && !tab.e.read(cx).is_composing()
                    && !self.buffer_dirty(tab, cx)
            })
    }

    pub(super) fn launch_bookmark(
        &mut self,
        request: vault::launch::BookmarkRequest,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        if !self.workspace.bookmarks_enabled
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
        {
            return Err(lang
                .text(
                    "Закладки выключены или открыто другое окно действий",
                    "Bookmarks disabled or another operation is active",
                )
                .into());
        }
        let (item, revision) = request.resolve(&self.v)?;
        if !self.bookmark_source_clean(&item, revision.as_deref(), cx) {
            return Err(lang
                .text(
                    "Сохраните заметку перед созданием закладки",
                    "Save the note before bookmarking",
                )
                .into());
        }
        self.place_marks(vec![item], w, cx);
        let edit = self
            .mark_edit
            .as_mut()
            .ok_or("Не удалось открыть форму закладки")?;
        if let Some(title) = &request.title {
            edit.input.update(cx, |input, cx| {
                input.set_value(title.clone(), w, cx);
                input.select_all(w, cx);
            });
        }
        edit.launch = Some((request, revision));
        cx.notify();
        Ok(())
    }

    fn bookmark_editor(
        &self,
        handle: AnyWindowHandle,
        cx: &App,
    ) -> Option<(&Tab, Entity<EditorState>)> {
        let (t, editor) = if self.has_window(handle) {
            if let Some(i) = self
                .window_blanks
                .get(&handle.window_id())
                .and_then(|b| b.iter().position(|v| *v))
            {
                let link = self.linked_tab(handle, i)?;
                (
                    self.link_source(link.source)?,
                    self.linked_input(&link, cx).ok()?.1,
                )
            } else {
                let t = self.window_tab(handle)?;
                (t, t.e.clone())
            }
        } else {
            if !self.workspace.bookmarks_enabled {
                return None;
            }
            let t = self.visible_note()?;
            let editor = match self.selected_link(false) {
                Some(link) => self.linked_input(link, cx).ok()?.1,
                None => t.e.clone(),
            };
            (t, editor)
        };
        let e = editor.read(cx);
        if t.opening || t.conflict.is_some() || e.is_composing() || (t.e == editor && t.reading) {
            return None;
        }
        Some((t, editor))
    }

    fn insert_bookmark_id(&mut self, w: &mut Window, cx: &mut Context<Self>) -> vault::Result<()> {
        let stale = self.appearance.language.text(
            "Блок изменился. Откройте закладку заново",
            "Block changed. Reopen the bookmark dialog",
        );
        let source = self
            .mark_edit
            .as_ref()
            .and_then(|e| e.cursor_source.as_ref())
            .ok_or(stale)?;
        let plan = source.insertion.as_ref().ok_or(stale)?;
        let (t, editor) = self.bookmark_editor(w.window_handle(), cx).ok_or(stale)?;
        let field = editor.read(cx);
        if !source.current(self, cx)
            || t.e.entity_id() != source.writer
            || editor.entity_id() != plan.editor
            || field.committed_text() != &source.text
            || !field.is_editable()
            || t.picture_paste.pending()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.v.changed(&source.path, &source.revision)
        {
            return Err(stale.into());
        }
        let at = plan.at;
        let adjust = |byte: usize| {
            if byte <= at {
                byte
            } else {
                byte + plan.marker.len()
            }
        };
        let selections = field
            .selections()
            .into_iter()
            .map(|(r, rev)| (adjust(r.start)..adjust(r.end), rev))
            .collect();
        if !editor.update(cx, |field, cx| {
            field.replace_exact_selection_edit(at..at, plan.marker.clone(), selections, w, cx)
        }) {
            return Err(stale.into());
        }
        // A failed profile write must not insert the same ID on retry.
        if let Some(source) = self
            .mark_edit
            .as_mut()
            .and_then(|e| e.cursor_source.as_mut())
        {
            source.insertion = None;
            source.text = editor.read(cx).committed_text().clone();
        }
        Ok(())
    }

    pub(crate) fn mark_editor_cursor(
        &mut self,
        writer: EntityId,
        editor: Entity<EditorState>,
        block: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        let unavailable = lang.text("Редактор недоступен", "Editor unavailable");
        if !self.workspace.bookmarks_enabled || self.mark_edit.is_some() {
            return Err(unavailable.into());
        }
        let t = self.link_source(writer).ok_or(unavailable)?;
        let e = editor.read(cx);
        let mut source = CursorSource {
            insertion: None,
            writer,
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            text: e.committed_text().clone(),
        };
        if e.is_composing() || !source.current(self, cx) {
            return Err(lang
                .text(
                    "Завершите ввод и дождитесь обновления заметки",
                    "Finish typing and wait for the note to update",
                )
                .into());
        }
        let text = e.value();
        let spans = bookmark_spans(e, &text);
        let marks = match vault::Bookmark::selection_targets(&source.path, &text, &spans, block) {
            Ok(marks) => marks,
            Err(_) if block && spans.len() == 1 && e.is_editable() => {
                let (first, last) = spans[0];
                let (mark, at, marker) =
                    vault::Bookmark::plan_block_id(&source.path, &text, first, last)?;
                if self.workspace.targets.contains(&mark) || !e.can_replace_exact_range(&(at..at)) {
                    return Err(unavailable.into());
                }
                let mut proposed = text.to_string();
                proposed.insert_str(at, &marker);
                t.n.encoded(&proposed)?;
                source.insertion = Some(BlockInsertion {
                    editor: editor.entity_id(),
                    at,
                    marker,
                    line: e.text().byte_to_line_idx(at, ropey::LineType::LF) + 1,
                });
                vec![mark]
            }
            Err(message) => return Err(message),
        };
        self.place_marks(marks.into_iter().map(MarkItem::Target).collect(), w, cx);
        if let Some(edit) = self.mark_edit.as_mut() {
            edit.cursor_source = Some(source);
        }
        Ok(())
    }

    pub(crate) fn place_reading_mark(
        &mut self,
        mark: vault::Bookmark,
        origin: &vault::ReadingOrigin,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let unavailable = self
            .appearance
            .language
            .text("Закладки недоступны", "Bookmarks unavailable");
        if !self.workspace.bookmarks_enabled
            || self.mark_edit.is_some()
            || origin.revision.is_empty()
        {
            return Err(unavailable.into());
        }
        self.place_marks(vec![MarkItem::Target(mark)], w, cx);
        self.mark_edit.as_mut().ok_or(unavailable)?.reading_source = Some(ReadingSource {
            path: origin.path.clone(),
            revision: origin.revision.clone(),
        });
        Ok(())
    }

    pub(super) fn place_marks(
        &mut self,
        mut items: Vec<MarkItem>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.workspace.mark_rows();
        let existing = rows
            .iter()
            .map(|r| &r.item)
            .collect::<std::collections::BTreeSet<_>>();
        let key = if items.len() == 1 && existing.contains(&items[0]) {
            Some(items[0].clone())
        } else {
            None
        };
        if items.len() > 1 {
            let mut seen = std::collections::BTreeSet::new();
            items.retain(|i| !existing.contains(i) && seen.insert(i.clone()));
        }
        if items.is_empty() {
            self.status = self
                .appearance
                .language
                .text("Нет новых закладок", "No new bookmarks")
                .into();
            return;
        }
        self.start_mark_edit(key, items, false, w, cx)
    }
    pub(super) fn edit_mark(
        &mut self,
        key: Option<MarkItem>,
        removing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = key.iter().filter(|k| !k.group()).cloned().collect();
        if self.mark_edit.is_some() {
            return;
        }
        if key.is_none() && !self.has_window(w.window_handle()) {
            self.bookmarks = true;
            self.left = true;
        }
        self.start_mark_edit(key, items, removing, w, cx)
    }
    fn start_mark_edit(
        &mut self,
        key: Option<MarkItem>,
        items: Vec<MarkItem>,
        removing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mark_edit.is_some() {
            return;
        }
        let rows = self.workspace.mark_rows();
        let title = if let Some(item) = &key {
            let Some(r) = rows.iter().find(|r| r.item == *item) else {
                return;
            };
            r.title.clone()
        } else {
            String::new()
        };
        let parent = key.as_ref().and_then(|k| vault::mark_parent(&rows, k));
        let hint = if items.is_empty() {
            self.appearance
                .language
                .text("Название группы", "Group name")
        } else {
            self.appearance
                .language
                .text("Необязательная подпись", "Optional title")
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(hint)
                .default_value(title.clone())
        });
        let focus = !removing && items.len() <= 1;
        let modal_focus = cx.focus_handle();
        self.mark_edit = Some(Edit {
            window: w.window_handle(),
            focus: modal_focus.clone(),
            outline: None,
            reading_source: None,
            cursor_source: None,
            launch: None,
            input: input.clone(),
            key,
            title,
            removing,
            items,
            parent,
            error: String::new(),
            scroll: ScrollHandle::new(),
            rows,
        });
        if focus {
            input.update(cx, |q, cx| {
                q.focus(w, cx);
                q.select_all(w, cx);
            });
        } else {
            modal_focus.focus(w, cx);
        }
        cx.notify()
    }
    fn remove_mark(&mut self, key: MarkItem, w: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.workspace.clone();
        let removed = match key {
            MarkItem::File(path) => next.bookmarks.remove(&path),
            MarkItem::Target(mark) => next.targets.remove(&mark),
            MarkItem::Group(_) => {
                self.edit_mark(Some(key), true, w, cx);
                return;
            }
        };
        if !removed {
            return;
        }
        next.sync_marks();
        match self.v.save_workspace(&self.workspace, &next) {
            Ok(()) => {
                self.workspace = next;
                self.mark_transfer = None;
                self.mark_edit = None;
                self.status = self
                    .appearance
                    .language
                    .text("Закладка удалена", "Bookmark removed")
                    .into();
                self.finish_mark_focus(w, cx);
            }
            Err(e) => {
                if let Some(edit) = &mut self.mark_edit {
                    edit.error = e.clone();
                }
                self.status = e;
            }
        }
    }
    pub(super) fn change_mark(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.mark_edit.as_ref().is_some_and(|e| !e.in_window(w)) {
            return;
        }
        match action {
            Action::Rename(key) => self.edit_mark(Some(key), false, w, cx),
            Action::Fold(key) => self.organize_marks(MarkChange::Fold(key), cx),
            Action::Remove(key) => self.remove_mark(key, w, cx),
            Action::Choose(parent) => {
                if let Some(edit) = &mut self.mark_edit {
                    edit.parent = parent;
                    edit.error.clear();
                }
            }
            Action::Apply => {
                if self.mark_edit.as_ref().is_some_and(|edit| {
                    edit.cursor_source
                        .as_ref()
                        .is_some_and(|source| !source.current(self, cx))
                        || edit
                            .reading_source
                            .as_ref()
                            .is_some_and(|source| !source.current(self, cx))
                }) {
                    self.mark_edit.as_mut().unwrap().error = self
                        .appearance
                        .language
                        .text(
                            "Заметка изменилась. Выберите раздел или блок заново",
                            "Note changed. Select the heading or block again",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                if let Some(edit) = &self.mark_edit
                    && let Some((request, revision)) = &edit.launch
                    && !request.resolve(&self.v).is_ok_and(|(item, rev)| {
                        rev == *revision
                            && edit.items.as_slice() == std::slice::from_ref(&item)
                            && self.bookmark_source_clean(&item, rev.as_deref(), cx)
                    })
                {
                    self.mark_edit.as_mut().unwrap().error = self
                        .appearance
                        .language
                        .text(
                            "Цель закладки изменилась. Отмените и повторите команду",
                            "Bookmark target changed. Cancel and run the command again",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                if self
                    .mark_edit
                    .as_ref()
                    .and_then(|e| e.outline.as_ref())
                    .is_some_and(|origin| origin.source(self, cx).is_none())
                {
                    self.mark_edit.as_mut().unwrap().error = self
                        .appearance
                        .language
                        .text(
                            "Структура изменилась. Выберите заголовок снова",
                            "Outline changed. Select the heading again",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                let Some(edit) = self.mark_edit.as_mut() else {
                    return;
                };
                if edit.input.read(cx).is_composing() {
                    return;
                }
                if edit.rows != self.workspace.mark_rows() {
                    edit.error = self
                        .appearance
                        .language
                        .text(
                            "Список изменился. Выберите закладку снова",
                            "List changed. Select the bookmark again",
                        )
                        .into();
                    return;
                }
                let name = edit.input.read(cx).value().to_string();
                let change = if !edit.items.is_empty() {
                    if edit.key.is_none()
                        && let Err(e) = self.v.check_mark_files(&edit.items)
                    {
                        edit.error = e;
                        return;
                    }
                    MarkChange::Place {
                        items: edit.items.clone(),
                        parent: edit.parent,
                        title: name,
                    }
                } else {
                    match edit.key.clone() {
                        Some(key) if edit.removing => MarkChange::RemoveGroup(key),
                        Some(key) => MarkChange::Rename(key, name),
                        None => match edit.parent {
                            Some(parent) => MarkChange::NewSubgroup(name, parent),
                            None => MarkChange::NewGroup(name),
                        },
                    }
                };
                self.commit_marks(change, Some(w), cx);
                if self.mark_edit.is_none() {
                    if !self.has_window(w.window_handle()) {
                        self.selection = Default::default();
                    }
                    self.finish_mark_focus(w, cx);
                }
            }
            Action::Cancel => {
                self.mark_edit = None;
                self.finish_mark_focus(w, cx);
            }
        }
    }
    pub(super) fn mark_form(&self, edit: &Edit, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let group = edit.items.is_empty();
        let heading = match (group, edit.key.is_some(), edit.removing) {
            (_, _, true) => lang.text("Удалить группу?", "Remove group?"),
            (true, true, _) => lang.text("Изменить название группы", "Rename group"),
            (true, false, _) => lang.text("Новая группа", "New group"),
            (_, true, _) => lang.text("Изменить закладку", "Edit bookmark"),
            _ if edit.items.len() > 1 => lang.text("Добавить закладки", "Add bookmarks"),
            _ => lang.text("Добавить закладку", "Add bookmark"),
        };
        let mut form = div()
            .id("edit-bookmark")
            .track_focus(&edit.focus)
            .occlude()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(448.))
            .max_h_full()
            .overflow_y_scroll()
            .bg(self.panel())
            .shadow_lg()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(self.selected())
            .child(div().text_lg().child(heading));
        if edit.removing {
            let count = edit.removal_count().unwrap_or_default();
            form = form.child(format!(
                "{} «{}» {} {}. {}",
                lang.text("Удалить группу", "Remove group"),
                edit.title,
                lang.text(
                    "и всё её содержимое? Всего элементов вместе с группой —",
                    "and all its contents? Total items including the group —"
                ),
                count,
                lang.text("Файлы останутся на диске.", "Files will stay on disk.")
            ));
        } else {
            if !group {
                let target = match edit.items.as_slice() {
                    [MarkItem::File(p)] => p.clone(),
                    [MarkItem::Target(t)] => super::bookmarks::target_label(t, lang),
                    items => format!(
                        "{} · {}",
                        lang.text("Новых закладок", "New bookmarks"),
                        items.len()
                    ),
                };
                form = form.child(div().truncate().text_color(self.accent()).child(target));
            }
            if let Some(plan) = edit.insertion() {
                form = form.child(div().text_sm().child(format!(
                    "{} {} · {} · {}",
                    if plan.marker.starts_with('\n') {
                        lang.text(
                            "Добавить отдельный ID после строки",
                            "Add standalone ID after line",
                        )
                    } else {
                        lang.text("Добавить ID в строку", "Add ID on line")
                    },
                    plan.line,
                    plan.marker.trim(),
                    lang.text(
                        "Заметка изменится при подтверждении",
                        "Confirmation edits the note"
                    )
                )));
            }
            if edit.items.len() <= 1 {
                form = form.child(Input::new(&edit.input));
            }
            if edit.can_choose_parent() {
                let option = |id: Option<u64>, text: String| {
                    let selected = edit.parent == id;
                    let choice = div().id(SharedString::from(format!("mark-choice-{id:?}")));
                    #[cfg(all(test, windows))]
                    let choice = choice.when(id.is_some(), |d| {
                        d.relative().child(
                            canvas(
                                |_, _, _| (),
                                |bounds, _, _, _| {
                                    crate::smoke::TREE_POINTS.with_borrow_mut(|points| {
                                        points.insert(80050, bounds.center());
                                    });
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                    });
                    choice
                        .role(Role::Button)
                        .aria_label(text.clone())
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(self.selected()).text_color(self.accent())
                        })
                        .child(
                            div()
                                .truncate()
                                .child(format!("{}  {text}", if selected { "✓" } else { "　" })),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.action(Cmd::ManageMark(Action::Choose(id)), w, cx)
                        }))
                };
                let mut options = div()
                    .id("mark-destination")
                    .track_scroll(&edit.scroll)
                    .max_h(px(146.))
                    .overflow_y_scroll()
                    .child(option(None, lang.text("Без группы", "No group").into()));
                for row in &edit.rows {
                    if let MarkItem::Group(id) = row.item {
                        options = options.child(option(
                            Some(id),
                            format!("{}{}", "　".repeat(row.depth), row.title),
                        ));
                    }
                }
                form = form
                    .child(
                        div()
                            .text_xs()
                            .child(lang.text("Группа · ↑ ↓", "Group · ↑ ↓")),
                    )
                    .child(options);
            }
        }
        if !edit.error.is_empty() {
            form = form.child(div().text_color(rgb(0xef6374)).child(edit.error.clone()));
        }
        let mut buttons = div().flex().items_center().gap_1();
        if let Some(key) = edit.key.clone().filter(|k| !k.group()) {
            buttons = buttons.child(self.btn(
                80046,
                lang.text("Удалить", "Remove").into(),
                Cmd::ManageMark(Action::Remove(key)),
                cx,
            ));
        }
        form = form.child(
            buttons
                .child(div().flex_1())
                .child(self.btn(
                    80045,
                    lang.text("Отмена", "Cancel").into(),
                    Cmd::ManageMark(Action::Cancel),
                    cx,
                ))
                .child(
                    div().rounded_md().bg(self.selected()).child(
                        self.btn(
                            80044,
                            if edit.removing {
                                lang.text("Удалить", "Remove")
                            } else if edit.insertion().is_some() {
                                lang.text("Добавить ID и закладку", "Add ID and bookmark")
                            } else {
                                lang.text("Сохранить", "Save")
                            }
                            .into(),
                            Cmd::ManageMark(Action::Apply),
                            cx,
                        ),
                    ),
                ),
        );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000066))
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .child(form)
    }
}
