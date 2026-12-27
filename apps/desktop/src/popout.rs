use super::*;
mod blanks;
mod marks;
mod search;
pub(crate) use search::open_result;
pub(super) use search::snapshot_search;
mod closed;
mod embeds;
mod fields;
pub(super) mod linked;
mod links;
pub(super) mod mentions;
mod navigation;
mod palette;
mod presentation;
mod proposals;
mod reader;
mod reader_actions;
mod recording;
mod references;
pub(crate) use references::PAGE as OUTLINE_PAGE;

#[derive(Default)]
pub(super) struct WindowLayout {
    // A duplicate-view command has no useful fallback if the source disappears.
    // Saved windows can still contain unrelated blank tabs and search state.
    pub require_link: bool,
    pub quick_tabs: std::collections::BTreeMap<usize, vault::QuickTab>,
    pub panel: Option<vault::WindowPanel>,
    pub search: Option<vault::WindowSearch>,
    pub blanks: Vec<bool>,
    pub slots: vault::EmptySlots,
    pub mirrors: std::collections::BTreeMap<usize, vault::Visit>,
}

// A document has exactly one EditorState, one checkpoint and one writer.
// The main surface displays a linked reading view while the editor is away.
pub(super) struct Popout {
    desk: WeakEntity<Desk>,
    owner: AnyWindowHandle,
    id: Option<EntityId>,
    ready: std::rc::Rc<std::cell::Cell<bool>>,
    title: String,
    strip: tabs::Strip,
    trail: navigation::Trail,
    closed: closed::Closed,
    pending_reopen: Option<(EntityId, Option<vault::View>)>,
    format_error: Option<String>,
    resume_editor: bool,
    blank: blanks::Start,
    search: search::Panel,
    marks: bool,
    mark_scroll: UniformListScrollHandle,
    link_focus: Option<EntityId>,
    linked_status: words::LinkedStatus,
    palette: Option<palette::Palette>,
    link_choice: Option<links::Choice>,
    picture: Option<embeds::Picture>,
    embed_press: Option<(EntityId, live::WindowPress)>,
    history_press: hotkeys::HistoryPress,
    card_history: Option<embeds::History>,
    field_cache: std::cell::RefCell<Option<std::rc::Rc<fields::Snapshot>>>,
    field_sheet: Option<fields::Sheet>,
    media_request: std::rc::Rc<()>,
    reader_find: Option<reading::find::Find>,
    readers: std::collections::HashMap<EntityId, reader::Reader>,
    slide_focus: FocusHandle,
}

impl Popout {
    pub(super) fn scroll_surface(
        &self,
        d: &Desk,
        h: AnyWindowHandle,
        cx: &App,
    ) -> Option<sync_scroll::Surface> {
        if !d.has_window(h)
            || d.window_slides.contains_key(&h.window_id())
            || self.field_sheet.is_some()
        {
            return None;
        }
        let target = palette::Target::current(d, h)?;
        let (t, _) = target.note(d, h)?;
        if t.opening {
            return None;
        }
        if let palette::Target::Blank(i) = target {
            return sync_scroll::Surface::linked(d.linked_tab(h, i)?.as_ref());
        }
        let document = t.e.entity_id();
        if self.id != Some(document) {
            return None;
        }
        let reader = match self.readers.get(&document) {
            Some(r) if r.current_for(t, cx) => Some(r.scroll.clone()),
            Some(_) => return None,
            None => None,
        };
        Some(sync_scroll::Surface {
            document,
            editor: t.e.clone(),
            reader,
        })
    }
}

pub(super) fn selected_link_editor(d: &Desk, w: &Window, cx: &App, index: usize) -> bool {
    let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
        return false;
    };
    let p = view.read(cx);
    let h = w.window_handle();
    p.blank.active == Some(index)
        && palette::Target::current(d, h) == Some(palette::Target::Blank(index))
        && !d.window_slides.contains_key(&h.window_id())
        && p.field_sheet.is_none()
        && p.palette.is_none()
        && p.link_choice.is_none()
        && p.picture.is_none()
        && p.blank.quick.is_none()
        && !p.blank.input.read(cx).is_composing()
        && !p.search.input.read(cx).is_composing()
}

pub(super) fn picture_paste_error(id: EntityId, message: String, w: &Window, cx: &mut App) {
    if let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() {
        view.update(cx, |p, cx| {
            if p.id == Some(id) {
                p.format_error = Some(message);
                cx.notify();
            }
        });
    }
}

pub(super) fn selected_editor(d: &Desk, w: &Window, cx: &App, id: EntityId) -> bool {
    selected_note(d, w, cx, id, false)
}

fn selected_note(d: &Desk, w: &Window, cx: &App, id: EntityId, reading: bool) -> bool {
    let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
        return false;
    };
    let p = view.read(cx);
    let h = w.window_handle();
    p.id == Some(id)
        && palette::Target::current(d, h) == Some(palette::Target::Editor(id))
        && p.readers.contains_key(&id) == reading
        && !d.window_slides.contains_key(&h.window_id())
        && p.field_sheet.is_none()
        && p.palette.is_none()
        && p.link_choice.is_none()
        && p.picture.is_none()
        && !p.search.input.read(cx).is_composing()
}

pub(super) fn reading_folds(
    d: &Desk,
    w: &Window,
    cx: &mut App,
    id: EntityId,
    name: &str,
    a: &serde_json::Value,
) -> chekakobs_mcp::Reply {
    if !selected_note(d, w, cx, id, true) {
        return Err("Focus the reading view and close dialogs first");
    }
    let view = Root::read(w, cx)
        .view()
        .clone()
        .downcast::<Popout>()
        .map_err(|_| "Window closed")?;
    view.update(cx, |p, cx| {
        let r = p
            .readers
            .get_mut(&id)
            .filter(|r| !r.loading && r.error.is_none())
            .ok_or("Wait for the reading view")?;
        let result = reading::fold_control::request(id, &r.sources, &mut r.rows, name, a)?;
        if name == "desktop_reading_fold_control" {
            cx.notify();
        }
        Ok(result)
    })
}

pub(super) fn window_input(w: &Window, cx: &App) -> Option<Entity<InputState>> {
    let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
    let p = view.read(cx);
    Some(if p.search.focused(w, cx) {
        p.search.input.clone()
    } else {
        p.blank.input.clone()
    })
}

impl Desk {
    pub(crate) fn guard_window_fields(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.guard_property_input(cx)
            || !self.guard_file_edit(cx)
            || !self.guard_file_windows(|_, _| true, cx)
        {
            return false;
        }
        for h in &self.popouts {
            let blocked = h.update(cx, |_, win, cx| {
                let Ok(view) = Root::read(win, cx).view().clone().downcast::<Popout>() else {
                    return false;
                };
                if view.update(cx, |p, cx| p.guard_field_close(cx)) {
                    return false;
                }
                win.activate_window();
                true
            });
            if matches!(blocked, Ok(true)) {
                self.status = "Завершите редактирование свойства в отдельном окне".into();
                cx.notify();
                return false;
            }
        }
        true
    }

    pub(super) fn open_in_window(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.open_window_link(path, None, w, cx)
    }
    pub(super) fn open_window_link(
        &mut self,
        path: String,
        link: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = if let Some(t) = self.tabs.iter().find(|t| t.n.path == path) {
            t.e.entity_id()
        } else {
            let note = match self.v.read(&path) {
                Ok(n) => n,
                Err(e) => {
                    self.status = e;
                    cx.notify();
                    return;
                }
            };
            let tab = self.resume_note_tab(note, w, cx);
            let id = tab.e.entity_id();
            self.tabs.push(tab);
            if let Some(p) = &mut self.split {
                p.state.current.push(path);
            }
            id
        };
        if let Some(link) = link.filter(|l| l.split('|').next().is_some_and(|s| s.contains('#'))) {
            if let Some(h) = self
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == editor)
                .and_then(|t| t.popout)
            {
                self.window_fragment(h, editor, &link, cx);
            } else {
                self.detach_to(vec![editor], None, Default::default(), Some(link), w, cx);
            }
        } else {
            self.detach_editor(editor, None, w, cx);
        }
        cx.notify();
    }

    fn window_fragment(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        link: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(t) = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id && t.popout == Some(h))
        else {
            return false;
        };
        let e = t.e.read(cx);
        if let Some(row) = vault::fragment_row(&e.value(), link) {
            let at = e.text().line_to_byte_idx(row as usize, ropey::LineType::LF);
            self.select_window_at(h, id, Some((row, at..at)), cx);
            true
        } else {
            self.select_window(h, id, cx);
            self.status = format!("Фрагмент не найден · {link}");
            false
        }
    }

    pub(super) fn detach_editor(
        &mut self,
        id: EntityId,
        saved: Option<&vault::Placement>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(h) = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .and_then(|t| t.popout)
        {
            self.select_window(h, id, cx);
            return;
        }
        self.detach_group(vec![id], saved, Default::default(), w, cx)
    }

    pub(super) fn window_tabs(&self, h: AnyWindowHandle) -> Vec<&Tab> {
        let mut tabs = self
            .tabs
            .iter()
            .filter(|t| t.in_window(h))
            .collect::<Vec<_>>();
        tabs.sort_by_key(|t| t.popout_order);
        tabs
    }

    pub(super) fn leaving_window(&mut self, h: AnyWindowHandle, id: EntityId) {
        if let Some(i) = self
            .window_tabs(h)
            .iter()
            .position(|t| t.e.entity_id() == id)
            && let Some(row) = self.window_rows.get_mut(&h.window_id())
        {
            row.slots.close_note(i);
        }
    }

    pub(super) fn reorder_window(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        before: Option<EntityId>,
        cx: &mut Context<Self>,
    ) {
        let mut ids = self
            .window_tabs(h)
            .iter()
            .map(|t| t.e.entity_id())
            .collect::<Vec<_>>();
        if !ids.contains(&id)
            || before == Some(id)
            || before.is_some_and(|next| !ids.contains(&next))
        {
            return;
        }
        ids.retain(|v| *v != id);
        let pos = ids
            .iter()
            .position(|v| Some(*v) == before)
            .unwrap_or(ids.len());
        ids.insert(pos, id);
        for t in self.tabs.iter_mut().filter(|t| t.in_window(h)) {
            t.popout_order = ids.iter().position(|v| *v == t.e.entity_id()).unwrap();
        }
        cx.notify();
    }

    pub(super) fn window_tab(&self, h: AnyWindowHandle) -> Option<&Tab> {
        let tabs = self.tabs.iter().filter(|t| t.in_window(h));
        tabs.clone()
            .find(|t| t.popout_selected)
            .or_else(|| tabs.min_by_key(|t| t.popout_order))
    }

    // Resolve the editor's window before touching the document, including
    // when the selected tab in that window is a different note.
    pub(super) fn in_note_window<R>(
        &self,
        tab: &Tab,
        w: &mut Window,
        cx: &mut App,
        apply: impl FnOnce(&mut Window, &mut App) -> vault::Result<R>,
    ) -> vault::Result<R> {
        if tab.opening || tab.e.read(cx).is_composing() {
            return Err("Дождитесь открытия окна и завершите ввод".into());
        }
        let Some(h) = tab.popout else {
            return apply(w, cx);
        };
        if self
            .window_tab(h)
            .is_some_and(|current| current.e.read(cx).is_composing())
        {
            return Err("Завершите ввод в отдельном окне".into());
        }
        if h == w.window_handle() {
            return apply(w, cx);
        }
        h.update(cx, |_, other, cx| apply(other, cx))
            .map_err(|_| "Окно редактора закрыто".to_owned())?
    }

    pub(super) fn focus_window_slot(
        &mut self,
        h: AnyWindowHandle,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.has_window(h)
            || self.window_slides.contains_key(&h.window_id())
            || self
                .window_tab(h)
                .is_some_and(|t| t.e.read(cx).is_composing())
            || !self
                .window_blanks
                .get(&h.window_id())
                .is_some_and(|b| index < b.len())
        {
            return;
        }
        let activated = h
            .update(cx, |_, other, cx| {
                let Ok(view) = Root::read(other, cx).view().clone().downcast::<Popout>() else {
                    return false;
                };
                view.update(cx, |p, cx| {
                    if p.blank.input.read(cx).is_composing()
                        || p.search.input.read(cx).is_composing()
                        || p.field_sheet.is_some()
                        || p.palette.is_some()
                        || self.window_mentions.get(&h.window_id()).is_some_and(|r| {
                            r.visible
                                && (r.panel.filter.read(cx).is_composing()
                                    || r.index.input.read(cx).is_composing())
                        })
                    {
                        return false;
                    }
                    if p.blank.active != Some(index) && self.linked_tab(h, index).is_some() {
                        p.remember_origin(self, h, cx);
                    }
                    p.blank.dismiss_quick();
                    other.activate_window();
                    cx.notify();
                    true
                })
            })
            .unwrap_or(false);
        if activated && let Some(blanks) = self.window_blanks.get_mut(&h.window_id()) {
            blanks.fill(false);
            blanks[index] = true;
            cx.notify();
        }
    }

    pub(super) fn select_window(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        cx: &mut Context<Self>,
    ) {
        self.select_window_at(h, id, None, cx)
    }

    pub(super) fn select_window_at(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        hit: Option<(u32, std::ops::Range<usize>)>,
        cx: &mut Context<Self>,
    ) {
        self.focus_window_destination(h, id, hit, false, cx)
    }

    pub(super) fn select_window_source(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        hit: (u32, std::ops::Range<usize>),
        cx: &mut Context<Self>,
    ) {
        self.focus_window_destination(h, id, Some(hit), true, cx)
    }

    fn focus_window_destination(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        hit: Option<(u32, std::ops::Range<usize>)>,
        edit: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .window_tab(h)
            .is_some_and(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let Some(editor) = self
            .tabs
            .iter()
            .find(|t| {
                t.in_window(h)
                    && t.e.entity_id() == id
                    && !t.opening
                    && !t.e.read(cx).is_composing()
            })
            .map(|t| t.e.clone())
        else {
            return;
        };
        // Resolve the window and its active input before committing the new tab.
        // The blank-tab search field has its own composition, independent of the notes.
        let result = h.update(cx, |_, other, cx| {
            let Some(input) = window_input(other, cx) else {
                return false;
            };
            if input.read(cx).is_composing()
                || self.window_mentions.get(&h.window_id()).is_some_and(|r| {
                    r.visible
                        && (r.panel.filter.read(cx).is_composing()
                            || r.index.input.read(cx).is_composing())
                })
            {
                return false;
            }
            let Ok(view) = Root::read(other, cx).view().clone().downcast::<Popout>() else {
                return false;
            };
            view.update(cx, |p, cx| {
                p.blank.dismiss_quick();
                p.remember_destination(self, h, id, hit.as_ref().map(|(_, r)| r), edit, cx);
                if edit {
                    p.readers.remove(&id);
                } else if hit.is_some()
                    && let Some(reader) = p.readers.get_mut(&id)
                {
                    reader.follow_selection();
                }
                p.format_error = None;
                cx.notify();
            });
            editor.update(cx, |e, cx| {
                if let Some((row, range)) = hit {
                    let pos = gpui_component::input::Position::new(row, 0);
                    groups::reveal_selection(e, &range, cx);
                    e.set_cursor_position(pos, other, cx);
                    e.set_selected_range(range, cx);
                }
                e.focus(other, cx)
            });
            other.activate_window();
            true
        });
        match result {
            Err(_) => {
                self.archive_window_tabs(h, None, cx);
                for t in self.tabs.iter_mut().filter(|t| t.in_window(h)) {
                    t.return_to_main(cx);
                }
                self.forget_window(h);
                self.status = "Окно редактора закрыто".into();
            }
            Ok(false) => self.status = "Завершите ввод в отдельном окне".into(),
            Ok(true) => {
                if let Some(blanks) = self.window_blanks.get_mut(&h.window_id()) {
                    blanks.fill(false);
                }
                for t in self.tabs.iter_mut().filter(|t| t.in_window(h)) {
                    t.popout_selected = t.e == editor;
                }
            }
        }
        cx.notify();
    }

    // Resolve the entire selection before changing window ownership. A
    // detached note keeps its editor, undo stack, and checkpoint.
    pub(super) fn send_tree_notes(
        &mut self,
        paths: &std::collections::BTreeSet<String>,
        source: &str,
        h: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_window(h)
            || !paths.contains(source)
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return;
        }
        if paths.iter().any(|p| !self.v.contains_note(p)) {
            self.status = "В окно редактора можно перенести только заметки Markdown".into();
            return;
        }
        if self
            .tabs
            .iter()
            .any(|t| paths.contains(&t.n.path) && (t.opening || t.conflict.is_some()))
            || !self.sync(w, cx)
        {
            return;
        }
        let mut indices = std::collections::BTreeMap::new();
        for (i, t) in self.tabs.iter().enumerate() {
            indices.insert(t.n.path.clone(), i);
        }
        let mut pending = Vec::new();
        for path in paths {
            if !indices.contains_key(path) {
                match self.v.read(path) {
                    Ok(n) => {
                        indices.insert(path.clone(), self.tabs.len() + pending.len());
                        pending.push(n);
                    }
                    Err(e) => {
                        self.status = e;
                        return;
                    }
                }
            }
        }
        if h.update(cx, |_, _, _| ()).is_err() {
            return;
        }
        for note in pending {
            self.append_window_note(note, w, cx);
        }
        self.assign_editors(paths.iter().map(|p| indices[p]), indices[source], h, w, cx);
        self.selection = Default::default();
        self.visit_document(source);
    }

    fn append_window_note(&mut self, note: Note, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.split {
            p.state.current.push(note.path.clone());
        }
        let tab = self.resume_note_tab(note, w, cx);
        self.tabs.push(tab);
    }

    pub(super) fn open_window_source(
        &mut self,
        h: AnyWindowHandle,
        note: Note,
        hit: (u32, std::ops::Range<usize>),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        // Use the exact snapshot whose revision and byte range were just checked.
        if !self.has_window(h)
            || !self.v.contains_note(&note.path)
            || h.update(cx, |_, _, _| ()).is_err()
        {
            return Err("Исходная заметка или окно недоступны".into());
        }
        if !self.sync(w, cx) || self.tabs.iter().any(|t| t.n.path == note.path) {
            return Err(
                "Не удалось открыть исходную заметку. Проверьте вкладки в главном окне".into(),
            );
        }
        let path = note.path.clone();
        let index = self.tabs.len();
        self.append_window_note(note, w, cx);
        let id = self.tabs[index].e.entity_id();
        self.assign_editors([index], index, h, w, cx);
        self.selection = Default::default();
        self.visit_document(&path);
        self.select_window_source(h, id, hit, cx);
        Ok(())
    }

    pub(super) fn send_tab(&mut self, h: AnyWindowHandle, w: &mut Window, cx: &mut Context<Self>) {
        self.send_editor(self.active, h, w, cx)
    }
    pub(super) fn send_editor(
        &mut self,
        index: usize,
        h: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_window(h)
            || self
                .tabs
                .get(index)
                .is_none_or(|t| t.opening || t.in_window(h))
            || !self.sync(w, cx)
        {
            return;
        }
        self.assign_editors([index], index, h, w, cx);
    }
    fn assign_editors(
        &mut self,
        indices: impl IntoIterator<Item = usize>,
        selected: usize,
        h: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut rank = self.window_tabs(h).last().map_or(0, |t| t.popout_order + 1);
        let mut previews = Vec::new();
        for i in indices {
            if let Some(old) = self.tabs[i].popout
                && old.window_id() != h.window_id()
            {
                self.leaving_window(old, self.tabs[i].e.entity_id());
            }
            let t = &mut self.tabs[i];
            if t.in_window(h) {
                continue;
            }
            if let Some(old) = t.popout
                && t.popout_selected
            {
                let _ = old.update(cx, |_, other, cx| other.blur(cx));
            }
            t.popout = Some(h);
            t.popout_selected = false;
            t.popout_order = rank;
            rank += 1;
            if i == self.active {
                self.view_focus.focus(w, cx)
            }
            previews.push(t.e.clone());
        }
        self.select_window(h, self.tabs[selected].e.entity_id(), cx);
        self.reload_page(cx);
        for editor in previews {
            self.preview_draft(&editor, cx)
        }
    }

    pub(super) fn detach_group(
        &mut self,
        ids: Vec<EntityId>,
        saved: Option<&vault::Placement>,
        layout: WindowLayout,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.detach_to(ids, saved, layout, None, w, cx)
    }
    fn detach_to(
        &mut self,
        ids: Vec<EntityId>,
        saved: Option<&vault::Placement>,
        WindowLayout {
            blanks,
            mut slots,
            mirrors,
            panel,
            search,
            mut quick_tabs,
            require_link,
        }: WindowLayout,
        fragment: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = ids.first().copied();
        // The layout moves the selected ID to the front for focus. Save a
        // separate strip order now, before editors can disappear or move.
        let requested: std::collections::HashSet<_> = ids.iter().copied().collect();
        let mut members = self
            .tabs
            .iter()
            .filter(|t| requested.contains(&t.e.entity_id()))
            .collect::<Vec<_>>();
        if members.len() != ids.len()
            || members
                .iter()
                .any(|t| t.opening || t.popout.is_some() || t.e.read(cx).is_composing())
        {
            return;
        }
        members.sort_by_key(|t| t.popout_order);
        let selected = members
            .iter()
            .position(|t| Some(t.e.entity_id()) == id)
            .unwrap_or(0);
        let note = members.get(selected);
        let order = members.iter().map(|t| t.e.entity_id()).collect::<Vec<_>>();
        let Some((display_id, bounds)) =
            placement::restore(saved, w.display(cx).map(|d| d.id()), [700., 590.], cx)
        else {
            for t in self
                .tabs
                .iter_mut()
                .filter(|t| requested.contains(&t.e.entity_id()))
            {
                t.return_to_main(cx);
            }
            self.status = "Второй экран недоступен".into();
            return;
        };
        let title = format!(
            "{} — CheKakObs",
            note.map_or(stack::EMPTY_TITLE, |t| t.n.path.as_str())
        );
        // Window creation is asynchronous. Keep the actual tab in its strip
        // until activation succeeds, including the original query and rank.
        let pending_slot = if ids.is_empty() && blanks.is_empty() {
            let Some(i) = self.empty_index() else { return };
            let row = &mut self.main_links[0];
            if !row.links.contains_key(&i) {
                row.quick_tabs.entry(i).or_default();
            }
            Some(linked::SlotIdentity::at(row, i))
        } else {
            None
        };
        let mut blanks = if pending_slot.is_some() {
            vec![true]
        } else {
            blanks
        };
        let mut links = self.restore_mirrors(mirrors, blanks.len());
        let epoch = self.window_epoch.clone();
        let ready = std::rc::Rc::new(std::cell::Cell::new(false));
        let opening = ready.clone();
        let desk = cx.weak_entity();
        let owner = w.window_handle();
        for t in self
            .tabs
            .iter_mut()
            .filter(|t| requested.contains(&t.e.entity_id()))
        {
            t.opening = true;
        }
        let options = WindowOptions {
            display_id,
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(title.clone().into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let scroll = ScrollHandle::new();
        let strip = tabs::Strip::with_scroll(scroll.clone());
        let lease = std::rc::Rc::downgrade(&self.window_openings);
        let pending = cx.open_window(options, move |win, app| {
            let view = app.new(|cx| {
                if let Some(parent) = desk.upgrade() {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                }
                cx.observe_window_activation(win, |p: &mut Popout, w, cx| {
                    if w.is_window_active() {
                        cx.notify();
                    }
                    if !w.is_window_active() {
                        #[cfg(all(test, windows))]
                        let _ = p.desk.read_with(cx, |d, _| {
                            if d.hover
                                .as_ref()
                                .is_some_and(|h| h.in_window(Some(w.window_handle())))
                            {
                                smoke::group_preview::interrupted(d, w)
                            }
                        });
                        p.clear_preview(w, cx)
                    }
                })
                .detach();
                Popout {
                    blank: blanks::Start::new(win, cx),
                    search: search::Panel::new(win, cx, search),
                    marks: false,
                    mark_scroll: Default::default(),
                    link_focus: None,
                    linked_status: Default::default(),
                    picture: None,
                    embed_press: None,
                    history_press: Default::default(),
                    card_history: None,
                    field_cache: Default::default(),
                    field_sheet: None,
                    media_request: Default::default(),
                    reader_find: None,
                    readers: Default::default(),
                    trail: Default::default(),
                    closed: Default::default(),
                    pending_reopen: None,
                    palette: None,
                    link_choice: None,
                    slide_focus: cx.focus_handle(),
                    desk,
                    owner,
                    id,
                    ready,
                    title,
                    strip,
                    format_error: None,
                    resume_editor: false,
                }
            });
            let weak = view.downgrade();
            win.on_window_should_close(app, move |w, cx| {
                weak.update(cx, |s, cx| s.guard_field_close(cx) && s.commit(true, w, cx))
                    .unwrap_or(true)
            });
            app.new(|cx| Root::new(view, win, cx))
        });
        cx.spawn(async move |this, cx| {
            let _lease = lease;
            let result = pending.await;
            opening.set(true);
            let _ = owner.update(cx, |_, w, cx| {
                this.update(cx, |s, cx| {
                    if !Arc::ptr_eq(&epoch, &s.window_epoch) {
                        if let Ok(handle) = result {
                            let _ = handle.update(cx, |_, win, _| win.remove_window());
                        }
                        return;
                    }
                    let mut available = std::collections::HashMap::new();
                    let mut composing = false;
                    for (i, t) in s.tabs.iter_mut().enumerate() {
                        let key = t.e.entity_id();
                        if !requested.contains(&key) || !t.opening {
                            continue;
                        }
                        t.opening = false;
                        if t.popout.is_some() {
                            continue;
                        }
                        if t.e.read(cx).is_composing() {
                            // Keep the live editor and its marked text in the main window.
                            composing = true;
                            t.clear_popout();
                        } else {
                            available.insert(key, i);
                        }
                    }
                    let (indices, focus) = slots.compact_window(
                        order.iter().map(|key| available.get(key).copied()),
                        selected,
                    );
                    match result {
                        Ok(handle) => {
                            links.retain(|_, link| s.link_source(link.source).is_some());
                            if (require_link && links.is_empty())
                                || (indices.is_empty() && blanks.is_empty())
                            {
                                let _ = handle.update(cx, |_, win, _| win.remove_window());
                                cx.notify();
                                return;
                            }
                            if indices.is_empty() && !blanks.contains(&true) {
                                let first = links.keys().next().copied().unwrap_or(0);
                                blanks[first] = true;
                            }
                            let editor = focus.map(|rank| s.tabs[indices[rank]].e.clone());
                            // Only claim the editors once the OS handle is usable.
                            if handle
                                .update(cx, |_, win, cx| {
                                    if !composing {
                                        if !blanks.contains(&true)
                                            && let Some(editor) = &editor
                                        {
                                            editor.update(cx, |e, cx| e.focus(win, cx));
                                        }
                                        win.activate_window();
                                    }
                                })
                                .is_err()
                            {
                                for i in indices {
                                    s.tabs[i].return_to_main(cx);
                                }
                            } else {
                                for (rank, &i) in indices.iter().enumerate() {
                                    let t = &mut s.tabs[i];
                                    t.popout = Some(handle.into());
                                    t.popout_order = rank;
                                    t.popout_selected = focus == Some(rank);
                                }
                                if indices.contains(&s.active) {
                                    s.view_focus.focus(w, cx);
                                    s.reload_page(cx);
                                }
                                if let Some(expected) = pending_slot {
                                    let Some(i) = s.empty_index().filter(|&i| {
                                        expected == linked::SlotIdentity::at(&s.main_links[0], i)
                                            && s.move_progress.is_none()
                                            && s.review.is_none()
                                            && s.picker.is_none()
                                            && !s.tabs.iter().any(|t| t.e.read(cx).is_composing())
                                    }) else {
                                        let _ = handle.update(cx, |_, win, _| win.remove_window());
                                        return;
                                    };
                                    if let Some(q) = s.main_links[0].quick_tabs.get(&i) {
                                        quick_tabs.insert(0, q.borrow().clone());
                                    }
                                    if let Some(link) = s.main_links[0].remove_link(i) {
                                        link.park(&s.v, &s.tabs, &s.linked_sources, cx);
                                        links.insert(0, link);
                                    }
                                    s.take_blank(i, w, cx);
                                }
                                s.popouts.push(handle.into());
                                let quick_tabs = quick_tabs
                                    .into_iter()
                                    .map(|(i, q)| (i, std::rc::Rc::new(std::cell::RefCell::new(q))))
                                    .collect();
                                s.window_rows.insert(
                                    handle.window_id(),
                                    tabs::WindowRow {
                                        slots,
                                        scroll,
                                        links,
                                        quick_tabs,
                                        group: Arc::new(()),
                                        web: None,
                                    },
                                );
                                if !blanks.is_empty() {
                                    s.window_blanks.insert(handle.window_id(), blanks);
                                }
                                if let Some(panel) = panel {
                                    let desk = cx.weak_entity();
                                    cx.defer(move |cx| {
                                        let _ = handle.update(cx, |_, win, cx| {
                                            let _ = desk.update(cx, |d, cx| {
                                                d.restore_window_panel(panel, win, cx)
                                            });
                                        });
                                    });
                                }
                                if let Some(editor) = editor {
                                    if Some(editor.entity_id()) == id
                                        && let Some(link) = fragment.as_deref()
                                    {
                                        s.window_fragment(
                                            handle.into(),
                                            editor.entity_id(),
                                            link,
                                            cx,
                                        );
                                    }
                                    s.preview_draft(&editor, cx);
                                }
                            }
                        }
                        Err(e) => {
                            for i in indices {
                                s.tabs[i].return_to_main(cx);
                            }
                            s.status = e.to_string();
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }
}

impl Tab {
    pub(super) fn in_window(&self, h: AnyWindowHandle) -> bool {
        self.popout
            .is_some_and(|other| other.window_id() == h.window_id())
    }
}

impl Popout {
    fn preview_link(&self, id: EntityId, e: &MouseMoveEvent, w: &Window, cx: &mut Context<Self>) {
        if e.modifiers.control || e.modifiers.platform {
            let _ = self.desk.update(cx, |s, cx| {
                let h = w.window_handle();
                if s.workspace.page_preview
                    && let Some(t) = s.window_tab(h).filter(|t| t.e.entity_id() == id)
                    && let Some(target) = t.hover_link(e, cx)
                {
                    s.editor_preview(target, e, t.e.clone(), Some(h), cx)
                }
            });
        }
    }
    fn show_window_links(&self, id: EntityId, cx: &mut Context<Self>) {
        let owner = self.owner;
        let _ = self.desk.update(cx, |s, cx| {
            s.linked_route(owner, cx, move |s, w, cx| {
                s.action(Cmd::WindowLinked(id, id), w, cx);
            })
        });
    }
    fn over_preview(&self, w: &Window, cx: &App) -> bool {
        self.desk
            .read_with(cx, |d, _| {
                d.hover.as_ref().is_some_and(|h| {
                    h.in_window(Some(w.window_handle())) && h.over_card(w.mouse_position())
                })
            })
            .unwrap_or_default()
    }
    fn clear_preview(&self, w: &Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        if self
            .desk
            .read_with(cx, |d, _| {
                d.hover.as_ref().is_some_and(|p| p.in_window(Some(h)))
            })
            .unwrap_or_default()
        {
            let _ = self.desk.update(cx, |d, cx| d.dismiss_hover(cx));
        }
    }
    fn reorder(
        &self,
        drag: &tabs::DragTab,
        before: Option<EntityId>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let _ = self
            .desk
            .update(cx, |d, cx| d.reorder_window(h, drag.editor, before, cx));
    }

    fn select(&mut self, id: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let _ = self.desk.clone().update(cx, |d, cx| {
            if d.window_tab(h).is_some_and(|t| t.e.read(cx).is_composing()) {
                return;
            }
            if !d
                .tabs
                .iter()
                .any(|t| t.in_window(h) && t.e.entity_id() == id)
            {
                return;
            }
            self.remember_destination(d, h, id, None, false, cx);
            if let Some(blanks) = d.window_blanks.get_mut(&h.window_id()) {
                blanks.fill(false);
            }
            for t in d.tabs.iter_mut().filter(|t| t.in_window(h)) {
                t.popout_selected = t.e.entity_id() == id;
                if t.popout_selected {
                    t.e.update(cx, |e, cx| e.focus(w, cx));
                }
            }
            if let Some(t) = d.window_tab(h) {
                d.visit_document(&t.n.path.clone());
            }
            self.id = Some(id);
            self.format_error = None;
            cx.notify();
        });
    }

    fn compare(&self, id: EntityId, w: &Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let _ = self.owner.update(cx, |_, parent, cx| {
            let _ = self.desk.update(cx, |d, cx| {
                if d.move_progress.is_some()
                    || !d
                        .tabs
                        .iter()
                        .any(|t| t.in_window(h) && t.e.entity_id() == id && t.conflict.is_some())
                    || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
                {
                    return;
                }
                // Refocusing a comparison must not discard pending merge choices.
                if d.review.is_none() {
                    d.review_action(conflict::Action::Show(id), parent, cx);
                }
                parent.activate_window();
                cx.notify();
            });
        });
    }

    fn compose(&self, id: EntityId, extract: bool, w: &mut Window, cx: &mut Context<Self>) {
        let handle = w.window_handle();
        let _ = self.owner.update(cx, |_, parent, cx| {
            let _ = self.desk.update(cx, |d, cx| {
                if d.window_tab(handle).is_some_and(|t| t.e.entity_id() == id) {
                    d.compose_editor(id, extract, parent, cx);
                    parent.activate_window();
                    cx.notify();
                }
            });
        });
    }

    fn commit(&self, close: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.release(close, true, None, w, cx)
    }

    fn release(
        &self,
        close: bool,
        all: bool,
        target: Option<EntityId>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if close && self.blank.input.read(cx).is_composing() {
            return false;
        }
        let h = w.window_handle();
        self.owner
            .update(cx, |_, parent, cx| {
                self.desk
                    .update(cx, |s, cx| {
                        let Some(id) = s.window_tab(h).map(|t| t.e.entity_id()) else {
                            if close {
                                s.archive_window_tabs(h, Some(&self.closed), cx);
                                s.forget_window(h);
                                cx.notify();
                            }
                            return true;
                        };
                        let selected = id;
                        let id = target.unwrap_or(selected);
                        let background = !all
                            && (id != selected
                                || s.window_blanks
                                    .get(&h.window_id())
                                    .is_some_and(|tabs| tabs.contains(&true)));
                        let Some(rank) = s
                            .tabs
                            .iter()
                            .find(|t| t.in_window(h) && t.e.entity_id() == id)
                            .map(|t| t.popout_order)
                        else {
                            return false;
                        };
                        // A conflict elsewhere must not make every window unclosable.
                        // First settle the shared writer, then checkpoint only the
                        // editors affected by this save or close.
                        if !s.finish_periodic(cx) {
                            s.checkpoint_except(&[], cx);
                            cx.notify();
                            return false;
                        }
                        let skip: Vec<_> = s
                            .tabs
                            .iter()
                            .filter(|t| !t.in_window(h) || (!all && t.e.entity_id() != id))
                            .map(|t| t.e.entity_id())
                            .collect();
                        if !s.sync_except(&skip, parent, cx) {
                            cx.notify();
                            return false;
                        }
                        if close {
                            if all {
                                s.archive_window_tabs(h, Some(&self.closed), cx);
                                s.window_blanks.remove(&h.window_id());
                            } else {
                                s.leaving_window(h, id);
                            }
                            if !background {
                                w.blur(cx);
                            }
                            let mut refresh = false;
                            for (i, t) in s.tabs.iter_mut().enumerate() {
                                if t.in_window(h) && (all || t.e.entity_id() == id) {
                                    t.return_to_main(cx);
                                    refresh |= i == s.active;
                                }
                            }
                            if refresh {
                                s.reload_page(cx);
                                if s.graph.is_none() && s.picker.is_none() {
                                    s.focus_document(parent, cx);
                                }
                            }
                            if background {
                                cx.notify();
                                return false;
                            }
                            // Prefer the next note; closing the last one selects its predecessor.
                            if let Some(t) = s
                                .tabs
                                .iter_mut()
                                .filter(|t| t.in_window(h))
                                .min_by_key(|t| {
                                    (t.popout_order < rank, t.popout_order.abs_diff(rank))
                                })
                            {
                                t.popout_selected = true;
                                t.e.update(cx, |e, cx| e.focus(w, cx));
                                cx.notify();
                                return false;
                            }
                        }
                        if close {
                            if let Some(first) = s
                                .window_blanks
                                .get_mut(&h.window_id())
                                .and_then(|b| b.first_mut())
                            {
                                *first = true;
                                cx.notify();
                                return false;
                            }
                            if !all {
                                s.archive_window_tabs(h, Some(&self.closed), cx);
                            }
                            s.forget_window(h);
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(true)
            })
            .unwrap_or(false)
    }

    fn finish(&mut self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.guard_field_close(cx) && self.release(true, all, None, w, cx) {
            w.remove_window();
        }
    }
}
impl Render for Popout {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(all(windows, test))]
        crate::smoke::synthetic_input::isolate(w);
        let Some(parent) = self.desk.upgrade() else {
            w.remove_window();
            return div();
        };
        let s = parent.read(cx);
        if let Some(message) = &s.move_progress {
            self.retain_field_input(cx);
            self.picture = None;
            s.hide_window_video(w.window_handle());
            self.palette = None;
            self.blank.dismiss_quick();
            self.resume_editor = true;
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(s.panel())
                .child(message.clone());
        }
        let h = w.window_handle();
        let t = s.window_tab(h);
        let id = t.map(|t| t.e.entity_id());
        let blank = s
            .window_blanks
            .get(&h.window_id())
            .and_then(|b| b.iter().position(|&a| a));
        if w.is_window_active() {
            s.remember_window_tab(h, id, blank);
        }
        let linked = blank.and_then(|i| s.linked_tab(h, i));
        let quick_source = linked
            .as_ref()
            .map(|l| l.source)
            .or(id.filter(|_| blank.is_none()));
        if self.blank.quick.is_some()
            && (self.blank.quick != quick_source
                || !s.workspace.quick_switcher
                || s.window_slides.contains_key(&h.window_id()))
        {
            self.blank.dismiss_quick();
            self.resume_editor = true;
        }
        if !s.workspace.bookmarks_enabled {
            self.marks = false;
        }
        if !s.workspace.live {
            self.card_history = None;
        }
        if blank.is_some() || s.window_slides.contains_key(&h.window_id()) || self.id != id {
            self.picture = None;
            self.embed_press = None;
            self.card_history = None;
        }
        if self.picture.as_ref().is_some_and(|p| Some(p.id) != id) {
            self.picture = None;
        }
        if blank.is_some()
            || !s.workspace.properties
            || s.window_slides.contains_key(&h.window_id())
            || id.is_some_and(|id| self.readers.contains_key(&id))
            || self
                .field_sheet
                .as_ref()
                .is_some_and(|f| Some(f.source.id) != id)
        {
            self.retain_field_input(cx);
            if self.field_sheet.is_some() {
                s.hide_window_video(h);
                return self.detached_field_form(&parent, w, cx);
            }
        }
        if self
            .field_cache
            .borrow()
            .as_ref()
            .is_some_and(|f| Some(f.id) != id)
            || !t.is_some_and(|t| t.live.1.property_rows.get() > 0)
        {
            self.field_cache.get_mut().take();
        }
        if let Some(show) = s.window_slides.get(&h.window_id()) {
            if Some(show.source) == id && blank.is_none() && s.workspace.slides {
                self.resume_editor = true;
                return div()
                    .relative()
                    .size_full()
                    .font_family(crate::fonts::UI)
                    .text_color(rgb(if s.appearance.light {
                        0x272433
                    } else {
                        0xeeeaf9
                    }))
                    .track_focus(&self.slide_focus)
                    .capture_key_down(cx.listener(|p, e: &KeyDownEvent, w, cx| {
                        cx.stop_propagation();
                        w.prevent_default();
                        let target = p
                            .desk
                            .read_with(cx, |d, _| {
                                d.window_slides.get(&w.window_handle().window_id())?.key(e)
                            })
                            .ok()
                            .flatten();
                        if let Some(target) = target {
                            p.step_show(target, w, cx)
                        }
                    }))
                    .child(s.slide_view(show, w, cx, Self::step_show));
            }
            w.defer(cx, move |w, cx| {
                let _ = parent.update(cx, |d, cx| {
                    d.window_slides.remove(&w.window_handle().window_id());
                    cx.notify();
                });
            });
            return div();
        }
        if id.is_none() && blank.is_none() {
            if self.ready.get() {
                let desk = self.desk.clone();
                let history = self.closed.clone();
                w.defer(cx, move |w, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        if d.window_tab(h).is_some() {
                            return;
                        }
                        if let Some(first) = d
                            .window_blanks
                            .get_mut(&h.window_id())
                            .and_then(|b| b.first_mut())
                        {
                            *first = true;
                        } else {
                            d.archive_window_tabs(h, Some(&history), cx);
                            d.forget_window(h);
                            w.remove_window();
                        }
                        cx.notify();
                    });
                });
            }
            return div();
        }
        if self.link_choice.as_ref().is_some_and(|p| {
            if p.rail.is_some() {
                !p.valid(s, h, cx)
            } else {
                p.linked != linked.as_ref().map(|l| l.visit_id) || Some(p.source) != quick_source
            }
        }) {
            self.link_choice = None;
        }
        let editor = t.map(|t| t.e.clone());
        if self.palette.as_ref().is_some_and(|p| !p.valid(s, h)) {
            self.close_palette(w, cx);
        }
        let restore = self.blank.active.is_some() && blank.is_none();
        self.blank_focus(blank, linked.is_some(), w, cx);
        let linked_editor = self.sync_linked(linked.as_ref(), &parent, w, cx);
        let linked_active = linked.is_some();
        self.sync_quick_results(&parent, cx);
        self.sync_search(&parent, cx);
        if blank.is_none()
            && self.field_sheet.is_none()
            && (self.id != id || self.resume_editor || restore)
            && let Some(editor) = editor
        {
            self.resume_editor = false;
            self.id = id;
            self.format_error = None;
            editor.update(cx, |e, cx| e.focus(w, cx));
        }
        self.restore_reopened(w, cx);
        if blank.is_none() {
            self.sync_reader(&parent, h, w, cx);
        }
        let d = parent.read(cx);
        let counts_enabled =
            w.viewport_size().width >= px(610.) && d.workspace.words && d.appearance.status;
        let revision = linked
            .as_ref()
            .filter(|_| counts_enabled)
            .and_then(|link| d.link_source(link.source))
            .map(|source| source.n.rev.clone());
        self.linked_status.sync(
            linked_editor.as_ref().zip(revision.as_deref()),
            counts_enabled,
            |p| &mut p.linked_status,
            cx,
        );
        let show_counts = blank.is_none() && counts_enabled;
        let (links, rail, block_panels) = parent.update(cx, |d, cx| {
            if show_counts
                && let Some(tab) = d
                    .tabs
                    .iter_mut()
                    .find(|t| Some(t.e.entity_id()) == id && t.in_window(h))
            {
                tab.update_window_counts(self.readers.contains_key(&tab.e.entity_id()), cx);
            }
            let reader = id
                .filter(|_| blank.is_none())
                .and_then(|id| self.readers.get(&id));
            let queue = reader.map(reader::Reader::pdf_queue);
            if d.pdf.windows.get(&h.window_id()) != queue.as_ref() {
                if let Some(queue) = queue {
                    d.pdf.windows.insert(h.window_id(), queue);
                } else {
                    d.pdf.windows.remove(&h.window_id());
                }
                cx.notify();
            }
            let figures = reader.map(|r| r.figures.as_slice()).unwrap_or_default();
            if d.figures
                .windows
                .get(&h.window_id())
                .map(Vec::as_slice)
                .unwrap_or_default()
                != figures
            {
                if figures.is_empty() {
                    d.figures.windows.remove(&h.window_id());
                } else {
                    d.figures.windows.insert(h.window_id(), figures.to_vec());
                }
                cx.notify();
            }
            let images = reader.map(|r| r.images.as_slice()).unwrap_or_default();
            let zoom = self.picture.as_ref().map(|p| &p.path);
            let changed = d.pictures.window_zoom.get(&h.window_id()) != zoom;
            if changed {
                if let Some(path) = zoom {
                    d.pictures.window_zoom.insert(h.window_id(), path.clone());
                } else {
                    d.pictures.window_zoom.remove(&h.window_id());
                }
            }
            if changed
                || d.pictures
                    .window_paths
                    .get(&h.window_id())
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    != images
            {
                if images.is_empty() {
                    d.pictures.window_paths.remove(&h.window_id());
                } else {
                    d.pictures
                        .window_paths
                        .insert(h.window_id(), images.to_vec());
                }
                d.images(false, cx);
            }
            let mut panels = d.window_block_panels(
                h,
                self.owner,
                id.zip(reader)
                    .map(|(id, r)| (id, r.rows.as_slice(), &r.sources)),
                id.filter(|_| blank.is_none() && reader.is_none()),
                cx,
            );
            if let Some((i, panel)) = d.window_video_panel(
                h,
                self.owner,
                id.zip(reader)
                    .map(|(id, r)| (id, r.rows.as_slice(), &r.sources)),
                cx,
            ) {
                panels.insert(i, panel);
            }
            d.sync_rail_index(w, cx);
            d.sync_tag_views(cx);
            d.sync_tag_filter(Some(h.window_id()), w, cx);
            let query = self.search.input.read(cx).value();
            (
                d.window_links(h, self.owner, cx),
                d.mention_rail(h, self.owner, reader, &query, cx),
                panels,
            )
        });
        let s = parent.read(cx);
        let t = s.window_tab(h);
        let ordered = s.window_tabs(h);
        let names = tabs::tab_names(&ordered);
        let ids: Vec<_> = ordered.iter().map(|t| t.e.entity_id()).collect();
        self.readers.retain(|key, _| ids.contains(key));
        self.trail.retain(&ids, s.window_rows.get(&h.window_id()));
        let reading = blank.is_none() && id.is_some_and(|id| self.readers.contains_key(&id));
        let index = ids.iter().position(|v| Some(*v) == id).unwrap_or_default();
        let blanks = s
            .window_blanks
            .get(&h.window_id())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let count = blanks.len();
        let slots = s
            .window_rows
            .get(&h.window_id())
            .map(|r| r.slots.clone())
            .unwrap_or_default();
        let visual = slots.visual(blank.map_or(index, |i| ids.len() + i), ids.len(), 0);
        self.strip
            .select(Some((if blank.is_some() { None } else { id }, visual)));

        let title = format!(
            "{} — CheKakObs",
            if let Some(link) = &linked {
                link.path(s)
            } else if blank.is_some() {
                stack::EMPTY_TITLE
            } else {
                t.map_or(stack::EMPTY_TITLE, |t| t.n.path.as_str())
            }
        );
        if self.title != title {
            w.set_window_title(&title);
            self.title = title;
        }
        let font = crate::fonts::note(s.appearance.mono);
        let size = px(s.appearance.font as f32);
        let hover = s.selected();
        let dirty = t.is_some_and(|t| t.e.read(cx).value().as_ref() != t.n.text);
        let conflict = t
            .filter(|t| blank.is_none() && t.conflict.is_some())
            .or_else(|| ordered.iter().copied().find(|t| t.conflict.is_some()));
        if self.reader_find.as_ref().is_some_and(|f| {
            blank.is_some() || id != Some(f.owner) || !self.readers.contains_key(&f.owner)
        }) {
            self.reader_find = None;
        }
        let reader = id.and_then(|id| self.readers.get(&id));
        let status = if linked_active {
            self.format_error
                .clone()
                .unwrap_or_else(|| "Связанный вид · только чтение".into())
        } else if blank.is_some() {
            self.format_error
                .clone()
                .unwrap_or_else(|| stack::EMPTY_TITLE.into())
        } else if let Some(error) = t.and_then(|t| t.conflict.as_ref()) {
            error.clone()
        } else if t.is_some_and(|tab| tab.picture_paste.pending()) {
            "Подготовка изображения…".into()
        } else if let Some(err) = &self.format_error {
            err.clone()
        } else if let Some(error) = reader.and_then(|r| r.error.as_ref()) {
            error.clone()
        } else if reader.is_some_and(|r| r.loading) {
            "Обновление страницы…".into()
        } else if ordered.iter().any(|tab| tab.e.read(cx).is_composing()) {
            "Завершите ввод перед сохранением или закрытием".into()
        } else if dirty {
            "Изменено".into()
        } else {
            "Сохранено".into()
        };
        let surface = s
            .workspace
            .sync_scroll
            .then(|| self.scroll_surface(s, h, cx))
            .flatten();
        s.observe_window_scroll(
            div(),
            self.desk.clone(),
            Some(cx.weak_entity()),
            surface.into_iter().collect(),
        )
        .size_full()
        .flex()
        .flex_col()
        .font_family(crate::fonts::UI)
        .text_sm()
        .bg(rgb(if s.appearance.light {
            0xffffff
        } else {
            0x1e1e20
        }))
        .text_color(rgb(if s.appearance.light {
            0x272433
        } else {
            0xeeeaf9
        }))
        .on_scroll(cx.listener(|p, _, w, cx| {
            if !p.over_preview(w, cx) {
                p.clear_preview(w, cx)
            }
        }))
        .capture_any_mouse_down(cx.listener(|p, _, w, cx| {
            if !p.over_preview(w, cx) {
                p.clear_preview(w, cx)
            }
        }))
        .on_modifiers_changed(cx.listener(move |p, e: &ModifiersChangedEvent, w, cx| {
            if p.over_preview(w, cx) {
                return;
            }
            if !e.modifiers.control && !e.modifiers.platform {
                p.clear_preview(w, cx)
            } else if let Some(id) = id.filter(|_| blank.is_none()) {
                p.preview_link(
                    id,
                    &MouseMoveEvent {
                        position: w.mouse_position(),
                        modifiers: e.modifiers,
                        pressed_button: None,
                    },
                    w,
                    cx,
                )
            }
        }))
        .on_mouse_move(cx.listener(|p, e: &MouseMoveEvent, w, cx| {
            if p.desk
                .read_with(cx, |s, _| {
                    s.hover.as_ref().is_some_and(|h| {
                        !h.in_window(Some(w.window_handle())) || !h.keep_at(e.position)
                    })
                })
                .unwrap_or_default()
            {
                let _ = p.desk.update(cx, |s, cx| s.dismiss_hover(cx));
            }
        }))
        .when(
            self.picture.is_none()
                && self.field_sheet.is_none()
                && self.palette.is_none()
                && self.blank.quick.is_none()
                && !reading
                && self.link_choice.is_none()
                && !self.search.focused(w, cx)
                && !s.rail_focused(w, cx)
                && blank.is_none()
                && !s.linked_backlinks.iter().any(|l| {
                    s.linked_window(l) == Some(h.window_id())
                        && l.panel.filter.read(cx).focus_handle(cx).is_focused(w)
                }),
            |d| {
                use gpui_component::input::{Enter, IndentInline, OutdentInline};
                d.capture_action(cx.listener(|s, _: &gpui_component::input::Copy, w, cx| {
                    s.editor_action(w, cx, |d, w, cx| {
                        d.range_key(crate::formatting::RangeKey::Copy, true, w, cx)
                    });
                }))
                .capture_action(cx.listener(|s, _: &gpui_component::input::Cut, w, cx| {
                    s.editor_action(w, cx, |d, w, cx| {
                        d.range_key(crate::formatting::RangeKey::Cut, true, w, cx)
                    });
                }))
                .capture_action(cx.listener(|s, _: &gpui_component::input::Delete, w, cx| {
                    s.editor_action(w, cx, |d, w, cx| {
                        d.range_key(crate::formatting::RangeKey::Clear, true, w, cx)
                    });
                }))
                .capture_action(
                    cx.listener(|s, _: &gpui_component::input::Backspace, w, cx| {
                        s.editor_action(w, cx, |d, w, cx| {
                            if d.list_key(vault::ListKey::Backspace, true, w, cx) {
                                return Ok(true);
                            }
                            d.range_key(crate::formatting::RangeKey::Clear, true, w, cx)
                        });
                    }),
                )
                .capture_action(cx.listener(|s, _: &gpui_component::input::Paste, w, cx| {
                    s.editor_action(w, cx, |d, w, cx| d.try_note_paste(true, w, cx));
                }))
                .capture_action(cx.listener(|s, e: &Enter, w, cx| {
                    if !e.secondary {
                        s.editor_action(w, cx, |d, w, cx| {
                            if d.table_enter(e.shift, true, w, cx)? {
                                return Ok(true);
                            }
                            let key = if e.shift { vault::ListKey::Continue } else { vault::ListKey::Enter };
                            Ok(d.list_key(key, true, w, cx))
                        });
                    }
                }))
                .capture_action(cx.listener(|s, _: &IndentInline, w, cx| {
                    s.list_action(vault::ListKey::Indent, w, cx)
                }))
                .capture_action(cx.listener(|s, _: &OutdentInline, w, cx| {
                    s.list_action(vault::ListKey::Outdent, w, cx)
                }))
            },
        )
        .capture_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
            if s.history_press.suppress_repeat(e) {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            if s.picture.is_some() {
                if e.keystroke.key == "escape" {
                    s.close_picture(cx);
                } else if let Some(picture) = &s.picture {
                    picture.viewport.key(&e.keystroke.key);
                    cx.notify();
                }
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            if s.field_sheet.is_some() {
                s.field_key(e, w, cx);
                return;
            }
            if s.link_choice.is_some() {
                s.link_key(e, w, cx);
                return;
            }
            if s.blank.quick.is_some() {
                s.blank_key(e, w, cx);
                return;
            }
            if s.palette.is_some() {
                s.palette_key(e, w, cx);
                return;
            }
            if s.search_key(e, w, cx) || s.reference_key(e, w, cx) {
                return;
            }
            let dismiss = e.keystroke.key == "escape"
                && s.desk
                    .read_with(cx, |d, _| {
                        d.hover.as_ref().is_some_and(|h| {
                            h.in_window(Some(w.window_handle())) && h.result.is_some()
                        })
                    })
                    .unwrap_or(false);
            s.clear_preview(w, cx);
            if dismiss {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            if let Ok(Some((panel, composing))) = s.desk.read_with(cx, |d, cx| {
                let h = w.window_handle().window_id();
                let p = d
                    .window_mentions
                    .get(&h)
                    .filter(|r| r.visible)
                    .map(|r| &r.panel)
                    .into_iter()
                    .chain(
                        d.linked_backlinks
                            .iter()
                            .filter(|l| d.linked_window(l) == Some(h))
                            .map(|l| &l.panel),
                    )
                    .find(|p| p.filter.read(cx).focus_handle(cx).is_focused(w))?;
                Some((p.filter.entity_id(), p.filter.read(cx).is_composing()))
            }) {
                if !composing && e.keystroke.key == "escape" {
                    let _ = s.desk.update(cx, |d, cx| {
                        d.mention_op(Some(panel), backlinks::Op::Filter, w, cx);
                    });
                    w.prevent_default();
                    cx.stop_propagation();
                }
                return;
            }
            if linked_active
                && hotkeys::chord(&e.keystroke).as_deref() == Some("Ctrl+F")
                && s.desk
                    .read_with(cx, |d, _| d.resolve_shortcut("Ctrl+F").is_none())
                    .unwrap_or(false)
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    s.window_command(Cmd::FindInNote(false), palette::Source::Key(false), w, cx);
                }
                return;
            }
            if reading && blank.is_none() {
                if reading::find::Host::find_key(s, e, w, cx) {
                    return;
                }
                if hotkeys::chord(&e.keystroke).as_deref() == Some("Ctrl+F")
                    && s.desk
                        .read_with(cx, |d, _| d.resolve_shortcut("Ctrl+F").is_none())
                        .unwrap_or(false)
                {
                    cx.stop_propagation();
                    w.prevent_default();
                    if !e.is_held
                        && let Some(id) = s.id
                    {
                        s.start_reader_find(id, w, cx);
                    }
                    return;
                }
            }
            if reading && s.reader_scroll(e, w, cx) {
                return;
            }
            if !reading && blank.is_none() && s.card_key(e, w, cx) {
                return;
            }
            // Let the input method own candidate navigation and confirmation.
            if blank.is_none()
                && s.desk
                    .read_with(cx, |d, cx| {
                        d.window_tab(w.window_handle())
                            .is_some_and(|t| t.e.read(cx).is_composing())
                    })
                    .unwrap_or(false)
            {
                return;
            }
            if blank.is_none()
                && !e.is_held
                && !reading
                && slash::slash_key(&e.keystroke)
                && s.open_slash(w, cx)
            {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            if blank.is_some() && !linked_active && s.blank_key(e, w, cx) {
                return;
            }
            let Some(key) = hotkeys::chord(&e.keystroke) else {
                return;
            };
            let Ok(Some(cmd)) = s.desk.read_with(cx, |d, _| {
                d.resolve_shortcut(&key)
                    .filter(|cmd| d.module_available(cmd))
            }) else {
                return;
            };
            if matches!(cmd, Cmd::Palette) {
                if !e.is_held {
                    s.open_palette(w, cx)
                }
            } else if !s.window_command(cmd, palette::Source::Key(e.is_held), w, cx) {
                return;
            }
            cx.stop_propagation();
            w.prevent_default();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .p_2()
                .bg(s.panel())
                .child(
                    self.strip
                        .row()
                        .id("window-tabs")
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_x_scroll()
                        .track_scroll(&self.strip.scroll)
                        .capture_any_mouse_up(tabs::outside)
                        .on_mouse_up_out(MouseButton::Left, tabs::outside)
                        .on_drop(cx.listener(|s, drag: &empty_tabs::EmptyDrag, w, cx| {
                            let _ = s
                                .desk
                                .update(cx, |d, cx| d.reorder_window_blank(drag, w, cx));
                        }))
                        .on_drop(cx.listener(|s, drag: &tabs::DragTab, w, cx| {
                            s.reorder(drag, None, w, cx)
                        }))
                        .children((0..ordered.len() + count).map(|pos| {
                            let i = slots.logical(pos, ordered.len(), 0);
                            if let Some(tab) = ordered.get(i) {
                                let next = tab.e.entity_id();
                                let weak = cx.weak_entity();
                                let pinned = tab.window_pinned();
                                let path = tab.n.path.clone();
                                let owner = self.owner;
                                let desk = self.desk.clone();
                                let accent = s.accent();
                                div()
                                    .id(("editor-tab", next))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_none()
                                    .max_w(px(210.))
                                    .truncate()
                                    .tooltip({
                                        let path = path.clone();
                                        move |w, cx| {
                                            gpui_component::tooltip::Tooltip::new(path.clone())
                                                .build(w, cx)
                                        }
                                    })
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(blank.is_none() && Some(next) == id, |d| {
                                        d.bg(hover).text_color(s.accent())
                                    })
                                    .hover(move |d| d.bg(hover))
                                    .when(pinned, |d| d.child("◆ "))
                                    .child(div().min_w_0().truncate().child(
                                        if tab.conflict.is_some() {
                                            format!("⚠ {}", names[i])
                                        } else {
                                            names[i].clone()
                                        },
                                    ))
                                    .when(blank.is_none() && Some(next) == id, |row| {
                                        row.child(
                                            div()
                                                .id(("close-window-editor", next))
                                                .role(Role::Button)
                                                .aria_label("Закрыть вкладку в этом окне")
                                                .flex_none()
                                                .size(px(19.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_sm()
                                                .hover(|item| item.bg(rgba(0x98989a44)))
                                                .child(s.glyph(Icon::Close, 14.))
                                                .tooltip(|w, cx| {
                                                    gpui_component::tooltip::Tooltip::new(
                                                        "Закрыть вкладку в этом окне",
                                                    )
                                                    .build(w, cx)
                                                })
                                                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                                                    cx.stop_propagation();
                                                    w.prevent_default();
                                                })
                                                .on_click(cx.listener(move |p, _, w, cx| {
                                                    cx.stop_propagation();
                                                    p.close_note_tab(next, w, cx);
                                                })),
                                        )
                                    })
                                    .on_drag(tabs::DragTab::detached(tab), move |drag, _, w, cx| {
                                        drag.begin(desk.clone(), owner, w, cx)
                                    })
                                    .drag_over::<tabs::DragTab>(move |d, _, _, _| {
                                        d.border_l_2().border_color(accent)
                                    })
                                    .on_drop(cx.listener(move |s, drag: &tabs::DragTab, w, cx| {
                                        cx.stop_propagation();
                                        s.reorder(drag, Some(next), w, cx)
                                    }))
                                    .on_click(cx.listener(move |s, _, w, cx| s.select(next, w, cx)))
                                    .on_mouse_down(
                                        MouseButton::Middle,
                                        cx.listener(move |p, _, w, cx| {
                                            cx.stop_propagation();
                                            w.prevent_default();
                                            p.close_note_tab(next, w, cx);
                                        }),
                                    )
                                    .context_menu(move |menu, _, cx| {
                                        let available = weak
                                            .read_with(cx, |p, _| p.closed.available())
                                            .unwrap_or(false);
                                        let pin = weak.clone();
                                        let window = weak.clone();
                                        let duplicate = weak.clone();
                                        let close = weak.clone();
                                        let reopen = weak.clone();
                                        let menu = menu
                                            .item(
                                                PopupMenuItem::new(if pinned {
                                                    "Открепить вкладку"
                                                } else {
                                                    "Закрепить вкладку"
                                                })
                                                .on_click(move |_, w, cx| {
                                                    let _ = pin
                                                        .update(cx, |p, cx| p.pin_tab(next, w, cx));
                                                }),
                                            )
                                            .item(
                                                PopupMenuItem::new("Открыть связанный вид")
                                                    .on_click(move |_, w, cx| {
                                                        let _ = duplicate.update(cx, |p, cx| {
                                                            let h = w.window_handle();
                                                            let _ = p.desk.update(cx, |d, cx| {
                                                                if d.has_window(h)
                                                                    && d.move_progress.is_none()
                                                                    && d.review.is_none()
                                                                    && d.window_tabs(h).iter().any(
                                                                        |t| t.e.entity_id() == next,
                                                                    )
                                                                    && !p
                                                                        .blank
                                                                        .input
                                                                        .read(cx)
                                                                        .is_composing()
                                                                    && !d.window_tab(h).is_some_and(
                                                                        |t| {
                                                                            t.e.read(cx)
                                                                                .is_composing()
                                                                        },
                                                                    )
                                                                {
                                                                    d.duplicate_in_window(
                                                                        h, next, None, cx,
                                                                    );
                                                                }
                                                            });
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(
                                                    "Открыть связанный вид в новом окне",
                                                )
                                                .on_click(move |_, w, cx| {
                                                    let _ = window.update(cx, |p, cx| {
                                                        p.duplicate_window(
                                                            palette::Target::Editor(next),
                                                            w,
                                                            cx,
                                                        )
                                                    });
                                                }),
                                            )
                                            .item(
                                                PopupMenuItem::new("Закрыть вкладку в этом окне")
                                                    .on_click(move |_, w, cx| {
                                                        let _ = close.update(cx, |p, cx| {
                                                            p.close_note_tab(next, w, cx)
                                                        });
                                                    }),
                                            );
                                        let menu = palette::note_menu(
                                            menu,
                                            &weak,
                                            h,
                                            palette::Target::Editor(next),
                                            None,
                                            cx,
                                        );
                                        let menu = closed::group::menu(
                                            menu,
                                            &weak,
                                            h,
                                            palette::Target::Editor(next),
                                            cx,
                                        );
                                        if !available {
                                            return menu;
                                        }
                                        menu.item(
                                            PopupMenuItem::new("Открыть закрытую вкладку")
                                                .on_click(move |_, w, cx| {
                                                    let _ = reopen
                                                        .update(cx, |p, cx| p.reopen_local(w, cx));
                                                }),
                                        )
                                    })
                                    .into_any_element()
                            } else {
                                let i = i - ordered.len();
                                let active = blanks[i];
                                let link = s.linked_tab(h, i);
                                let weak = cx.weak_entity();
                                let owner = self.owner;
                                let desk = self.desk.clone();
                                let identity = linked::SlotIdentity::detached(s, h, i);
                                let middle = identity.clone();
                                let label: SharedString = (if let Some(link) = &link {
                                    format!(
                                        "{}↗ {}",
                                        if link.pinned.get() { "◆ " } else { "" },
                                        link.path(s)
                                            .rsplit('/')
                                            .next()
                                            .unwrap_or_default()
                                            .trim_end_matches(".md")
                                    )
                                } else {
                                    stack::EMPTY_TITLE.to_owned()
                                })
                                .into();
                                let drag = empty_tabs::EmptyDrag::detached(
                                    desk.clone(),
                                    s.window_epoch.clone(),
                                    &self.blank.input,
                                    i,
                                    count,
                                    blank,
                                    identity.clone(),
                                    label.clone(),
                                );
                                div()
                                    .id(("window-blank", i))
                                    .when(active, |d| {
                                        #[cfg(all(test, windows))]
                                        let d = smoke::toolbar_point(d, 80213);
                                        d
                                    })
                                    .on_drag(drag, move |drag, _, w, cx| {
                                        tabs::begin_drag(drag, desk.clone(), owner, w, cx)
                                    })
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_none()
                                    .py_2()
                                    .px_3()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(active, |d| d.bg(hover).text_color(s.accent()))
                                    .hover(move |d| d.bg(hover))
                                    .child(label)
                                    .when(active, |d| {
                                        d.child(
                                            div()
                                                .id(("close-window-blank", i))
                                                .child("×")
                                                .on_click(cx.listener(|s, _, w, cx| {
                                                    cx.stop_propagation();
                                                    s.close_blank(false, w, cx);
                                                })),
                                        )
                                    })
                                    .on_click(
                                        cx.listener(move |s, _, w, cx| {
                                            s.pick_blank(Some(i), w, cx)
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Middle,
                                        cx.listener(move |p, _, w, cx| {
                                            cx.stop_propagation();
                                            w.prevent_default();
                                            p.close_blank_at(
                                                Some((i, count, middle.clone())),
                                                false,
                                                w,
                                                cx,
                                            );
                                        }),
                                    )
                                    .context_menu(move |menu, _, cx| {
                                        let close = weak.clone();
                                        let expected = identity.clone();
                                        let menu = if let Some(link) = link.clone() {
                                            let menu = palette::note_menu(
                                                menu,
                                                &weak,
                                                h,
                                                palette::Target::Blank(i),
                                                Some(link.visit_id),
                                                cx,
                                            );
                                            let pin = weak.clone();
                                            let window = weak.clone();
                                            let check = identity.clone();
                                            let title = if link.pinned.get() {
                                                "Открепить вкладку"
                                            } else {
                                                "Закрепить вкладку"
                                            };
                                            menu.item(PopupMenuItem::new(title).on_click(
                                                move |_, w, cx| {
                                                    let _ = pin.update(cx, |p, cx| {
                                                        p.pin_link(i, Some(&link), w, cx)
                                                    });
                                                },
                                            ))
                                            .item(
                                                PopupMenuItem::new(
                                                    "Открыть связанный вид в новом окне",
                                                )
                                                .on_click(move |_, w, cx| {
                                                    let _ = window.update(cx, |p, cx| {
                                                        if p.desk
                                                            .read_with(cx, |d, _| {
                                                                linked::SlotIdentity::detached(
                                                                    d, h, i,
                                                                ) == check
                                                            })
                                                            .unwrap_or(false)
                                                        {
                                                            p.duplicate_window(
                                                                palette::Target::Blank(i),
                                                                w,
                                                                cx,
                                                            );
                                                        }
                                                    });
                                                }),
                                            )
                                        } else {
                                            menu
                                        };
                                        let menu = menu.item(
                                            PopupMenuItem::new("Закрыть вкладку").on_click(
                                                move |_, w, cx| {
                                                    let _ = close.update(cx, |p, cx| {
                                                        p.close_blank_at(
                                                            Some((i, count, expected.clone())),
                                                            false,
                                                            w,
                                                            cx,
                                                        )
                                                    });
                                                },
                                            ),
                                        );
                                        let menu = closed::group::menu(
                                            menu,
                                            &weak,
                                            h,
                                            palette::Target::Blank(i),
                                            cx,
                                        );
                                        if !weak
                                            .read_with(cx, |p, _| p.closed.available())
                                            .unwrap_or(false)
                                        {
                                            return menu;
                                        }
                                        let reopen = weak.clone();
                                        menu.item(
                                            PopupMenuItem::new("Открыть закрытую вкладку")
                                                .on_click(move |_, w, cx| {
                                                    let _ = reopen
                                                        .update(cx, |p, cx| p.reopen_local(w, cx));
                                                }),
                                        )
                                    })
                                    .into_any_element()
                            }
                        })),
                )
                .when(
                    blank.is_none() && s.workspace.slides && !s.audio.busy(),
                    |d| {
                        d.child(
                            div()
                                .id("present-window")
                                .px_2()
                                .py_2()
                                .cursor_pointer()
                                .rounded_md()
                                .hover(move |d| d.bg(hover))
                                .child("▷")
                                .tooltip(|w, cx| {
                                    gpui_component::tooltip::Tooltip::new("Начать презентацию")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(|p, _, w, cx| {
                                    p.window_command(
                                        Cmd::Slides,
                                        palette::Source::Key(false),
                                        w,
                                        cx,
                                    );
                                })),
                        )
                    },
                )
                .when(s.workspace.bookmarks_enabled, |row| {
                    row.child(
                        div()
                            .id("window-bookmarks")
                            .role(Role::Button)
                            .aria_label("Закладки")
                            .p_2()
                            .rounded_md()
                            .cursor_pointer()
                            .when(self.marks, |b| b.bg(hover))
                            .hover(move |d| d.bg(hover))
                            .child(s.glyph(Icon::Bookmark, 16.))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("Закладки").build(w, cx)
                            })
                            .on_click(cx.listener(|p, _, w, cx| {
                                p.window_command(
                                    Cmd::Bookmarks,
                                    palette::Source::Key(false),
                                    w,
                                    cx,
                                );
                            })),
                    )
                })
                .when(s.workspace.search_enabled, |row| {
                    row.child(
                        div()
                            .id("window-content-search")
                            .role(Role::Button)
                            .aria_label("Поиск по содержимому")
                            .px_2()
                            .py_2()
                            .cursor_pointer()
                            .rounded_md()
                            .hover(move |d| d.bg(hover))
                            .child("Поиск")
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("Поиск по содержимому")
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(|p, _, w, cx| {
                                p.window_command(Cmd::Search, palette::Source::Key(false), w, cx);
                            })),
                    )
                })
                .child(
                    div()
                        .id("window-tab-menu")
                        .role(Role::Button)
                        .aria_label("Меню вкладки")
                        .px_2()
                        .py_2()
                        .cursor_pointer()
                        .rounded_md()
                        .hover(move |d| d.bg(hover))
                        .child("⋯")
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new("Меню вкладки").build(w, cx)
                        })
                        .on_click(cx.listener(|p, _, w, cx| {
                            p.window_command(Cmd::Menu, palette::Source::Key(false), w, cx);
                        })),
                )
                .child(
                    div()
                        .id("new-window-tab")
                        .px_3()
                        .py_2()
                        .cursor_pointer()
                        .rounded_md()
                        .hover(move |d| d.bg(hover))
                        .child("+")
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(stack::EMPTY_TITLE).build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, w, cx| s.pick_blank(None, w, cx))),
                )
                .child(self.closed_button(s, cx))
                .children([false, true].map(|recent| {
                    s.window_tab_button(recent)
                        .on_click(cx.listener(move |p, _, w, cx| {
                            let cmd = if recent {
                                Cmd::RecentTabs
                            } else {
                                Cmd::FindTabs
                            };
                            p.window_command(cmd, palette::Source::Key(false), w, cx);
                        }))
                }))
                .child(
                    div()
                        .id("return")
                        .when(blank.is_some(), |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 80212);
                            d
                        })
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .child(if linked_active {
                            "К редактору"
                        } else {
                            "Вернуть в основное окно"
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(source) = quick_source.filter(|_| linked_active) {
                                s.jump_to_writer(source, w, cx)
                            } else if blank.is_some() {
                                s.close_blank(true, w, cx)
                            } else {
                                s.finish(false, w, cx)
                            }
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .when(self.marks, |row| row.child(self.marks_view(s, h, cx)))
                .when(!self.marks, |row| row.children(self.search_view(s, cx)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .when(blank.is_some() && !linked_active, |d| {
                            d.child(self.start_page(s, cx))
                        })
                        .when_some(linked.as_ref(), |d, link| {
                            d.child(self.linked_body(link, linked_editor.as_ref(), h, s, cx))
                        })
                        .when_some(t.filter(|_| blank.is_none()), |d, t| {
                            let id = t.e.entity_id();
                            let path = note_path::NotePath::detached(
                                s,
                                self.desk.clone(),
                                self.owner,
                                h,
                                t,
                                None,
                            );
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .w_full()
                                    .px_3()
                                    .pb_4()
                                    .pt_1()
                                    .flex_1()
                                    .min_h_0()
                                    .when(s.workspace.header, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .w_full()
                                                .h(px(36.))
                                                .mb_2()
                                                .child(self.travel_button(true, s, cx))
                                                .child(self.travel_button(false, s, cx))
                                                .child(path.trail())
                                                .when(s.workspace.properties && !reading, |b| {
                                                    b.child(self.field_button(t, cx))
                                                })
                                                .child(
                                                    div()
                                                        .id("reader-toggle")
                                                        .px_2()
                                                        .py_1()
                                                        .cursor_pointer()
                                                        .rounded_md()
                                                        .hover(|b| b.bg(s.selected()))
                                                        .child(if reading {
                                                            "Правка"
                                                        } else {
                                                            "Чтение"
                                                        })
                                                        .on_click(cx.listener(|p, _, w, cx| {
                                                            p.toggle_reader(w, cx)
                                                        })),
                                                )
                                                .when(reading, |b| {
                                                    b.child(
                                                        div()
                                                            .id("reader-refresh")
                                                            .px_2()
                                                            .py_1()
                                                            .cursor_pointer()
                                                            .child("Обновить")
                                                            .on_click(cx.listener(
                                                                |p, _, w, cx| {
                                                                    p.refresh_reader(w, cx)
                                                                },
                                                            )),
                                                    )
                                                })
                                                .when(s.workspace.composer && !reading, |d| {
                                                    let extract =
                                                        !t.e.read(cx).selected_range().is_empty();
                                                    d.child(
                                                        div()
                                                            .id("compose-window")
                                                            .flex_none()
                                                            .text_sm()
                                                            .cursor_pointer()
                                                            .px_2()
                                                            .py_1()
                                                            .rounded_md()
                                                            .hover(|d| d.bg(s.selected()))
                                                            .child(if extract {
                                                                "Извлечь…"
                                                            } else {
                                                                "Объединить…"
                                                            })
                                                            .on_click(cx.listener(
                                                                move |p, _, w, cx| {
                                                                    p.compose(id, extract, w, cx)
                                                                },
                                                            )),
                                                    )
                                                }),
                                        )
                                    })
                                    .when(s.workspace.show_title(), |d| {
                                        d.child(path.title(s, None))
                                    })
                                    .when(reading, |b| {
                                        b.child(
                                            div()
                                                .flex_1()
                                                .min_h_0()
                                                .w_full()
                                                .text_size(size)
                                                .font_family(font)
                                                .when(s.workspace.readable, |b| {
                                                    b.max_w(px(s.workspace.readable_width() as f32))
                                                })
                                                .child(self.reader_view(s, id, block_panels, cx)),
                                        )
                                    })
                                    .when(!reading, |b| {
                                        b.child(
                                            div()
                                                .w_full()
                                                .when(s.workspace.readable, |d| {
                                                    d.max_w(px(s.workspace.readable_width() as f32))
                                                })
                                                .flex_1()
                                                .min_h_0()
                                                .font_family(font)
                                                .text_size(size)
                                                .id(("live-window", id))
                                                .capture_key_down(cx.listener(move |p, ev: &KeyDownEvent, w, cx| {
                                                    if live::CardCommand::shortcut(ev) && p.id == Some(id) && !p.readers.contains_key(&id)
                                                        && p.desk.update(cx, |d,cx| {
                                                            d.window_tab(w.window_handle()).is_some_and(|t|
                                                                t.e.entity_id()==id && t.surface().keyboard_card_menu(d,ev,w,cx))
                                                        }).unwrap_or(false) {
                                                        cx.stop_propagation();
                                                        w.prevent_default();
                                                    }
                                                }))
                                                .on_action(cx.listener(move |p, command: &live::CardCommand, w, cx| {
                                                    if p.id != Some(id) || p.readers.contains_key(&id) || p.field_sheet.is_some() || p.palette.is_some() || p.picture.is_some() || p.link_choice.is_some() {return;}
                                                    let hit = p.desk.read_with(cx, |d,cx| {
                                                        d.window_tab(w.window_handle())?.surface().card_command(d,command,cx)
                                                    });
                                                    if let Ok(Some((page,action))) = hit {
                                                        p.activate_window_hit(id,live::WindowHit::Card(page,action),w,cx);
                                                    } else {
                                                        p.format_error = Some("Команда недоступна. Откройте меню вложения заново".into());
                                                        cx.notify();
                                                    }
                                                }))
                                                .on_action(cx.listener(move |p, action: &editor_menu::Run, w, cx| {
                                                    if p.id != Some(id) || p.readers.contains_key(&id) || p.field_sheet.is_some() || p.palette.is_some() || p.picture.is_some() || p.link_choice.is_some() {
                                                        return;
                                                    }
                                                    let _ = p.desk.update(cx, |d, cx| {
                                                        if d.window_tab(w.window_handle()).is_some_and(|t| t.e.entity_id() == id) {
                                                            p.format_error = d.run_editor_menu(id, action, w, cx).err();
                                                        }
                                                    });
                                                    cx.notify();
                                                }))
                                                .capture_any_mouse_down(cx.listener(
                                                    move |p, ev: &MouseDownEvent, w, cx| {
                                                        p.embed_down(id, ev, w, cx)
                                                    },
                                                ))
                                                .capture_any_mouse_up(cx.listener(
                                                    move |p, ev: &MouseUpEvent, w, cx| {
                                                        p.embed_up(id, ev, w, cx)
                                                    },
                                                ))
                                                .on_mouse_move(cx.listener(
                                                    move |p, e: &MouseMoveEvent, w, cx| {
                                                        p.preview_link(id, e, w, cx)
                                                    },
                                                ))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(
                                                        move |s, ev: &MouseDownEvent, w, cx| {
                                                            let _ =
                                                                s.desk.read_with(cx, |d, cx| {
                                                                    if let Some(t) = d
                                                                        .window_tab(
                                                                            w.window_handle(),
                                                                        )
                                                                        .filter(|t| {
                                                                            t.e.entity_id() == id
                                                                        })
                                                                    {
                                                                        t.live_press(ev, cx)
                                                                    }
                                                                });
                                                        },
                                                    ),
                                                )
                                                .on_click(cx.listener(
                                                    move |s, ev: &ClickEvent, w, cx| {
                                                        let Some(hit) = s
                                                            .desk
                                                            .read_with(cx, |d, cx| {
                                                                d.window_tab(w.window_handle())
                                                                    .filter(|t| {
                                                                        t.e.entity_id() == id
                                                                    })
                                                                    .and_then(|t| {
                                                                        t.live_hit(ev, cx)
                                                                    })
                                                            })
                                                            .ok()
                                                            .flatten()
                                                        else {
                                                            return;
                                                        };
                                                        cx.stop_propagation();
                                                        match hit {
                                                            live::Hit::Tag(name, toggle) => {
                                                                s.search_tag(&name, toggle, w, cx);
                                                            }
                                                            live::Hit::Link(cmd) => {
                                                                s.route_link(cmd, w, cx)
                                                            }
                                                            live::Hit::Footnote(at, range) => {
                                                                let _ =
                                                                    s.desk.update(cx, |d, cx| {
                                                                        d.follow_editor_marker(
                                                                            id, at, range, w, cx,
                                                                        )
                                                                    });
                                                            }
                                                            live::Hit::Task(mark) => {
                                                                let _ =
                                                                    s.desk.update(cx, |d, cx| {
                                                                        s.format_error = d
                                                                            .toggle_live(
                                                                                id, mark, w, cx,
                                                                            )
                                                                            .err();
                                                                    });
                                                                cx.notify();
                                                            }
                                                        }
                                                    },
                                                ))
                                                .child(
                                                    Editor::new(&t.e)
                                                        .context_menu(editor_menu::builder(self.desk.clone(), id))
                                                        .size_full()
                                                        .appearance(false)
                                                        .bordered(false)
                                                        .font_family(font)
                                                        .text_size(size)
                                                        .aria_label("Текст заметки"),
                                                )
                                                .when(
                                                    s.workspace.live
                                                        && s.workspace.properties
                                                        && t.live.1.property_rows.get() > 0,
                                                    |body| {
                                                        body.relative().child(
                                                            div()
                                                                .absolute()
                                                                .inset_0()
                                                                .overflow_hidden()
                                                                .child(
                                                                    self.inline_fields(t, s, cx),
                                                                ),
                                                        )
                                                    },
                                                )
                                                .when(
                                                    s.workspace.live
                                                        && self.field_sheet.is_none()
                                                        && self.palette.is_none()
                                                        && self.blank.quick.is_none()
                                                        && self.link_choice.is_none(),
                                                    |body| {
                                                        let view = cx.weak_entity();
                                                        body.relative().child(
                                                            live::grips::editor_layer(
                                                                id,
                                                                self.desk.clone(),
                                                                Some(h),
                                                                move |message, cx| {
                                                                    let _ =
                                                                        view.update(cx, |p, cx| {
                                                                            if p.id == Some(id) {
                                                                                p.format_error =
                                                                                    message;
                                                                                cx.notify();
                                                                            }
                                                                        });
                                                                },
                                                            ),
                                                        )
                                                    },
                                                ),
                                        )
                                    }),
                            )
                        }),
                )
                .children(rail),
        )
        .children(links)
        .when(s.audio.busy(), |d| d.child(self.recording_bar(s, h, cx)))
        .child(
            div()
                .bg(s.panel())
                .px_4()
                .py_1()
                .text_color(s.accent())
                .flex()
                .items_center()
                .gap_2()
                .when(
                    s.workspace.recorder && !s.audio.busy() && blank.is_none(),
                    |d| {
                        d.child(self.record_button(
                            "window-record",
                            "● Запись",
                            Cmd::StartRecording,
                            cx,
                        ))
                    },
                )
                .when(s.workspace.palette, |d| {
                    d.child(
                        div()
                            .id("window-palette")
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(move |d| d.bg(hover))
                            .child("Команды")
                            .on_click(cx.listener(|p, _, w, cx| p.open_palette(w, cx))),
                    )
                })
                .when_some(quick_source.filter(|_| s.has_rail()), |d, _| {
                    d.child(
                        div()
                            .id("window-show-links")
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(move |d| d.bg(hover))
                            .child("Правая панель")
                            .on_click(cx.listener(move |p, _, w, cx| {
                                p.window_command(
                                    Cmd::ToggleRight,
                                    palette::Source::Key(false),
                                    w,
                                    cx,
                                );
                            })),
                    )
                })
                .when_some(conflict, |d, tab| {
                    let target = tab.e.entity_id();
                    let label = if s.review.is_some() {
                        "К открытому сравнению".to_string()
                    } else {
                        format!("Сравнить версии · {}", tab.n.path)
                    };
                    let button = div()
                        .id("popout-compare")
                        .max_w(relative(0.65))
                        .truncate()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .bg(hover)
                        .cursor_pointer()
                        .hover(|d| d.underline())
                        .on_click(cx.listener(move |p, _, w, cx| p.compare(target, w, cx)))
                        .child(label);
                    #[cfg(all(test, windows))]
                    let button = smoke::toolbar_point(button, 188530);
                    d.child(button)
                })
                .child(div().flex_1().min_w_0().truncate().child(status))
                .when_some(t.filter(|_| show_counts && conflict.is_none()), |d, t| {
                    d.child(t.window_counts())
                })
                .when(linked_active && counts_enabled, |d| {
                    d.child(self.linked_status.label())
                }),
        )
        .children(s.hover_card_in(Some(h), Some(self.owner), w, cx))
        .children(self.palette_view(s, h, cx))
        .children(self.quick_view(s, cx))
        .children(self.link_view(s, cx))
        .children(self.field_overlay(s, true, cx))
        .children(self.picture_view(s, cx))
        .children(s.present_window_video(
            h,
            self.picture.is_some()
                || self.field_sheet.is_some()
                || self.palette.is_some()
                || self.blank.quick.is_some()
                || self.link_choice.is_some()
                || s.hover.as_ref().is_some_and(|p| p.in_window(Some(h))),
        ))
    }
}

impl Popout {
    fn list_action(&mut self, key: vault::ListKey, w: &mut Window, cx: &mut Context<Self>) {
        self.editor_action(w, cx, |d, w, cx| {
            use vault::ListKey::{Indent, Outdent};
            if matches!(key, Indent | Outdent) && d.window_table_tab(key == Outdent, w, cx)? {
                return Ok(true);
            }
            Ok(d.list_key(key, true, w, cx))
        })
    }

    fn editor_action(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) -> vault::Result<bool>,
    ) {
        let Ok(result) = self.desk.update(cx, |d, cx| run(d, w, cx)) else {
            return;
        };
        // A rejected table edit must not fall through to a literal paste or indent.
        if !matches!(result, Ok(false)) {
            self.format_error = result.err();
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
        }
    }
}
