use super::*;
mod blanks;
mod title;
pub(crate) type QuickSubmission = Box<
    dyn FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) -> Result<Option<String>, &'static str>,
>;

pub(crate) fn capture_strip(h: AnyWindowHandle, cx: &mut App) -> Option<vault::StripPosition> {
    h.update(cx, |_, w, cx| {
        tabs::position::capture(tab_viewport(w, cx)?.0)
    })
    .ok()
    .flatten()
}

pub(crate) fn tab_viewport(
    w: &Window,
    cx: &App,
) -> Option<(tabs::StripViewport, stack::TabPalette)> {
    let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
    let popout = view.read(cx);
    Some((popout.strip.viewport(), popout.stack_labels.palette))
}
mod block_choice;
mod files;
pub(super) use files::{ExplorerDrag, TreeDelivery, files_dragging, transfer_menu};
mod marks;
pub(super) fn restore_bookmark_focus(w: &mut Window, cx: &mut App) {
    w.defer(cx, |w, cx| {
        if let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() {
            view.update(cx, |p, cx| {
                if p.desk
                    .read_with(cx, |d, _| d.mark_edit.is_some())
                    .unwrap_or(true)
                {
                    return;
                }
                if p.marks {
                    p.mark_cursor.focus.focus(w, cx);
                } else if p.files.visible {
                    p.file_focus.focus(w, cx);
                } else if p.search.visible {
                    p.search.input.update(cx, |q, cx| q.focus(w, cx));
                } else {
                    p.close_palette(w, cx);
                }
            });
        }
    });
}
mod search;
pub(crate) use search::WindowSearchDrag;
pub(crate) use search::open_result;
pub(super) use search::snapshot_search;
mod closed;
mod completion;
mod embeds;
pub(crate) mod fields;
pub(super) mod linked;
mod links;
pub(super) mod mentions;
mod navigation;
pub(super) use self::navigation::editor_jump;
pub(super) use self::navigation::snapshot_navigation;
mod palette;
pub(crate) use palette::{DailyOrigin, ShortcutOpen};
mod history;
mod presentation;
mod proposals;
mod reader;
mod reader_actions;
mod recording;
mod references;
mod status_bar;
pub(super) mod transfer;
pub(crate) use references::PAGE as OUTLINE_PAGE;

#[derive(Default)]
pub(super) struct WindowLayout {
    // A drag also supplies a placement, but should focus its new window.
    pub restoring: bool,
    pub strip_position: Option<vault::StripPosition>,
    pub sidebar_positions: vault::SidebarPositions,
    pub stacked: bool,
    pub graph_editor_id: Option<usize>,
    // A duplicate-view command has no useful fallback if the source disappears.
    // Saved windows can still contain unrelated blank tabs and search state.
    pub require_link: bool,
    pub quick_tabs: std::collections::BTreeMap<usize, vault::QuickTab>,
    pub panel: Option<vault::WindowPanel>,
    pub search: Option<vault::WindowSearch>,
    pub navigation: vault::WindowNavigation,
    pub readers: Vec<(Entity<EditorState>, vault::View)>,
    pub reading_search: Option<crate::layout::reading_search::Saved>,
    pub blanks: Vec<bool>,
    pub slots: vault::EmptySlots,
    pub mirrors: std::collections::BTreeMap<usize, vault::Visit>,
}

// A document has exactly one EditorState, one checkpoint and one writer.
// The main surface displays a linked reading view while the editor is away.
pub(super) struct Popout {
    pane_width: crate::fonts::PaneWidth,
    desk: WeakEntity<Desk>,
    owner: AnyWindowHandle,
    id: Option<EntityId>,
    ready: std::rc::Rc<std::cell::Cell<bool>>,
    title: String,
    strip: tabs::Strip,
    stack_labels: stack::Labels,
    trail: navigation::Trail,
    closed: closed::Closed,
    pending_reopen: Option<(EntityId, Option<vault::View>)>,
    format_error: Option<String>,
    resume_editor: bool,
    blank: blanks::Start,
    input_language: vault::UiLanguage,
    search: search::Panel,
    file_focus: FocusHandle,
    files: files::Explorer,
    marks: bool,
    last_left: Option<&'static str>,
    mark_scroll: UniformListScrollHandle,
    mark_cursor: bookmarks::Cursor,
    link_focus: Option<EntityId>,
    linked_status: words::LinkedStatus,
    outgoing_count: words::OutgoingCount,
    palette: Option<palette::Palette>,
    link_choice: Option<links::Choice>,
    block_choice: Option<block_choice::Pending>,
    picture: Option<embeds::Picture>,
    embed_press: Option<(EntityId, live::WindowPress)>,
    history_press: hotkeys::HistoryPress,
    card_history: Option<embeds::History>,
    field_cache: std::cell::RefCell<Option<std::rc::Rc<fields::Snapshot>>>,
    field_sheet: Option<fields::Sheet>,
    pending_property: Option<crate::properties::mirror::Jump>,
    media_request: std::rc::Rc<()>,
    reader_find: Option<reading::find::Find>,
    reading_count: words::ReadingCount,
    reader_selection: reading::selection::Selection,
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

pub(crate) fn selected_note(d: &Desk, w: &Window, cx: &App, id: EntityId, reading: bool) -> bool {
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

pub(super) fn snapshot_reader(
    h: AnyWindowHandle,
    t: &Tab,
    cx: &mut App,
) -> Option<vault::DetachedReading> {
    h.update(cx, |_, w, cx| {
        let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
        view.read(cx).readers.get(&t.e.entity_id())?.snapshot(t, cx)
    })
    .ok()
    .flatten()
}

pub(super) fn snapshot_reading_search(
    h: AnyWindowHandle,
    tab: &Tab,
    cx: &mut App,
) -> Option<vault::ReadingSearch> {
    let id = tab.e.entity_id();
    h.update(cx, |_, w, cx| {
        let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
        let p = view.read(cx);
        let reader = p.readers.get(&id)?;
        if let Some(saved) = &reader.moving_search {
            return saved.matches(tab).then(|| saved.search.clone());
        }
        if p.id != Some(id) || p.blank.active.is_some() {
            return None;
        }
        p.reader_find
            .as_ref()
            .filter(|f| f.owner == id)?
            .snapshot(cx)
    })
    .ok()
    .flatten()
}

pub(super) fn reading_folds(
    d: &Desk,
    w: &mut Window,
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
            .filter(|r| {
                d.window_tab(w.window_handle())
                    .is_some_and(|t| r.current_for(t, cx))
            })
            .ok_or("Wait for the reading view")?;
        if name.starts_with("desktop_reading_code") {
            let result = r.code.request(
                id,
                &r.sources,
                &r.rows,
                &d.selection_hidden(&r.rows),
                name,
                a,
                w,
            )?;
            if name == "desktop_reading_code_control" {
                cx.notify();
            }
            return Ok(result);
        }
        if name.starts_with("desktop_reading_selection") {
            let hidden = d.selection_hidden(&r.rows);
            if !r.scroll.displays(&r.map, &d.appearance) {
                return Err("Wait for the reading window to paint");
            }
            let result = p
                .reader_selection
                .request(id, &r.scroll, &r.sources, &r.rows, &hidden, name, a, cx)?;
            if name == "desktop_reading_selection_control" && a["operation"] == "openSelection" {
                if p.reader_find.as_ref().is_some_and(|f| f.composing(cx)) {
                    return Err("Finish IME composition first");
                }
                let (target, action) = p
                    .reader_selection
                    .editor_target(&r.sources, &r.rows, &hidden)
                    .ok_or("Select literal text or cells in one complete table")?;
                let run = p.reader_source_runner(id, Some(target), cx);
                run(action, w, cx);
                return Ok(serde_json::json!({"dispatched":true}));
            }
            if name == "desktop_reading_selection_control" && a["operation"] == "find" {
                use reading::find::Host;
                if p.reader_find.as_ref().is_some_and(|f| f.composing(cx)) {
                    return Err("Finish IME composition first");
                }
                let seed = p.reader_selection.find_text(&r.sources, &r.rows, &hidden);
                let scroll = r.scroll.clone();
                let focus = r.focus.clone();
                p.start_find(id, scroll, focus, d.appearance.language, seed, w, cx);
            }
            if name.ends_with("_control") {
                cx.notify();
            }
            return Ok(result);
        }
        let panel = reading::metadata::panel(&d.workspace, &r.scroll, r.map.as_deref());
        if name.starts_with("desktop_reading_propert") {
            if d.window_tab(w.window_handle())
                .is_none_or(|t| t.conflict.is_some())
            {
                return Err("Resolve the note conflict first");
            }
            let writable = d
                .window_tab(w.window_handle())
                .is_some_and(|t| !t.opening && t.e.read(cx).is_editable());
            let (reply, action) = panel
                .ok_or("No visible properties header")?
                .actions(d, &r.path, id, writable, name, a)?;
            if let Some((click, m)) = action {
                let window = w.window_handle();
                let owner = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = owner
                            .update(cx, |p, cx| p.activate_reader_property(id, click, m, w, cx));
                    });
                });
            }
            return Ok(reply);
        }
        let result = reading::fold_control::request(
            id,
            &r.sources,
            &mut r.rows,
            panel,
            d.workspace.folding(),
            d.appearance.light,
            name,
            a,
        )?;
        if name == "desktop_reading_fold_control" {
            r.scroll.remember_folds(&r.rows);
            if let Some(find) = p.reader_find.as_ref().filter(|f| f.owner == id) {
                find.invalidate_layout();
            }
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
        self.guard_window_fields_for(false, cx)
    }

    pub(crate) fn guard_window_fields_for(
        &mut self,
        ending_session: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_property_input(cx)
            || !self.guard_base_blocks(None, cx)
            || !self.guard_file_edit(cx)
            || !self.guard_file_windows(|_, _| true, cx)
        {
            return false;
        }
        let lang = self.appearance.language;
        for h in &self.popouts {
            let checked = h.update(cx, |_, win, cx| {
                let view = Root::read(win, cx)
                    .view()
                    .clone()
                    .downcast::<Popout>()
                    .ok()?;
                let result = view.update(cx, |p, cx| {
                    if ending_session && p.blank_composing(cx) {
                        return Err(lang.text(
                            "Завершите ввод в отдельном окне",
                            "Finish composing text in the other window",
                        ));
                    }
                    if !p.guard_field_close(cx) {
                        return Err(lang.text(
                            "Завершите редактирование свойства в отдельном окне",
                            "Finish editing the property in the other window",
                        ));
                    }
                    Ok(())
                });
                if result.is_err() {
                    win.activate_window();
                }
                Some(result)
            });
            // An operation initiated by a popout may already hold its window.
            // Session exit must account for every window before discarding it.
            let message = match checked.ok().flatten() {
                Some(Ok(())) => continue,
                Some(Err(message)) => message,
                None if !ending_session => continue,
                None => lang.text(
                    "Не удалось проверить отдельное окно. Повторите попытку",
                    "Could not check the other window. Try again",
                ),
            };
            self.status = message.into();
            cx.notify();
            return false;
        }
        true
    }

    /// Preserve the source tab and its unsaved text when opening a quick result.
    pub(super) fn quick_note_window(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.note_window_at(path, None, w, cx)
    }

    pub(super) fn note_window_at(
        &mut self,
        path: &str,
        fragment: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        if !self.v.contains_note(path)
            || self.jump_busy(cx)
            || self.recovery_in_progress()
            || !self.guard_file_edit(cx)
        {
            return Err(lang
                .text("Заметка недоступна или занята", "Note unavailable or busy")
                .into());
        }
        let source = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path)
            .map(|t| t.e.entity_id());
        if let Some(id) = source {
            let from = self.selected_link(false).filter(|link| link.source == id);
            let view = self
                .duplicate_view(id, from.map(|link| link.as_ref()), cx)
                .ok_or_else(|| {
                    lang.text("Дождитесь открытия заметки", "Wait for the note to open")
                })?;
            self.dismiss_picker(w, cx);
            self.detach_to(
                vec![],
                None,
                WindowLayout {
                    require_link: true,
                    blanks: vec![true],
                    mirrors: [(0, vault::Visit::At(Box::new(view)))].into(),
                    ..Default::default()
                },
                fragment,
                w,
                cx,
            );
        } else {
            let note = self.read_note_for_tab(path)?;
            let tab = self.new_window_tab(note, w, cx);
            let id = tab.e.entity_id();
            self.dismiss_picker(w, cx);
            self.tabs.push(tab);
            if let Some(split) = &mut self.split {
                split.state.current.push(path.to_owned());
            }
            self.detach_to(vec![id], None, Default::default(), fragment, w, cx);
        }
        cx.notify();
        Ok(())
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
            let note = match self.read_note_for_tab(&path) {
                Ok(n) => n,
                Err(e) => {
                    self.status = e;
                    cx.notify();
                    return;
                }
            };
            let tab = self.new_window_tab(note, w, cx);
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
                let _ = self.window_fragment(h, editor, &link, cx);
            } else {
                self.detach_to(vec![editor], None, Default::default(), Some(link), w, cx);
            }
        } else {
            self.detach_editor(editor, None, w, cx);
        }
        cx.notify();
    }

    pub(crate) fn window_fragment(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        link: &str,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let linked = matches!(palette::Target::current(self,h), Some(palette::Target::Blank(i))
            if self.linked_tab(h,i).is_some_and(|l| l.source == id));
        let Some(t) = self.link_source(id).filter(|t| linked || t.in_window(h)) else {
            return Err(self
                .appearance
                .language
                .text("Окно заметки закрыто", "Note window closed")
                .into());
        };
        let e = t.e.read(cx);
        let row = match crate::navigation::fragment_destination(
            &e.value(),
            link,
            self.appearance.language,
        ) {
            Ok(crate::navigation::FragmentJump::Line(row)) => row,
            Ok(crate::navigation::FragmentJump::Choose(query)) => {
                if !linked {
                    self.select_window(h, id, cx);
                }
                return self.queue_block_choice(h, id, query, cx);
            }
            Err(error) => {
                if !linked {
                    self.select_window(h, id, cx);
                }
                self.status = error.clone();
                return Err(error);
            }
        };
        let at = e.text().line_to_byte_idx(row as usize, ropey::LineType::LF);
        if linked {
            return self.window_match(h, id, Some((row, at..at)), false, cx);
        }
        self.select_window_at(h, id, Some((row, at..at)), cx);
        Ok(())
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
        if !self.guard_move_note(id, cx) {
            return;
        }
        let mut layout = WindowLayout::default();
        if let Some(tab) = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id && t.reading)
        {
            let view = tab.capture(&tab.e, cx);
            layout.reading_search = self
                .moving_reader_search(tab, &view, cx)
                .map(|(_, saved)| saved);
            layout.readers.push((tab.e.clone(), view));
        }
        self.detach_group(vec![id], saved, layout, w, cx)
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

    // Resolve against the remaining mixed row, after both the logical slot
    // and its editor or blank have been removed.
    fn window_neighbor(&mut self, h: AnyWindowHandle, visual: usize) -> Option<palette::Target> {
        let notes = self.window_tabs(h);
        let blanks = self.window_blanks.get(&h.window_id()).map_or(0, Vec::len);
        let pos = visual.min((notes.len() + blanks).checked_sub(1)?);
        let logical = self
            .window_rows
            .get(&h.window_id())
            .map_or(pos, |row| row.slots.logical(pos, notes.len(), 0));
        let target = if let Some(t) = notes.get(logical) {
            palette::Target::Editor(t.e.entity_id())
        } else {
            palette::Target::Blank(logical - notes.len())
        };
        if let Some(slots) = self.window_blanks.get_mut(&h.window_id()) {
            for (i, active) in slots.iter_mut().enumerate() {
                *active = target == palette::Target::Blank(i);
            }
        }
        if let palette::Target::Editor(id) = target {
            for t in self.tabs.iter_mut().filter(|t| t.in_window(h)) {
                t.popout_selected = t.e.entity_id() == id;
            }
        }
        Some(target)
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

    pub(crate) fn open_graph_editor_note(
        &mut self,
        h: AnyWindowHandle,
        path: String,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.has_window(h)
            || self.window_slides.contains_key(&h.window_id())
            || self
                .selected_window_note(h)
                .is_some_and(|(t, _)| t.opening || t.conflict.is_some())
            || self
                .window_mentions
                .get(&h.window_id())
                .is_some_and(|r| r.visible && (r.report_composing(cx) || r.index.composing(cx)))
            || self.window_rows.get(&h.window_id()).is_some_and(|row| {
                row.links
                    .values()
                    .any(|l| l.editor().is_some_and(|e| e.read(cx).is_composing()))
            })
        {
            return Err("Завершите действие в привязанном редакторе");
        }
        let ready = h
            .update(cx, |_, win, cx| {
                let Ok(view) = Root::read(win, cx).view().clone().downcast::<Popout>() else {
                    return false;
                };
                let p = view.read(cx);
                p.palette.is_none()
                    && p.field_sheet.is_none()
                    && p.link_choice.is_none()
                    && p.picture.is_none()
                    && p.blank.quick.is_none()
                    && !p.search.input.read(cx).is_composing()
                    && !p.blank.input.read(cx).is_composing()
            })
            .unwrap_or(false);
        if !ready {
            return Err("Закройте диалог или завершите ввод в привязанном редакторе");
        }
        // Reuse a selected mirror or an existing editor. Never move a writer from
        // another window just because its note was clicked in a graph.
        if let Err(message) = open_result(self, h, path.clone(), None, None, false, false, main, cx)
        {
            self.status = message;
            cx.notify();
            return Err("Не удалось открыть заметку в привязанном редакторе");
        }
        if !self
            .selected_window_note(h)
            .is_some_and(|(t, _)| t.n.path == path)
        {
            return Err("Вкладка привязанного редактора изменилась");
        }
        h.update(cx, |_, win, _| win.activate_window())
            .map_err(|_| "Окно редактора закрыто")?;
        self.graph_editor.set(Some(h));
        cx.notify();
        Ok(())
    }

    pub(crate) fn selected_window_note(&self, h: AnyWindowHandle) -> Option<(&Tab, Option<u64>)> {
        palette::Target::current(self, h)?.note(self, h)
    }

    pub(crate) fn graph_editor_note(&self, source: Option<AnyWindowHandle>) -> Option<&Tab> {
        let tab = if let Some(h) = source {
            if !self.has_window(h) || self.window_slides.contains_key(&h.window_id()) {
                return None;
            }
            self.selected_window_note(h)?.0
        } else {
            if self.slides.is_some() || self.graph.is_some() {
                return None;
            }
            self.visible_note()?
        };
        (!tab.opening).then_some(tab)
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
                            r.visible && (r.report_composing(cx) || r.index.composing(cx))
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
                || self
                    .window_mentions
                    .get(&h.window_id())
                    .is_some_and(|r| r.visible && (r.report_composing(cx) || r.index.composing(cx)))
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
                    if let Some(tab) = self.tabs.iter().find(|t| t.e.entity_id() == id) {
                        tab.open_window_reader.set(false);
                    }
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
        if self.has_window(h)
            && self.deliver_tree_notes(paths, source, h, tree_selection::NoteOrder::Direct, w, cx)
        {
            self.selection = Default::default();
        }
    }

    // Resolve every note before changing any window assignments. A detached
    // explorer has its own selection and must not clear the main tree.
    pub(super) fn deliver_tree_notes(
        &mut self,
        paths: &std::collections::BTreeSet<String>,
        source: &str,
        h: AnyWindowHandle,
        order: tree_selection::NoteOrder<'_>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let main = h.window_id() == w.window_handle().window_id();
        if (!main && !self.has_window(h))
            || !paths.contains(source)
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return false;
        }
        use tree_selection::NoteOrder;
        if matches!(order, NoteOrder::Local(_))
            && !self.can_open_tree_selection(paths, h, w.window_handle())
        {
            return false;
        }
        let ordered: Vec<_> = match order {
            NoteOrder::Direct => paths.iter().collect(),
            NoteOrder::Local(rows) | NoteOrder::Transfer(rows) => {
                let Some(entries) = tree_selection::ordered_paths(rows, paths) else {
                    return false;
                };
                entries
            }
        };
        if paths.iter().any(|p| !self.v.contains_note(p)) {
            self.status = self
                .appearance
                .language
                .text(
                    "В окно редактора можно перенести только заметки Markdown",
                    "Only Markdown notes can be moved to an editor window",
                )
                .into();
            return false;
        }
        if self
            .tabs
            .iter()
            .any(|t| paths.contains(&t.n.path) && (t.opening || t.conflict.is_some()))
            || !self.sync(w, cx)
        {
            return false;
        }
        let mut indices = std::collections::BTreeMap::new();
        for (i, t) in self.tabs.iter().enumerate() {
            indices.insert(t.n.path.clone(), i);
        }
        let mut pending = Vec::new();
        for &path in &ordered {
            if !indices.contains_key(path) {
                match self.read_note_for_tab(path) {
                    Ok(n) => {
                        indices.insert(path.clone(), self.tabs.len() + pending.len());
                        pending.push(n);
                    }
                    Err(e) => {
                        self.status = e;
                        return false;
                    }
                }
            }
        }
        // Resolve all open source views before changing any strip or opening
        // new files. A busy source must leave the entire selection in place.
        let mut moving = std::collections::BTreeMap::new();
        for path in &ordered {
            let i = indices[*path];
            let Some(tab) = self.tabs.get(i) else {
                continue;
            };
            if (main && tab.popout.is_none()) || tab.in_window(h) {
                continue;
            }
            if !self.guard_move_note(tab.e.entity_id(), cx) {
                return false;
            }
            let Some(view) = self.tabs[i].moving_view(cx) else {
                return false;
            };
            moving.insert(i, view);
        }
        let mut moved_selection = moving
            .get(&indices[source])
            .and_then(|_| self.moving_selection(&self.tabs[indices[source]], cx));
        let mut moved_search = moving
            .get(&indices[source])
            .and_then(|view| self.moving_reader_search(&self.tabs[indices[source]], view, cx));
        if !main {
            let views = std::mem::take(&mut moving)
                .into_iter()
                .map(|(i, view)| (&self.tabs[i], view))
                .collect();
            if self
                .window_tab(h)
                .is_some_and(|t| t.e.read(cx).is_composing())
                || !Tab::install_moving_views(
                    h,
                    views,
                    moved_search.take(),
                    moved_selection.take(),
                    cx,
                )
            {
                return false;
            }
        }
        for note in pending {
            if main {
                // Add all missing group entries together below. Otherwise new
                // notes would jump ahead of tabs reused from adjacent groups.
                let tab = self.resume_note_tab(note, w, cx);
                self.tabs.push(tab);
            } else {
                self.append_window_note(note, true, w, cx);
            }
        }
        if main {
            // Existing tabs may belong only to a neighbouring group. Include
            // every returned note in the active group, preserving the others.
            if let Some(p) = &mut self.split {
                let mut missing = paths.clone();
                for path in &p.state.current {
                    missing.remove(path);
                }
                p.state
                    .current
                    .extend(ordered.iter().filter_map(|path| missing.take(*path)));
            }
            for path in paths {
                let i = indices[path];
                if let Some(old) = self.tabs[i].popout {
                    self.leaving_window(old, self.tabs[i].e.entity_id());
                    if self.tabs[i].popout_selected {
                        let _ = old.update(cx, |_, other, cx| other.blur(cx));
                    }
                    self.tabs[i].clear_popout();
                    if let Some(view) = moving.get(&i) {
                        self.tabs[i].restore_view(view, cx);
                    }
                }
            }
            self.navigate(source.to_owned(), w, cx);
            self.accept_moved_selection(moved_selection);
            self.accept_reader_search(moved_search, w, cx);
            w.activate_window();
        } else {
            self.assign_editors(
                ordered.into_iter().map(|p| indices[p]),
                indices[source],
                h,
                w,
                cx,
            );
            self.visit_document(source);
        }
        cx.notify();
        true
    }

    fn new_window_tab(&mut self, note: Note, w: &mut Window, cx: &mut Context<Self>) -> Tab {
        let fresh = !self.linked_sources.values().any(|t| t.n.path == note.path);
        let tab = self.resume_note_tab(note, w, cx);
        tab.open_window_reader
            .set(fresh && self.workspace.default_view == vault::DefaultView::Read);
        tab
    }

    fn append_window_note(
        &mut self,
        note: Note,
        detached_default: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = &mut self.split {
            p.state.current.push(note.path.clone());
        }
        let tab = if detached_default {
            self.new_window_tab(note, w, cx)
        } else {
            self.resume_note_tab(note, w, cx)
        };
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
        self.append_window_note(note, false, w, cx);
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
        if !self.guard_move_note(self.tabs[index].e.entity_id(), cx) {
            return;
        }
        let tab = &self.tabs[index];
        let Some(view) = tab.moving_view(cx) else {
            return;
        };
        let search = self.moving_reader_search(tab, &view, cx);
        let selection = self.moving_selection(tab, cx);
        if self
            .window_tab(h)
            .is_some_and(|t| t.e.read(cx).is_composing())
            || !Tab::install_moving_views(h, vec![(tab, view)], search, selection, cx)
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
            restoring,
            sidebar_positions,
            strip_position,
            blanks,
            stacked,
            mut slots,
            mirrors,
            panel,
            navigation,
            search,
            reading_search,
            readers,
            mut quick_tabs,
            graph_editor_id,
            require_link,
        }: WindowLayout,
        fragment: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = ids.first().copied();
        // The layout moves the selected ID to the front for focus. Save a
        // separate strip order now, before editors can disappear or move.
        let mut moving_selection = id.filter(|_| !restoring).and_then(|id| {
            let tab = self
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == id && t.popout.is_none())?;
            self.moving_selection(tab, cx)
        });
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
        let Some((display_id, bounds)) = placement::restore(
            saved,
            crate::placement::parent_display(w, cx),
            [700., 590.],
            cx,
        ) else {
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
            note.map_or(
                self.appearance.language.text(stack::EMPTY_TITLE, "New tab"),
                |t| t.n.path.as_str()
            )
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
        let trail = navigation::Trail::restore(navigation, self, &requested, &links);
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
            app_id: Some(crate::APP_ID.into()),
            focus: !restoring,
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
        strip.restore_anchor(strip_position);
        let lease = std::rc::Rc::downgrade(&self.window_openings);
        let graph_editor = self.graph_editor.clone();
        let cli_focus = self.cli_focus.clone();
        let (mark_selected, mark_scroll) = bookmarks::Cursor::restored(
            search
                .as_ref()
                .and_then(|state| state.bookmark_position.as_ref()),
            self,
        );
        let pending = cx.open_window(options, move |win, app| {
            let view = app.new(|cx| {
                cli_focus.track(win, cx);
                cx.on_release(|p: &mut Popout, cx| {
                    p.stack_labels
                        .prepare(Default::default(), Default::default(), cx);
                })
                .detach();
                if let Some(parent) = desk.upgrade() {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                }
                if win.is_window_active() {
                    graph_editor.set(Some(win.window_handle()));
                }
                cx.observe_window_activation(win, move |p: &mut Popout, w, cx| {
                    if w.is_window_active() {
                        graph_editor.set(Some(w.window_handle()));
                    }
                    cx.notify();
                    if !w.is_window_active() {
                        let _ = p
                            .desk
                            .update(cx, |d, cx| d.interrupt_vim(Some(w.window_handle()), cx));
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
                    pane_width: Default::default(),
                    blank: blanks::Start::new(win, cx),
                    input_language: vault::UiLanguage::Ru,
                    file_focus: cx.focus_handle(),
                    files: files::Explorer::new(search.as_ref()),
                    last_left: search
                        .as_ref()
                        .and_then(vault::WindowSearch::navigation_key),
                    marks: search.as_ref().is_some_and(|s| s.bookmarks_visible),
                    search: search::Panel::new(win, cx, search),
                    mark_scroll,
                    mark_cursor: bookmarks::Cursor {
                        focus: cx.focus_handle(),
                        selected: mark_selected,
                    },
                    link_focus: None,
                    linked_status: Default::default(),
                    outgoing_count: Default::default(),
                    picture: None,
                    embed_press: None,
                    history_press: Default::default(),
                    card_history: None,
                    field_cache: Default::default(),
                    field_sheet: None,
                    pending_property: None,
                    media_request: Default::default(),
                    reader_find: None,
                    reading_count: Default::default(),
                    reader_selection: Default::default(),
                    readers: readers
                        .into_iter()
                        .map(|(editor, view)| {
                            let mut reader = reader::Reader::new(
                                view.path.clone(),
                                editor.read(cx),
                                cx.focus_handle(),
                            );
                            if moving_selection
                                .as_ref()
                                .is_some_and(|(owner, _)| *owner == editor.entity_id())
                            {
                                reader.moving_selection =
                                    moving_selection.take().map(|(_, selected)| selected);
                            }
                            reader.defer_restore(view);
                            (editor.entity_id(), reader)
                        })
                        .collect(),
                    trail,
                    closed: Default::default(),
                    pending_reopen: None,
                    palette: None,
                    link_choice: None,
                    block_choice: None,
                    slide_focus: cx.focus_handle(),
                    desk,
                    owner,
                    id,
                    ready,
                    title,
                    strip,
                    stack_labels: Default::default(),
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
                                        if !restoring {
                                            win.activate_window();
                                        }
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
                                    if !restoring || !s.q.read(cx).focus_handle(cx).is_focused(w) {
                                        s.view_focus.focus(w, cx);
                                    }
                                    s.reload_page(cx);
                                }
                                if let Some(expected) = pending_slot {
                                    let Some(i) = s.empty_index().filter(|&i| {
                                        expected == linked::SlotIdentity::at(&s.main_links[0], i)
                                            && !s.embeds.bases.unfinished_input()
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
                                s.panel_headers
                                    .restore(Some(handle.window_id()), sidebar_positions);
                                let quick_tabs = quick_tabs
                                    .into_iter()
                                    .map(|(i, q)| (i, std::rc::Rc::new(std::cell::RefCell::new(q))))
                                    .collect();
                                s.window_rows.insert(
                                    handle.window_id(),
                                    tabs::WindowRow {
                                        spines: Default::default(),
                                        stack_view: Default::default(),
                                        stack_wheel: Default::default(),
                                        stack_anchor: std::cell::Cell::new(
                                            strip_position.filter(|p| p.stacked && stacked),
                                        )
                                        .into(),
                                        stacked,
                                        graph_editor_id: graph_editor_id
                                            .unwrap_or_else(graph::editor::next_id),
                                        slots,
                                        scroll,
                                        links,
                                        quick_tabs,
                                        file_pins: Default::default(),
                                        group: Arc::new(()),
                                        web: None,
                                        graph: None,
                                    },
                                );
                                if !blanks.is_empty() {
                                    s.window_blanks.insert(handle.window_id(), blanks);
                                }
                                if let Some(saved) = reading_search {
                                    cx.defer(move |cx| {
                                        let _ = handle.update(cx, |_, win, cx| {
                                            let Ok(view) = Root::read(win, cx)
                                                .view()
                                                .clone()
                                                .downcast::<Popout>()
                                            else {
                                                return;
                                            };
                                            view.update(cx, |p, cx| {
                                                p.restore_reading_search(saved, win, cx)
                                            });
                                        });
                                    });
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
                                if require_link
                                    && let Some(link) = fragment.as_deref()
                                    && let Some(palette::Target::Blank(i)) =
                                        palette::Target::current(s, handle.into())
                                    && let Some(source) =
                                        s.linked_tab(handle.into(), i).map(|l| l.source)
                                    && let Err(message) =
                                        s.window_fragment(handle.into(), source, link, cx)
                                {
                                    s.status = message;
                                }
                                if let Some(editor) = editor {
                                    if Some(editor.entity_id()) == id
                                        && let Some(link) = fragment.as_deref()
                                    {
                                        let _ = s.window_fragment(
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
    fn over_preview(&self, w: &Window, cx: &App, allow_pin: bool) -> bool {
        self.desk
            .read_with(cx, |d, _| {
                d.hover.as_ref().is_some_and(|h| {
                    h.in_window(Some(w.window_handle()))
                        && ((allow_pin && h.pinned) || h.over_card(w.mouse_position()))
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
        let _ = self.desk.update(cx, |d, cx| {
            let Some(row) = d.window_rows.get(&h.window_id()) else {
                return;
            };
            if !row.stacked {
                return d.reorder_window(h, drag.editor, before, cx);
            }
            let ids = d
                .window_tabs(h)
                .iter()
                .map(|t| t.e.entity_id())
                .collect::<Vec<_>>();
            let Some(from) = ids.iter().position(|&id| id == drag.editor) else {
                return;
            };
            let blanks = d.window_blanks.get(&h.window_id()).map_or(0, Vec::len);
            let Some(pos) = row.drop_boundary(w.mouse_position(), ids.len() + blanks) else {
                return;
            };
            let row = d.window_rows.get_mut(&h.window_id()).unwrap();
            let at = row.slots.place_note(Some(from), pos, ids.len(), 0, blanks);
            let next = ids.into_iter().filter(|&id| id != drag.editor).nth(at);
            d.reorder_window(h, drag.editor, next, cx);
        });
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

    fn compare(&self, target: &conflict::ConflictTarget, w: &Window, cx: &mut Context<Self>) {
        if self.blank.input.read(cx).is_composing() || !target.in_window(w.window_handle()) {
            return;
        }
        self.show_comparison(target, cx);
    }

    fn compare_status(
        &self,
        target: &conflict::ConflictTarget,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank_composing(cx)
            || !self
                .desk
                .read_with(cx, |desk, _| {
                    target.visible_in_window(desk, w.window_handle())
                })
                .unwrap_or(false)
        {
            return;
        }
        self.show_comparison(target, cx);
    }

    fn compare_linked(
        &self,
        target: &conflict::ConflictTarget,
        index: usize,
        expected: &linked::SlotIdentity,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        if self.blank.input.read(cx).is_composing()
            || !self
                .desk
                .read_with(cx, |d, _| {
                    linked::SlotIdentity::detached(d, h, index) == *expected
                        && expected.linked_view().is_some()
                })
                .unwrap_or(false)
        {
            return;
        }
        self.show_comparison(target, cx);
    }

    fn show_comparison(&self, target: &conflict::ConflictTarget, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |_, parent, cx| {
            let _ = self.desk.update(cx, |d, cx| {
                // Refocusing a comparison must not discard pending merge choices.
                if d.review.is_none() {
                    d.inspect_conflict(target, parent, cx);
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

    fn visit_stack_position(&mut self, pos: usize, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let Some(owner) = self.desk.upgrade() else {
            return;
        };
        let d = owner.read(cx);
        let Some(row) = d.window_rows.get(&h.window_id()).filter(|row| row.stacked) else {
            return;
        };
        let tabs = d.window_tabs(h);
        let (_, range) = self.stack_positions(d, w, &tabs);
        if pos != range.end && Some(pos) != range.start.checked_sub(1) {
            return;
        }
        let logical = row.slots.logical(pos, tabs.len(), 0);
        if let Some(t) = tabs.get(logical) {
            self.select(t.e.entity_id(), w, cx);
        } else if logical - tabs.len() < d.window_blanks.get(&h.window_id()).map_or(0, Vec::len) {
            self.pick_blank(Some(logical - tabs.len()), w, cx);
        }
    }

    fn stack_positions(
        &self,
        d: &Desk,
        w: &Window,
        ordered: &[&Tab],
    ) -> (usize, std::ops::Range<usize>) {
        let h = w.window_handle();
        let Some(row) = d.window_rows.get(&h.window_id()) else {
            return (0, 0..0);
        };
        let blanks = d
            .window_blanks
            .get(&h.window_id())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let index = blanks
            .iter()
            .position(|&a| a)
            .map(|i| ordered.len() + i)
            .or_else(|| ordered.iter().position(|t| t.popout_selected))
            .unwrap_or_default();
        let visual = row.slots.visual(index, ordered.len(), 0);
        let [left, right] = self.panel_widths(d, w);
        let width = f32::from(w.viewport_size().width - left - right);
        let view = stack::StackView::layout(
            row,
            width,
            ordered.len() + blanks.len(),
            visual,
            d.appearance
                .theme_colors
                .tasks(d.appearance.light)
                .stack_metrics(),
        );
        row.update_stack(Some(view));
        (visual, view.range())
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
                        if close
                            && (!s.guard_mark_close(w, false, cx)
                                || all && !s.guard_base_blocks(Some(h), cx))
                        {
                            return false;
                        }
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
                        if !all
                            && s.window_blocks
                                .get(&id)
                                .is_some_and(|b| b.blocks.unfinished_input())
                        {
                            s.guard_base_blocks(Some(h), cx);
                            return false;
                        }
                        let background = !all
                            && (id != selected
                                || s.window_blanks
                                    .get(&h.window_id())
                                    .is_some_and(|tabs| tabs.contains(&true)));
                        let ordered = s.window_tabs(h);
                        let Some(rank) = ordered.iter().position(|t| t.e.entity_id() == id) else {
                            return false;
                        };
                        let visual = s
                            .window_rows
                            .get(&h.window_id())
                            .map_or(rank, |row| row.slots.visual(rank, ordered.len(), 0));
                        // A conflict elsewhere must not make every window unclosable.
                        // First settle the shared writer, then checkpoint only the
                        // editors affected by this save or close.
                        if !s.settle_note_writes(cx) {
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
                            // The Dock button moves the current view. Closing one
                            // tab or the whole window restores the independent main view.
                            let dock = !all && target.is_none();
                            let selection = s
                                .window_tab(h)
                                .filter(|_| dock)
                                .and_then(|t| self.returning_selection(s, t, cx));
                            let returning = if dock {
                                if !s.guard_move_note(id, cx) {
                                    return false;
                                }
                                let Some(view) =
                                    s.window_tab(h).and_then(|t| self.returning_view(t, cx))
                                else {
                                    return false;
                                };
                                Some(view)
                            } else {
                                None
                            };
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
                                    if let Some(view) = &returning {
                                        t.clear_popout();
                                        t.restore_view(view, cx);
                                    } else {
                                        t.return_to_main(cx);
                                    }
                                    refresh |= i == s.active;
                                }
                            }
                            if refresh {
                                s.reload_page(cx);
                                if s.graph.is_none() && s.picker.is_none() {
                                    s.focus_document(parent, cx);
                                    s.accept_moved_selection(selection);
                                    if let Some(view) = &returning
                                        && view.reading == Some(true)
                                        && let Some(search) = self
                                            .reader_find
                                            .as_ref()
                                            .filter(|f| f.owner == id)
                                            .and_then(|f| f.snapshot(cx))
                                    {
                                        let saved =
                                            crate::layout::reading_search::Saved::new(view, search);
                                        s.accept_reader_search(Some((id, saved)), parent, cx);
                                    }
                                }
                            }
                            if background {
                                cx.notify();
                                return false;
                            }
                            if !all && let Some(next) = s.window_neighbor(h, visual) {
                                if let palette::Target::Editor(id) = next
                                    && let Some(t) =
                                        s.window_tab(h).filter(|t| t.e.entity_id() == id)
                                {
                                    t.e.update(cx, |e, cx| e.focus(w, cx));
                                }
                                cx.notify();
                                return false;
                            }
                        }
                        if close {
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
        if self.reader_selection.dragging() {
            let current = self.id.and_then(|id| self.readers.get(&id)).filter(|r| {
                w.is_window_active() && r.focus.is_focused(w) && !r.loading && r.error.is_none()
            });
            self.reader_selection.keep_drag(current.map(|r| &r.sources));
        }
        self.sync_field_completion(&parent, cx);
        let lang = parent.read(cx).appearance.language;
        if self.input_language != lang {
            self.input_language = lang;
            self.blank.input.update(cx, |input, cx| {
                input.set_placeholder(
                    lang.text("Название, путь или псевдоним", "Name, path or alias"),
                    w,
                    cx,
                );
            });
            self.search.input.update(cx, |input, cx| {
                input.set_placeholder(lang.text("Поиск по содержимому", "Search contents"), w, cx);
            });
        }
        let s = parent.read(cx);
        if let Some(message) = &s.move_progress {
            self.retain_field_input(cx);
            self.picture = None;
            s.hide_window_video(w.window_handle());
            self.palette = None;
            self.block_choice = None;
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
        if !s
            .window_tab(w.window_handle())
            .is_some_and(|t| s.note_live(t))
        {
            self.card_history = None;
        }
        if blank.is_some() || s.window_slides.contains_key(&h.window_id()) || self.id != id {
            self.embed_press = None;
            self.card_history = None;
        }
        let picture_owner = if blank.is_some() {
            linked
                .as_ref()
                .and_then(|l| l.editor())
                .map(|e| e.entity_id())
        } else {
            id
        };
        if s.window_slides.contains_key(&h.window_id())
            || self
                .picture
                .as_ref()
                .is_some_and(|p| Some(p.id) != picture_owner)
        {
            self.picture = None;
        }
        if blank.is_some()
            || !s.workspace.properties
            || s.window_slides.contains_key(&h.window_id())
            || self.field_sheet.as_ref().is_some_and(|f| {
                Some(f.source.id) != id
                    || self.readers.contains_key(&f.source.id) != f.source.reading
            })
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
            .is_some_and(|f| Some(f.id) != id || f.reading != self.readers.contains_key(&f.id))
            || !t.is_some_and(|t| {
                t.live.1.property_rows.get() > 0 || self.readers.contains_key(&t.e.entity_id())
            })
        {
            self.field_cache.get_mut().take();
        }
        if let Some(show) = s.window_slides.get(&h.window_id()) {
            if Some(show.source) == id && blank.is_none() && s.workspace.slides {
                self.resume_editor = true;
                return div()
                    .relative()
                    .size_full()
                    .map(crate::fonts::ui_style)
                    .text_color(s.normal_text())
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
                parent.update(cx, |d, cx| {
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
        self.sync_files(&parent, h, cx);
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
            if let Some(tab) = parent.read(cx).window_tab(h)
                && self.id == Some(tab.e.entity_id())
                && !tab.opening
                && !tab.e.read(cx).is_composing()
                && tab.open_window_reader.replace(false)
                && !self.readers.contains_key(&tab.e.entity_id())
            {
                self.refresh_reader(w, cx);
            }
            if let Some(id) = id.filter(|id| Some(*id) == self.id)
                && let Some(search) = self
                    .readers
                    .get_mut(&id)
                    .and_then(|r| r.moving_search.take())
            {
                if self
                    .reader_find
                    .as_ref()
                    .is_some_and(|f| f.owner != id && !f.composing(cx))
                {
                    self.reader_find = None;
                }
                self.restore_reading_search(search, w, cx);
            }
            self.sync_reader(&parent, h, w, cx);
        }
        if let Some(jump) = self.pending_property.take() {
            self.resume_linked_property(jump, w, cx);
        }
        self.resume_block_choice(&parent, w, cx);
        self.sync_link_completion(&parent, w, cx);
        if let Some(find) = &self.reader_find {
            find.translate_query(parent.read(cx).appearance.language, w, cx);
        }
        let d = parent.read(cx);
        let compact_counts = words::counts_compact(w.viewport_size().width);
        let counts_enabled = words::counts_visible(w.viewport_size().width)
            && d.workspace.words
            && d.appearance.status;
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
        let d = parent.read(cx);
        let displayed = match &linked {
            Some(link) => d.link_source(link.source),
            None if blank.is_none() => d.window_tab(h),
            None => None,
        };
        let sample = displayed
            .filter(|_| d.appearance.status && d.workspace.outgoing)
            .and_then(|t| words::LinkInput::capture(t, linked_editor.as_ref(), cx));
        self.outgoing_count
            .sync(sample, |p| &mut p.outgoing_count, cx);
        let show_counts = blank.is_none() && counts_enabled;
        let sample = id.filter(|_| show_counts).and_then(|id| {
            let r = self.readers.get(&id)?;
            let t = parent
                .read(cx)
                .window_tab(h)
                .filter(|t| t.e.entity_id() == id)?;
            self.reading_count.sample(
                parent.read(cx),
                &self.reader_selection,
                &r.sources,
                &r.rows,
                r.current_for(t, cx),
            )
        });
        self.reading_count.sync(sample, cx);
        let popout = cx.weak_entity();
        let (links, rail, secondary, block_panels, left_header) = parent.update(cx, |d, cx| {
            d.panel_headers.begin(Some(h.window_id()));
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
                popout.clone(),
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
            d.sync_window_companion(h.window_id(), self.left_key().is_some(), cx);
            d.sync_rail_index(w, cx);
            d.sync_window_catalog(w, cx);
            d.sync_window_history(h, cx);
            d.sync_tag_views(cx);
            d.sync_tag_filter(Some(h.window_id()), w, cx);
            let query = self.search.input.read(cx).value();
            (
                d.window_links(h, self.owner, cx),
                d.mention_rail(
                    h,
                    self.owner,
                    reader,
                    &query,
                    self.left_key().is_some(),
                    self.panel_widths(d, w),
                    false,
                    cx,
                ),
                d.mention_rail(
                    h,
                    self.owner,
                    reader,
                    &query,
                    self.left_key().is_some(),
                    self.panel_widths(d, w),
                    true,
                    cx,
                ),
                panels,
                self.left_key()
                    .map(|key| d.window_left_header(h.window_id(), key, popout, cx)),
            )
        });
        let bookmark_form = parent.update(cx, |d, cx| {
            d.mark_edit
                .as_ref()
                .filter(|edit| edit.in_window(w))
                .map(|edit| d.mark_form(edit, cx).into_any_element())
        });
        let editing_bookmark = bookmark_form.is_some();
        let left_panel = self.left_panel(parent.read(cx), left_header, w, cx);
        let (left_panel, rail, stack_range) = parent.update(cx, |d, cx| {
            let (left_panel, rail) = d.arrange_window_panels(h, left_panel, rail, secondary, cx);
            let mut wanted = std::collections::BTreeSet::new();
            let mut range = 0..0;
            if let Some(row) = d.window_rows.get(&h.window_id()).filter(|row| row.stacked) {
                let ordered = d.window_tabs(h);
                let (current, visible) = self.stack_positions(d, w, &ordered);
                range = visible;
                for pos in range.clone() {
                    let i = row.slots.logical(pos, ordered.len(), 0);
                    let path = if let Some(t) = ordered.get(i) {
                        t.n.path.as_str()
                    } else {
                        row.links
                            .get(&(i - ordered.len()))
                            .map_or(lang.text(stack::EMPTY_TITLE, "New tab"), |l| l.path(d))
                    };
                    wanted.insert((path.to_owned(), pos == current));
                }
            }
            if let Some(row) = d.window_rows.get(&h.window_id()).filter(|row| !row.stacked) {
                row.update_stack(None);
            }
            self.stack_labels.captions = d.tab_captions();
            self.stack_labels.prepare(
                wanted,
                stack::TabPalette::new(&d.appearance, w.is_window_active()),
                cx,
            );
            (left_panel, rail, range)
        });
        let s = parent.read(cx);
        let t = s.window_tab(h);
        let ordered = s.window_tabs(h);
        let ids: Vec<_> = ordered.iter().map(|t| t.e.entity_id()).collect();
        self.readers.retain(|key, _| ids.contains(key));
        self.trail.retain(&ids, s.window_rows.get(&h.window_id()));
        let reading = blank.is_none() && id.is_some_and(|id| self.readers.contains_key(&id));
        let completion = s
            .wiki
            .windows
            .get(&h.window_id())
            .and_then(|slot| slot.popup.as_ref());
        let completing = completion.is_some();
        let tool = |key: &'static str, icon: Icon, label: &'static str| {
            s.link_tool(key, icon, label, label.into())
        };
        let tab_menu = || {
            tool(
                "window-tab-menu",
                Icon::More,
                s.appearance.language.text("Меню вкладки", "Tab menu"),
            )
            .on_click(cx.listener(|p, _, w, cx| {
                cx.stop_propagation();
                p.window_command(Cmd::Menu, palette::Source::Key(false), w, cx);
            }))
        };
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
        let stacked = s
            .window_rows
            .get(&h.window_id())
            .is_some_and(|row| row.stacked);
        self.strip.select(Some((
            if blank.is_some() { None } else { id },
            if stacked { 0 } else { visual },
        )));

        let title = format!(
            "{} — CheKakObs",
            if let Some(link) = &linked {
                link.path(s)
            } else if blank.is_some() {
                lang.text(stack::EMPTY_TITLE, "New tab")
            } else {
                t.map_or(lang.text(stack::EMPTY_TITLE, "New tab"), |t| {
                    t.n.path.as_str()
                })
            }
        );
        if self.title != title {
            w.set_window_title(&title);
            self.title = title;
        }
        let fixed = s.appearance.mono;
        let note_width = s.note_width(s.note_metrics(w), &self.pane_width);
        let size = px(s.appearance.note_font() as f32);
        let hover = s.selected();
        let mut conflicts = ordered
            .iter()
            .copied()
            .filter(|tab| tab.conflict.is_some())
            .collect::<Vec<_>>();
        if let Some(row) = s.window_rows.get(&h.window_id()) {
            for link in row.links.values() {
                if let Some(tab) = s.link_source(link.source)
                    && tab.conflict.is_some()
                    && !conflicts
                        .iter()
                        .any(|other| other.e.entity_id() == link.source)
                {
                    conflicts.push(tab);
                }
            }
        }
        let conflict = linked
            .as_ref()
            .and_then(|link| s.link_source(link.source))
            .or(t.filter(|_| blank.is_none()))
            .filter(|tab| tab.conflict.is_some())
            .or_else(|| conflicts.first().copied());
        if self.reader_find.as_ref().is_some_and(|f| {
            blank.is_some() || id != Some(f.owner) || !self.readers.contains_key(&f.owner)
        }) {
            self.reader_find = None;
        }
        let reader = id.and_then(|id| self.readers.get(&id));
        let status = conflict
            .and_then(|tab| tab.conflict.clone())
            .unwrap_or_else(|| {
                self.status_message(s, linked_active, blank.is_some(), t, &ordered, reader, cx)
            });
        let surface = s
            .workspace
            .sync_scroll
            .then(|| self.scroll_surface(s, h, cx))
            .flatten();
        let render_tab = |pos: usize, vertical: bool| {
            let i = slots.logical(pos, ordered.len(), 0);
            let spine = |d: Stateful<Div>| {
                d.flex_col()
                    .h_full()
                    .pt_3()
                    .when_some(s.window_rows.get(&h.window_id()), |d, row| {
                        tabs::spine_hint(d, &row.spines, s.accent(), false)
                    })
                    .on_drop(cx.listener(move |p, drag: &empty_tabs::EmptyDrag, w, cx| {
                        cx.stop_propagation();
                        let _ = p
                            .desk
                            .update(cx, |d, cx| d.reorder_window_blank(drag, Some(pos), w, cx));
                    }))
                    .gap_2()
                    .map(|d| self.stack_labels.palette.spine(d, pos == visual, true))
                    .overflow_hidden()
            };
            if let Some(tab) = ordered.get(i) {
                let next = tab.e.entity_id();
                let weak = cx.weak_entity();
                let pinned = tab.window_pinned();
                let path = tab.n.path.clone();
                let tip = s.save_tooltip(tab, cx);
                let conflict_target = tab.conflict.as_ref().map(|_| s.conflict_target(tab));
                let owner = self.owner;
                let desk = self.desk.clone();
                let accent = s.accent();
                div()
                    .id((
                        if vertical {
                            "window-spine"
                        } else {
                            "editor-tab"
                        },
                        next,
                    ))
                    .role(Role::Button)
                    .aria_label(tip.clone())
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_none()
                    .when(!vertical, |d| {
                        s.horizontal_tab_with_palette(
                            d,
                            blank.is_none() && Some(next) == id,
                            true,
                            self.stack_labels.palette,
                        )
                    })
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(vertical, spine)
                    .cursor_pointer()
                    .when(vertical, |d| d.hover(move |d| d.bg(hover)))
                    .when(pinned, |d| d.child(s.glyph(Icon::PinView, 14.)))
                    .when(tab.conflict.is_some(), |d| d.child(s.tab_warning()))
                    .when(!vertical, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(self.stack_labels.captions.title(&path).to_owned()),
                        )
                    })
                    .map(|row| {
                        row.child(
                            s.tab_close_button(
                                div().id((
                                    if vertical {
                                        "close-window-note-spine"
                                    } else {
                                        "close-window-editor"
                                    },
                                    next,
                                )),
                                blank.is_none() && Some(next) == id,
                                true,
                            )
                            .on_click(cx.listener(
                                move |p, _, w, cx| {
                                    cx.stop_propagation();
                                    p.close_note_tab(next, w, cx);
                                },
                            )),
                        )
                    })
                    .when(vertical, |d| {
                        d.child(self.stack_labels.title(&path, pos, pos == visual, true))
                    })
                    .on_drag(tabs::DragTab::detached(tab), move |drag, _, w, cx| {
                        drag.begin(desk.clone(), owner, w, cx)
                    })
                    .when(!vertical, |d| {
                        d.drag_over::<tabs::DragTab>(move |d, _, _, _| {
                            d.border_l_2().border_color(accent)
                        })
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
                        let menu = if let Some(target) = conflict_target.clone() {
                            let window = weak.clone();
                            menu.item(
                                PopupMenuItem::new(
                                    lang.text("Сравнить версии", "Compare versions"),
                                )
                                .on_click(move |_, w, cx| {
                                    let _ = window.update(cx, |p, cx| p.compare(&target, w, cx));
                                }),
                            )
                            .separator()
                        } else {
                            menu
                        };
                        let pin = weak.clone();
                        let window = weak.clone();
                        let duplicate = weak.clone();
                        let close = weak.clone();
                        let reopen = weak.clone();
                        let menu = menu
                            .item(
                                PopupMenuItem::new(if pinned {
                                    lang.text("Открепить вкладку", "Unpin tab")
                                } else {
                                    lang.text("Закрепить вкладку", "Pin tab")
                                })
                                .on_click(move |_, w, cx| {
                                    let _ = pin.update(cx, |p, cx| p.pin_tab(next, w, cx));
                                }),
                            )
                            .item(
                                PopupMenuItem::new(
                                    lang.text("Открыть связанный вид", "Open linked view"),
                                )
                                .on_click(move |_, w, cx| {
                                    let _ = duplicate.update(cx, |p, cx| {
                                        let h = w.window_handle();
                                        let _ = p.desk.update(cx, |d, cx| {
                                            if d.has_window(h)
                                                && d.move_progress.is_none()
                                                && d.review.is_none()
                                                && d.window_tabs(h)
                                                    .iter()
                                                    .any(|t| t.e.entity_id() == next)
                                                && !p.blank.input.read(cx).is_composing()
                                                && !d
                                                    .window_tab(h)
                                                    .is_some_and(|t| t.e.read(cx).is_composing())
                                            {
                                                d.duplicate_in_window(h, next, None, cx);
                                            }
                                        });
                                    });
                                }),
                            )
                            .item(
                                PopupMenuItem::new(lang.text(
                                    "Открыть связанный вид в новом окне",
                                    "Open linked view in new window",
                                ))
                                .on_click(move |_, w, cx| {
                                    let _ = window.update(cx, |p, cx| {
                                        p.duplicate_window(palette::Target::Editor(next), w, cx)
                                    });
                                }),
                            )
                            .item(
                                PopupMenuItem::new(lang.text(
                                    "Закрыть вкладку в этом окне",
                                    "Close tab in this window",
                                ))
                                .on_click(move |_, w, cx| {
                                    let _ = close.update(cx, |p, cx| p.close_note_tab(next, w, cx));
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
                        let menu =
                            transfer::menu(menu, &weak, h, palette::Target::Editor(next), cx);
                        let menu =
                            closed::group::menu(menu, &weak, h, palette::Target::Editor(next), cx);
                        if !available {
                            return menu;
                        }
                        menu.item(
                            PopupMenuItem::new(
                                lang.text("Открыть закрытую вкладку", "Reopen closed tab"),
                            )
                            .on_click(move |_, w, cx| {
                                let _ = reopen.update(cx, |p, cx| p.reopen_local(w, cx));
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
                let path = link
                    .as_ref()
                    .map_or(lang.text(stack::EMPTY_TITLE, "New tab"), |l| l.path(s));
                let source = link.as_ref().and_then(|l| s.link_source(l.source));
                let tip = source.map_or_else(|| path.to_owned(), |t| s.save_tooltip(t, cx));
                let conflict = link.as_ref().and_then(|l| s.open_conflict_target(l.source));
                let identity = linked::SlotIdentity::detached(s, h, i);
                let middle = identity.clone();
                let label: SharedString = (if let Some(link) = &link {
                    format!("↗ {}", self.stack_labels.captions.title(link.path(s)))
                } else {
                    lang.text(stack::EMPTY_TITLE, "New tab").to_owned()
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
                    .id((
                        if vertical {
                            "window-blank-spine"
                        } else {
                            "window-blank"
                        },
                        i,
                    ))
                    .role(Role::Button)
                    .aria_label(tip.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(active && !vertical, |d| {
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
                    .when(!vertical, |d| {
                        s.horizontal_tab_with_palette(d, active, true, self.stack_labels.palette)
                    })
                    .when(vertical, |d| {
                        spine(d).on_drop(cx.listener(|p, drag: &tabs::DragTab, w, cx| {
                            cx.stop_propagation();
                            p.reorder(drag, None, w, cx)
                        }))
                    })
                    .cursor_pointer()
                    .when(vertical, |d| d.hover(move |d| d.bg(hover)))
                    .when(link.as_ref().is_some_and(|l| l.pinned.get()), |d| {
                        d.child(s.glyph(Icon::PinView, 14.))
                    })
                    .when(source.is_some_and(|t| t.conflict.is_some()), |d| {
                        d.child(s.tab_warning())
                    })
                    .when(!vertical, |d| {
                        d.child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    })
                    .map(|d| {
                        let slot = middle.clone();
                        d.child(
                            s.tab_close_button(
                                div().id((
                                    if vertical {
                                        "close-window-blank-spine"
                                    } else {
                                        "close-window-blank"
                                    },
                                    i,
                                )),
                                active,
                                true,
                            )
                            .on_click(cx.listener(
                                move |p, _, w, cx| {
                                    cx.stop_propagation();
                                    p.close_blank_at(Some((i, count, slot.clone())), false, w, cx);
                                },
                            )),
                        )
                    })
                    .when(vertical, |d| {
                        d.when(link.is_some(), |d| d.child("↗"))
                            .child(self.stack_labels.title(path, pos, pos == visual, true))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.pick_blank(Some(i), w, cx)))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |p, _, w, cx| {
                            cx.stop_propagation();
                            w.prevent_default();
                            p.close_blank_at(Some((i, count, middle.clone())), false, w, cx);
                        }),
                    )
                    .context_menu(move |menu, _, cx| {
                        let close = weak.clone();
                        let expected = identity.clone();
                        let menu = if let Some(link) = link.clone() {
                            let menu = if let Some(target) = conflict.clone() {
                                let window = weak.clone();
                                let slot = identity.clone();
                                menu.item(PopupMenuItem::new(target.label(lang)).on_click(
                                    move |_, w, cx| {
                                        let _ = window.update(cx, |p, cx| {
                                            p.compare_linked(&target, i, &slot, w, cx);
                                        });
                                    },
                                ))
                                .separator()
                            } else {
                                menu
                            };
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
                                lang.text("Открепить вкладку", "Unpin tab")
                            } else {
                                lang.text("Закрепить вкладку", "Pin tab")
                            };
                            menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                                let _ = pin.update(cx, |p, cx| p.pin_link(i, Some(&link), w, cx));
                            }))
                            .item(
                                PopupMenuItem::new(lang.text(
                                    "Открыть связанный вид в новом окне",
                                    "Open linked view in new window",
                                ))
                                .on_click(move |_, w, cx| {
                                    let _ = window.update(cx, |p, cx| {
                                        if p.desk
                                            .read_with(cx, |d, _| {
                                                linked::SlotIdentity::detached(d, h, i) == check
                                            })
                                            .unwrap_or(false)
                                        {
                                            p.duplicate_window(palette::Target::Blank(i), w, cx);
                                        }
                                    });
                                }),
                            )
                        } else {
                            menu
                        };
                        let menu = menu.item(
                            PopupMenuItem::new(lang.text("Закрыть вкладку", "Close tab")).on_click(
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
                        let menu = transfer::menu(menu, &weak, h, palette::Target::Blank(i), cx);
                        let menu =
                            closed::group::menu(menu, &weak, h, palette::Target::Blank(i), cx);
                        if !weak
                            .read_with(cx, |p, _| p.closed.available())
                            .unwrap_or(false)
                        {
                            return menu;
                        }
                        let reopen = weak.clone();
                        menu.item(
                            PopupMenuItem::new(
                                lang.text("Открыть закрытую вкладку", "Reopen closed tab"),
                            )
                            .on_click(move |_, w, cx| {
                                let _ = reopen.update(cx, |p, cx| p.reopen_local(w, cx));
                            }),
                        )
                    })
                    .into_any_element()
            }
        };
        let total = ordered.len() + count;
        let edge = |bar: Div, right: bool| {
            let count = if right {
                total.saturating_sub(stack_range.end)
            } else {
                stack_range.start
            };
            if !stacked {
                return self.strip.edge(s, bar, 0, right);
            }
            if count == 0 || stack_range.is_empty() {
                return bar;
            }
            let pos = if right {
                stack_range.end
            } else {
                stack_range.start - 1
            };
            let view = s
                .window_rows
                .get(&h.window_id())
                .and_then(|row| row.stack_view.get());
            let pan = view.and_then(|v| v.reveal(pos));
            bar.child(
                s.stack_edge_button(0, right, count, pan.is_some())
                    .on_click(cx.listener(move |p, e: &gpui::ClickEvent, w, cx| {
                        cx.stop_propagation();
                        if e.modifiers().shift {
                            if let Some(next) = pan
                                && let Some(desk) = p.desk.upgrade()
                                && let Some(row) = desk.read(cx).window_rows.get(&h.window_id())
                                && row.stacked
                                && row.stack_view.get() == view
                            {
                                row.pan_stack(next);
                                cx.notify();
                            }
                        } else {
                            p.visit_stack_position(pos, w, cx);
                        }
                    })),
            )
        };
        let mut horizontal_tabs = Vec::new();
        let mut positions = Vec::new();
        let mut leading = Vec::new();
        let mut trailing = Vec::new();
        if stacked && visual < total {
            horizontal_tabs.push(render_tab(visual, false));
            for pos in stack_range.clone() {
                positions.push(Some(pos));
                if pos == visual {
                    positions.push(None); // Editor between the active spine and the next tab.
                }
                if pos <= visual {
                    leading.push(render_tab(pos, true));
                } else {
                    trailing.push(render_tab(pos, true));
                }
            }
        } else {
            horizontal_tabs.extend((0..total).map(|pos| render_tab(pos, false)));
        }
        let body = match s.window_rows.get(&h.window_id()) {
            Some(row) => tabs::track_spines(div(), row.spines.clone(), positions, row),
            None => div(),
        };
        s.observe_window_scroll(
            div(),
            self.desk.clone(),
            Some(cx.weak_entity()),
            surface.into_iter().collect(),
        )
        .size_full()
        .flex()
        .flex_col()
        .map(crate::fonts::ui_style)
        .text_sm()
        .bg(s.tab_surface())
        .text_color(s.normal_text())
        .on_scroll(cx.listener(|p, _, w, cx| {
            if !p.over_preview(w, cx, true) {
                p.clear_preview(w, cx)
            }
        }))
        .capture_any_mouse_down(cx.listener(|p, _, w, cx| {
            if !p.over_preview(w, cx, false) {
                p.clear_preview(w, cx)
            }
        }))
        .on_modifiers_changed(cx.listener(move |p, e: &ModifiersChangedEvent, w, cx| {
            if p.over_preview(w, cx, true) {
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
        .when(completing, |d| {
            use gpui_component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp};
            d.capture_action(cx.listener(|p,e:&Enter,w,cx| {
                if !e.shift && !e.secondary { p.completion_action("enter",w,cx); }
            }))
            .capture_action(cx.listener(|p,_:&IndentInline,w,cx| p.completion_action("tab",w,cx)))
            .capture_action(cx.listener(|p,_:&MoveDown,w,cx| p.completion_action("down",w,cx)))
            .capture_action(cx.listener(|p,_:&MoveUp,w,cx| p.completion_action("up",w,cx)))
            .capture_action(cx.listener(|p,_:&Escape,w,cx| p.completion_action("escape",w,cx)))
        })
        .when(id.is_some() && blank.is_none() && !reading, |d| {
            use gpui_component::input::{Undo,Redo};
            d.capture_action(cx.listener(|p,_:&Undo,w,cx| p.completion_history(true,w,cx)))
                .capture_action(cx.listener(|p,_:&Redo,w,cx| p.completion_history(false,w,cx)))
        })
        .when(
            !completing && self.picture.is_none()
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
                .capture_action(cx.listener(|s, _: &gpui_component::input::DeleteToPreviousWordStart, w, cx| {
                    s.editor_action(w, cx, |d, w, cx| {
                        d.range_key(crate::formatting::RangeKey::Clear, true, w, cx)
                    });
                }))
                .capture_action(cx.listener(|s, _: &gpui_component::input::DeleteToNextWordEnd, w, cx| {
                    s.editor_action(w, cx, |d, w, cx| {
                        d.range_key(crate::formatting::RangeKey::Clear, true, w, cx)
                    });
                }))
                .capture_action(cx.listener(|s, _: &gpui_component::input::DeleteToBeginningOfLine, w, cx| {
                    s.editor_action(w, cx, |d, w, cx| {
                        d.range_key(crate::formatting::RangeKey::Clear, true, w, cx)
                    });
                }))
                .capture_action(cx.listener(|s, _: &gpui_component::input::DeleteToEndOfLine, w, cx| {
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
            if s.title_key(e, w, cx) {
                return;
            }
            if editing_bookmark {
                let _ = s.desk.update(cx, |d, cx| d.mark_form_key(e, w, cx));
                return;
            }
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
            if s.desk.read_with(cx, |d,_| d.range_key_focused(e, w, true)).unwrap_or(false) {
                return;
            }
            if completing && s.desk.update(cx, |d,cx| d.wiki_key(e,w,cx)).unwrap_or(false) {
                return;
            }
            let mut close=None;
            if !completing && s.desk.update(cx, |d,cx| d.vim_key(Some(&mut close),e,w,cx)).unwrap_or(false) {
                if let Some(id)=close{s.close_note_tab(id,w,cx);}
                cx.notify();
                return;
            }
            if matches!(e.keystroke.key.as_str(), "pageup" | "pagedown" | "escape" | "left" | "right")
                && s.desk.update(cx, |d, cx| d.pinned_preview_key(Some(w.window_handle()), &e.keystroke, cx)).unwrap_or(false)
            {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            if s.marks_key(e, w, cx) || s.files_key(e, w, cx) || s.search_key(e, w, cx) || s.reference_key(e, w, cx) {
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
            if let Ok(Some(())) = s.desk.read_with(cx, |d, cx| {
                let h = w.window_handle().window_id();
                d
                    .window_mentions
                    .get(&h)
                    .filter(|r| r.visible)
                    .into_iter()
                    .flat_map(|r| r.reports())
                    .chain(
                        d.linked_backlinks
                            .iter()
                            .filter(|l| d.linked_window(l) == Some(h))
                            .map(|l| &l.panel),
                    )
                    .find(|p| p.filter.read(cx).focus_handle(cx).is_focused(w))?;
                Some(())
            }) {
                // The focused panel handles navigation during capture.
                return;
            }
            if linked_active
                && hotkeys::chord(&e.keystroke).as_deref() == Some("Ctrl+F")
                && s.desk
                    .read_with(cx, |d, _| d.shortcut_free("Ctrl+F"))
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
                        .read_with(cx, |d, _| d.shortcut_free("Ctrl+F"))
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
                .px_1()
                .h(px(40.))
                .bg(rgba(self.stack_labels.palette.strip))
                .map(|bar| edge(bar, false))
                .child(
                    self.strip
                        .row(stacked)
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
                                .update(cx, |d, cx| d.reorder_window_blank(drag, None, w, cx));
                        }))
                        .on_drop(cx.listener(|s, drag: &tabs::DragTab, w, cx| {
                            s.reorder(drag, None, w, cx)
                        }))
                        .children(horizontal_tabs),
                )
                .map(|bar| edge(bar, true))
                .when(
                    blank.is_none() && s.workspace.slides && !s.audio.busy(),
                    |d| {
                        d.child(
                            tool("present-window", Icon::Present, lang.text("Начать презентацию", "Start presentation"))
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
                .children([false, true].into_iter().filter_map(|right_edge| {
                    let note = right_edge != s.sidebars_swapped();
                    let (id, action) = if note {
                        if !s.has_rail() {
                            return None;
                        }
                        ("window-show-links", Cmd::ToggleRight)
                    } else {
                        if s.window_left_keys().is_empty() {
                            return None;
                        }
                        ("window-toggle-left", Cmd::ToggleLeft)
                    };
                    let view = hotkeys::CommandView::default().sidebars(
                        self.left_key().is_some(),
                        s.window_mentions.get(&h.window_id()).is_some_and(|r| r.visible),
                    );
                    let command = hotkeys::Command::lookup(&action)?;
                    let label = command.view_title(lang, view);
                    let tip = command.view_label(&s.workspace, lang, view);
                    let icon = if right_edge { Icon::Right } else { Icon::Left };
                    Some(s.link_tool(id, icon, label, tip)
                        .on_click(cx.listener(move |p, _, w, cx| {
                            p.window_command(action.clone(), palette::Source::Key(false), w, cx);
                        })))
                }))
                .when(s.workspace.bookmarks_enabled, |row| {
                    row.child(
                        div()
                            .id("window-bookmarks")
                            .role(Role::Button)
                            .aria_label(lang.text("Закладки", "Bookmarks"))
                            .p_2()
                            .rounded_md()
                            .cursor_pointer()
                            .when(self.marks, |b| b.bg(hover))
                            .hover(move |d| d.bg(hover))
                            .child(s.glyph(Icon::Bookmark, 16.))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(lang.text("Закладки", "Bookmarks")).build(w, cx)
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
                        tool("window-content-search", Icon::Search, lang.text("Поиск по содержимому", "Search contents"))
                            .on_click(cx.listener(|p, _, w, cx| {
                                p.window_command(Cmd::Search, palette::Source::Key(false), w, cx);
                            })),
                    )
                })
                .when(!s.workspace.header || blank.is_some() || t.is_none(), |row| row.child(tab_menu()))
                .child(
                    tool("new-window-tab", Icon::Add, lang.text(stack::EMPTY_TITLE, "New tab"))
                        .on_click(cx.listener(|s, _, w, cx| s.pick_blank(None, w, cx))),
                )
                .child(div().id("window-stack").role(Role::Button)
                    .aria_label(lang.text("Сложить или развернуть вкладки", "Stack or unstack tabs")).cursor_pointer()
                    .rounded_md().p_2().hover(move|d|d.bg(hover))
                    .when(stacked,|d|d.bg(hover).text_color(s.accent()))
                    .child(s.glyph(Icon::Layout,16.))
                    .tooltip(move |w,cx|gpui_component::tooltip::Tooltip::new(if stacked {
                        lang.text("Развернуть вкладки · Shift + щелчок для центрирования", "Unstack tabs · Shift-click to center")
                    } else {lang.text("Сложить вкладки в стопку", "Stack tabs")}).build(w,cx))
                    .on_click(cx.listener(move |p, e: &gpui::ClickEvent, w, cx| {
                        let cmd = if stacked && e.modifiers().shift { Cmd::CenterStack } else { Cmd::Stack };
                        p.window_command(cmd, palette::Source::Status, w, cx);
                    })))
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
                    tool("return", if linked_active { Icon::SwitchEditor } else { Icon::Dock },
                        if linked_active { lang.text("К редактору", "Back to editor") }
                        else { lang.text("Вернуть в основное окно", "Return to main window") })
                        .when(blank.is_some(), |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 80212);
                            d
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
                .when(s.sidebars_swapped(), |row| row.flex_row_reverse())
                .children(left_panel)
                .child(body.flex().flex_1().min_h_0().min_w_0().children(leading)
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
                            d.child(self.linked_body(note_width, link, linked_editor.as_ref(), h, s, cx))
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
                                    .when(s.workspace.header, |d| d.pt_1())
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
                                                .px_3()
                                                .child(self.travel_button(true, s, cx))
                                                .child(self.travel_button(false, s, cx))
                                                .map(|bar| s.file_bar(bar))
                                                .child(path.trail())
                                                .when(s.workspace.properties, |b| {
                                                    b.child(tool("window-fields", Icon::PropertyList,
                                                        lang.text("Свойства заметки", "Note properties"))
                                                        .on_click(cx.listener(move |p, _, w, cx| {
                                                            cx.stop_propagation();
                                                            p.open_fields(id, false, w, cx)
                                                        })))
                                                })
                                                .when(reading, |b| {
                                                    b.child(tool("reader-refresh", Icon::Refresh,
                                                        lang.text("Обновить режим чтения", "Refresh reading view"))
                                                        .on_click(cx.listener(move |p, _, w, cx| {
                                                            cx.stop_propagation();
                                                            if p.id == Some(id) {
                                                                p.window_command(Cmd::RefreshReading, palette::Source::Key(false), w, cx);
                                                            }
                                                        })))
                                                })
                                                .when(s.workspace.composer && !reading, |d| {
                                                    let extract =
                                                        !t.e.read(cx).selected_range().is_empty();
                                                    d.child(
                                                        tool("compose-window", if extract { Icon::Extract } else { Icon::Merge },
                                                            if extract { lang.text("Извлечь выделение…", "Extract selection…") }
                                                            else { lang.text("Объединить заметки…", "Merge notes…") })
                                                            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                                                            .on_click(cx.listener(move |p, _, w, cx| {
                                                                cx.stop_propagation();
                                                                p.compose(id, extract, w, cx)
                                                            })),
                                                    )
                                                })
                                                .child(tool("reader-toggle", if reading { Icon::New } else { Icon::Read },
                                                    if reading { lang.text("Редактировать заметку", "Edit note") }
                                                    else { lang.text("Режим чтения", "Reading view") })
                                                    .on_click(cx.listener(move |p, _, w, cx| {
                                                        cx.stop_propagation();
                                                        if p.id == Some(id) && p.blank.active.is_none() && p.readers.contains_key(&id) == reading {
                                                            p.toggle_reader(w, cx)
                                                        }
                                                    })))
                                                .child(tab_menu()),
                                        )
                                    })
                                    .child(
                                        self.pane_width.measure(crate::note_path::file_body(&s.appearance, s.workspace.header), s)
                                            .when(s.workspace.show_title(), |d| {
                                                d.child(self.title_row(s, &path, note_width, id, w, cx))
                                            })
                                            .when(reading, |b| {
                                                b.child(
                                                    div()
                                                        .flex_1()
                                                        .min_h_0()
                                                        .w_full()
                                                        .text_size(size)
                                                        .when_some(s.appearance.note_line_height(), |d, h| d.line_height(relative(h)))
                                                        .map(crate::fonts::note_style(fixed))
                                                        .when(s.workspace.readable, |b| {
                                                            b.max_w(note_width)
                                                        })
                                                        .when(s.appearance.font_wheel, |d| d.relative().child(crate::font_wheel::capture(self.desk.clone(), Some(self.owner))))
                                                        .child(self.reader_view(s, id, block_panels, cx)),
                                                )
                                            })
                                            .when(!reading, |b| {
                                                b.child(
                                                    div()
                                                        .w_full()
                                                        .when(s.workspace.readable, |d| {
                                                            d.max_w(note_width)
                                                        })
                                                        .flex_1()
                                                        .min_h_0()
                                                        .map(crate::fonts::note_style(fixed))
                                                        .text_size(size)
                                                        .when_some(s.appearance.note_line_height(), |d, h| d.line_height(relative(h)))
                                                        .id(("live-window", id))
                                                        .when(s.appearance.font_wheel, |d| d.relative().child(crate::font_wheel::capture(self.desk.clone(), Some(self.owner))))
                                                        .capture_key_down(cx.listener(move |p, ev: &KeyDownEvent, w, cx| {
                                                            if let Some(key) = live_table::cell_key(ev)
                                                                && p.id == Some(id) && !p.readers.contains_key(&id)
                                                                && p.desk.update(cx, |d,cx| {
                                                                    d.live_for(id) && d.window_tab(w.window_handle()).is_some_and(|t|
                                                                        t.e.entity_id()==id && t.surface().move_table_selection(key,w,cx))
                                                                }).unwrap_or(false) {
                                                                return;
                                                            }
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
                                                                p.format_error = Some(lang.text("Команда недоступна. Откройте меню вложения заново", "Command unavailable. Reopen the attachment menu").into());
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
                                                        .on_hover(cx.listener(move |p, over: &bool, _, cx| {
                                                            if !*over {
                                                                let _ = p.desk.update(cx, |d, cx| d.hover_list(id, None, cx));
                                                            }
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
                                                                let _ = p.desk.update(cx, |d, cx| d.hover_list(id, Some(e.position), cx));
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
                                                                .map(crate::fonts::note_style(fixed))
                                                                .text_size(size)
                                                                .when_some(s.appearance.note_line_height(), |d, h| d.line_height(relative(h)))
                                                                .aria_label(lang.text("Текст заметки", "Note text")),
                                                        )
                                                        .map(|body| crate::drop_text::target(body, t.e.clone(), self.desk.clone(), s.accent()))
                                                        .when(
                                                            s.note_live(t)
                                                                && s.workspace.live_property_display() == vault::PropertyDisplay::Visible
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
                                                            s.note_live(t)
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
                                    ),
                            )
                        }),
                )
                .children(trailing))
                .children(rail),
        )
        .children(links)
        .when(s.audio.busy(), |d| d.child(self.recording_bar(s, h, cx)))
        .children(s.vim_prompt(t))
        .child(
            s.status_style().layout(div()
                .px_4()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .when(
                    s.workspace.recorder && !s.audio.busy() && blank.is_none(),
                    |d| {
                        d.child(self.record_button(
                            "window-record",
                            lang.text("● Запись", "● Recording"),
                            Cmd::StartRecording,
                            (s,h),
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
                            .child(lang.text("Команды", "Commands"))
                            .on_click(cx.listener(|p, _, w, cx| p.open_palette(w, cx))),
                    )
                })
                .when_some(conflict, |d, tab| {
                    let target = s.conflict_target(tab);
                    let window = cx.weak_entity();
                    let chooser = s.conflict_chooser(conflicts.iter().copied(), move |target,w,cx| {
                        let _ = window.update(cx, |p,cx| p.compare_status(target,w,cx));
                    });
                    let label = if s.review.is_some() {
                        lang.text("К открытому сравнению", "Return to comparison").to_string()
                    } else {
                        format!("{} · {}", target.label(lang), tab.n.path)
                    };
                    let button = div()
                        .id("popout-compare")
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .max_w(relative(if chooser.is_some() { 0.45 } else { 0.65 }))
                        .truncate()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .bg(hover)
                        .cursor_pointer()
                        .hover(|d| d.underline())
                        .on_click(cx.listener(move |p, _, w, cx| p.compare_status(&target, w, cx)))
                        .child(label);
                    #[cfg(all(test, windows))]
                    let button = smoke::toolbar_point(button, 188530);
                    d.child(button).children(chooser)
                })
                .child(div().flex_1().min_w_0().truncate().child(status))
                .when(conflict.is_none(),|bar|bar.children(s.index_indicator(self.desk.clone(),w)))
                .when(
                    s.appearance.status && conflict.is_none() && (blank.is_none() || linked_active),
                    |d| d.child(self.window_status_controls(s, w, cx)),
                )
                .when_some(
                    t.filter(|tab| show_counts && !tab.e.read(cx).is_composing() && conflict.is_none() && self.window_cells(s, w, cx).is_none()),
                    |d, t| if self.reading_count.selected() {
                        d.child(self.reading_count.label(s.appearance.language, compact_counts))
                    } else {
                        d.child(t.window_counts(s.appearance.language, compact_counts))
                    },
                )
                .when(linked_active && counts_enabled, |d| {
                    d.child(self.linked_status.label(s.appearance.language, compact_counts))
                })),
        )
        .children(s.hover_card_in(Some(h), Some(self.owner), w, cx))
        .when_some(completion, |d,p| d.child(s.wiki_view_for(p,w,cx,Self::accept_completion,Self::turn_completion)))
        .children(self.palette_view(s, h, cx))
        .children(self.quick_view(s, cx))
        .children(self.link_view(s, cx))
        .children(self.field_overlay(s, true, cx))
        .children(self.picture_view(s, cx))
        .children(bookmark_form)
        .children(s.present_window_video(
            h,
            editing_bookmark || completing || self.picture.is_some()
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

impl Desk {
    pub(super) fn finish_trashed_window_tab(
        &mut self,
        h: AnyWindowHandle,
        visual: Option<usize>,
        id: EntityId,
        cx: &mut Context<Self>,
    ) {
        if let Some(rank) = visual
            && self.window_neighbor(h, rank).is_none()
        {
            self.window_blanks.insert(h.window_id(), vec![true]);
            self.window_rows
                .entry(h.window_id())
                .or_default()
                .slots
                .insert(0);
        }
        let _ = h.update(cx, |_, other, cx| {
            if let Ok(view) = Root::read(other, cx).view().clone().downcast::<Popout>() {
                view.update(cx, |p, cx| {
                    p.readers.remove(&id);
                    if visual.is_some() {
                        other.blur(cx);
                        if let Some((t, None)) = self.selected_window_note(h)
                            && !p.readers.contains_key(&t.e.entity_id())
                        {
                            t.e.update(cx, |e, cx| e.focus(other, cx));
                        }
                    }
                    cx.notify();
                });
            }
        });
    }
}
