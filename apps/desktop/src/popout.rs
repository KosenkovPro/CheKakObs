use super::*;
mod blanks;

// A document has exactly one EditorState, one checkpoint and one writer.
// The main surface displays a linked reading view while the editor is away.
struct Popout {
    desk: WeakEntity<Desk>,
    owner: AnyWindowHandle,
    id: Option<EntityId>,
    ready: std::rc::Rc<std::cell::Cell<bool>>,
    title: String,
    strip: tabs::Strip,
    format_error: Option<String>,
    resume_editor: bool,
    blank: blanks::Start,
}

pub(super) fn window_input(w: &Window, cx: &App) -> Option<Entity<InputState>> {
    let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
    Some(view.read(cx).blank.input.clone())
}

impl Desk {
    pub(super) fn open_in_window(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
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
            let tab = self.tab(note, w, cx);
            let id = tab.e.entity_id();
            self.tabs.push(tab);
            if let Some(p) = &mut self.split {
                p.state.current.push(path);
            }
            id
        };
        self.detach_editor(editor, None, w, cx);
        cx.notify();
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
        h.update(cx, |_, other, cx| apply(other, cx))
            .map_err(|_| "Окно редактора закрыто".to_owned())?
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
            if input.read(cx).is_composing() {
                return false;
            }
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
                for t in self.tabs.iter_mut().filter(|t| t.in_window(h)) {
                    t.popout = None;
                    t.popout_selected = false;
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
            if let Some(p) = &mut self.split {
                p.state.current.push(note.path.clone())
            }
            self.tabs.push(self.tab(note, w, cx));
        }
        self.assign_editors(paths.iter().map(|p| indices[p]), indices[source], h, w, cx);
        self.selection = Default::default();
        self.visit_document(source);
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
        (blanks, mut slots): (Vec<bool>, vault::EmptySlots),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = ids.first().copied();
        let note = self.tabs.iter().find(|t| Some(t.e.entity_id()) == id);
        if id.is_some() && note.is_none() {
            return;
        }
        if self.tabs.iter().any(|t| {
            ids.contains(&t.e.entity_id())
                && (t.opening || t.popout.is_some() || t.e.read(cx).is_composing())
        }) {
            return;
        }
        let Some((display_id, bounds)) =
            placement::restore(saved, w.display(cx).map(|d| d.id()), [700., 590.], cx)
        else {
            self.status = "Второй экран недоступен".into();
            return;
        };
        let title = format!(
            "{} — CheKakObs",
            note.map_or(stack::EMPTY_TITLE, |t| t.n.path.as_str())
        );
        let moving = ids.is_empty() && blanks.is_empty();
        let blanks = if moving {
            let Some(i) = self.empty_index() else {
                return;
            };
            self.take_blank(i, w, cx);
            vec![true]
        } else {
            blanks
        };
        let epoch = self.window_epoch.clone();
        let ready = std::rc::Rc::new(std::cell::Cell::new(false));
        let opening = ready.clone();
        let desk = cx.weak_entity();
        let owner = w.window_handle();
        for t in self
            .tabs
            .iter_mut()
            .filter(|t| ids.contains(&t.e.entity_id()))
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
        let pending = cx.open_window(options, move |win, app| {
            let view = app.new(|cx| {
                if let Some(parent) = desk.upgrade() {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                }
                cx.observe_window_activation(win, |p: &mut Popout, w, cx| {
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
                weak.update(cx, |s, cx| s.commit(true, w, cx))
                    .unwrap_or(true)
            });
            app.new(|cx| Root::new(view, win, cx))
        });
        cx.spawn(async move |this, cx| {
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
                    for t in s.tabs.iter_mut().filter(|t| ids.contains(&t.e.entity_id())) {
                        t.opening = false;
                    }
                    match result {
                        Ok(handle) => {
                            let mut editor = None;
                            for &next in &ids {
                                if let Some(t) = s.tabs.iter_mut().find(|t| t.e.entity_id() == next)
                                    && !t.e.read(cx).is_composing()
                                {
                                    t.popout = Some(handle.into());
                                    t.popout_selected = editor.is_none();
                                    editor.get_or_insert_with(|| t.e.clone());
                                }
                            }
                            if editor.is_none() && !ids.is_empty() {
                                let _ = handle.update(cx, |_, win, _| win.remove_window());
                                return;
                            };
                            if s.tabs
                                .get(s.active)
                                .is_some_and(|t| ids.contains(&t.e.entity_id()))
                            {
                                s.view_focus.focus(w, cx);
                                s.reload_page(cx);
                            }
                            if handle
                                .update(cx, |_, win, cx| {
                                    if let Some(editor) = &editor {
                                        editor.update(cx, |e, cx| e.focus(win, cx));
                                    }
                                    win.activate_window();
                                })
                                .is_err()
                            {
                                for t in
                                    s.tabs.iter_mut().filter(|t| ids.contains(&t.e.entity_id()))
                                {
                                    t.popout = None;
                                    t.popout_selected = false;
                                }
                                if moving {
                                    s.empty_tabs.push(false);
                                }
                            } else {
                                s.popouts.push(handle.into());
                                slots.retain_notes(s.window_tabs(handle.into()).len());
                                s.window_rows
                                    .insert(handle.window_id(), tabs::WindowRow { slots, scroll });
                                if !blanks.is_empty() {
                                    s.window_blanks.insert(handle.window_id(), blanks);
                                }
                                if let Some(editor) = editor {
                                    s.preview_draft(&editor, cx);
                                }
                            }
                        }
                        Err(e) => {
                            if moving {
                                s.empty_tabs.push(false);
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
    fn in_window(&self, h: AnyWindowHandle) -> bool {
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
        let _ = self.desk.update(cx, |d, cx| {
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
            if let Some(blanks) = d.window_blanks.get_mut(&h.window_id()) {
                blanks.fill(false);
            }
            for t in d.tabs.iter_mut().filter(|t| t.in_window(h)) {
                t.popout_selected = t.e.entity_id() == id;
                if t.popout_selected {
                    t.e.update(cx, |e, cx| e.focus(w, cx));
                }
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

    fn commit(&self, close: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.release(close, true, w, cx)
    }

    fn release(&self, close: bool, all: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let h = w.window_handle();
        self.owner
            .update(cx, |_, parent, cx| {
                self.desk
                    .update(cx, |s, cx| {
                        let Some(id) = s.window_tab(h).map(|t| t.e.entity_id()) else {
                            if close {
                                s.forget_window(h);
                                cx.notify();
                            }
                            return true;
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
                                s.window_blanks.remove(&h.window_id());
                            } else {
                                s.leaving_window(h, id);
                            }
                            w.blur(cx);
                            let mut refresh = false;
                            for (i, t) in s.tabs.iter_mut().enumerate() {
                                if t.in_window(h) && (all || t.e.entity_id() == id) {
                                    t.popout = None;
                                    t.popout_selected = false;
                                    refresh |= i == s.active;
                                }
                            }
                            if refresh {
                                s.reload_page(cx);
                                if s.graph.is_none() && s.picker.is_none() {
                                    s.focus_document(parent, cx);
                                }
                            }
                            if let Some(t) = s
                                .tabs
                                .iter_mut()
                                .filter(|t| t.in_window(h))
                                .min_by_key(|t| t.popout_order)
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
                            s.forget_window(h);
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(true)
            })
            .unwrap_or(false)
    }

    fn finish(&self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.release(true, all, w, cx) {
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
        if id.is_none() && blank.is_none() {
            if self.ready.get() {
                let desk = self.desk.clone();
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
                            d.forget_window(h);
                            w.remove_window();
                        }
                        cx.notify();
                    });
                });
            }
            return div();
        }
        let restore = self.blank.active.is_some() && blank.is_none();
        let editor = t.map(|t| t.e.clone());
        self.blank_focus(blank, w, cx);
        if blank.is_none()
            && (self.id != id || self.resume_editor || restore)
            && let Some(editor) = editor
        {
            self.resume_editor = false;
            self.id = id;
            self.format_error = None;
            editor.update(cx, |e, cx| e.focus(w, cx));
        }
        let s = parent.read(cx);
        let t = s.window_tab(h);
        let ordered = s.window_tabs(h);
        let names = tabs::tab_names(&ordered);
        let ids: Vec<_> = ordered.iter().map(|t| t.e.entity_id()).collect();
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
        let keys = slots.clone();
        let title = format!(
            "{} — CheKakObs",
            if blank.is_some() {
                stack::EMPTY_TITLE
            } else {
                t.map_or(stack::EMPTY_TITLE, |t| t.n.path.as_str())
            }
        );
        if self.title != title {
            w.set_window_title(&title);
            self.title = title;
        }
        let font = if s.appearance.mono {
            "Consolas"
        } else {
            "Segoe UI"
        };
        let size = px(s.appearance.font as f32);
        let hover = s.selected();
        let dirty = t.is_some_and(|t| t.e.read(cx).value().as_ref() != t.n.text);
        let conflict = t
            .filter(|t| blank.is_none() && t.conflict.is_some())
            .or_else(|| ordered.iter().copied().find(|t| t.conflict.is_some()));
        let status = if blank.is_some() {
            stack::EMPTY_TITLE.into()
        } else if let Some(error) = t.and_then(|t| t.conflict.as_ref()) {
            error.clone()
        } else if let Some(err) = &self.format_error {
            err.clone()
        } else if dirty {
            "Изменено".into()
        } else {
            "Сохранено".into()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("Segoe UI")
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
            .on_scroll(cx.listener(|p, _, w, cx| p.clear_preview(w, cx)))
            .capture_any_mouse_down(cx.listener(|p, _, w, cx| p.clear_preview(w, cx)))
            .on_modifiers_changed(cx.listener(move |p, e: &ModifiersChangedEvent, w, cx| {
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
                            !h.in_window(Some(w.window_handle())) || h.position != e.position
                        })
                    })
                    .unwrap_or_default()
                {
                    let _ = p.desk.update(cx, |s, cx| s.dismiss_hover(cx));
                }
            }))
            .capture_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                s.clear_preview(w, cx);
                if blank.is_some() && s.blank_key(e, w, cx) {
                    return;
                }
                let Some(key) = hotkeys::chord(&e.keystroke) else {
                    return;
                };
                let Ok(Some(cmd)) = s.desk.read_with(cx, |d, _| {
                    hotkeys::resolve(&d.workspace, &key).filter(|cmd| d.module_available(cmd))
                }) else {
                    return;
                };
                if matches!(cmd, Cmd::NewTab | Cmd::Quick)
                    || (blank.is_some() && matches!(cmd, Cmd::New))
                {
                    cx.stop_propagation();
                    w.prevent_default();
                    if !e.is_held {
                        if matches!(cmd, Cmd::New) {
                            s.open_from_blank(None, w, cx);
                        } else if matches!(cmd, Cmd::Quick) && blank.is_some() {
                            s.blank.input.update(cx, |q, cx| q.focus(w, cx));
                        } else {
                            s.pick_blank(None, w, cx);
                        }
                    }
                } else if matches!(
                    cmd,
                    Cmd::Format(_) | Cmd::Lines(_) | Cmd::Table(_) | Cmd::Cells(_)
                ) {
                    let _ = s.desk.update(cx, |d, cx| {
                        let Some(t) = d.window_tab(w.window_handle()) else {
                            return;
                        };
                        if !t.e.read(cx).focus_handle(cx).is_focused(w) {
                            return;
                        }
                        let id = t.e.entity_id();
                        cx.stop_propagation();
                        w.prevent_default();
                        if !e.is_held {
                            s.format_error = d.format_note(id, &cmd, w, cx).err();
                        }
                        cx.notify();
                    });
                } else if matches!(cmd, Cmd::Cycle(_) | Cmd::TabNumber(_)) {
                    cx.stop_propagation();
                    w.prevent_default();
                    let n = ids.len() + count;
                    let i = visual;
                    let next = match cmd {
                        Cmd::Cycle(true) => (i + 1) % n,
                        Cmd::Cycle(false) => (i + n - 1) % n,
                        Cmd::TabNumber(9) => n - 1,
                        Cmd::TabNumber(k) => k.saturating_sub(1),
                        _ => return,
                    };
                    let next = keys.logical(next, ids.len(), 0);
                    if let Some(id) = ids.get(next) {
                        s.select(*id, w, cx);
                    } else if next < n {
                        s.pick_blank(Some(next - ids.len()), w, cx);
                    }
                } else if matches!(cmd, Cmd::Close | Cmd::CloseWindow | Cmd::Save) {
                    cx.stop_propagation();
                    w.prevent_default();
                    if !e.is_held {
                        if blank.is_some() && matches!(cmd, Cmd::Close) {
                            s.close_blank(false, w, cx);
                        } else if matches!(cmd, Cmd::Save) {
                            s.commit(false, w, cx);
                        } else {
                            s.finish(matches!(cmd, Cmd::CloseWindow), w, cx);
                        }
                    }
                }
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
                                    let path = tab.n.path.clone();
                                    let owner = self.owner;
                                    let desk = self.desk.clone();
                                    let accent = s.accent();
                                    div()
                                        .id(("editor-tab", next))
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
                                        .child(if tab.conflict.is_some() {
                                            format!("⚠ {}", names[i])
                                        } else {
                                            names[i].clone()
                                        })
                                        .on_drag(
                                            tabs::DragTab::detached(tab),
                                            move |drag, _, w, cx| {
                                                drag.begin(desk.clone(), owner, w, cx)
                                            },
                                        )
                                        .drag_over::<tabs::DragTab>(move |d, _, _, _| {
                                            d.border_l_2().border_color(accent)
                                        })
                                        .on_drop(cx.listener(
                                            move |s, drag: &tabs::DragTab, w, cx| {
                                                cx.stop_propagation();
                                                s.reorder(drag, Some(next), w, cx)
                                            },
                                        ))
                                        .on_click(
                                            cx.listener(move |s, _, w, cx| s.select(next, w, cx)),
                                        )
                                } else {
                                    let i = i - ordered.len();
                                    let active = blanks[i];
                                    let owner = self.owner;
                                    let desk = self.desk.clone();
                                    let drag = empty_tabs::EmptyDrag::detached(
                                        desk.clone(),
                                        s.window_epoch.clone(),
                                        &self.blank.input,
                                        i,
                                        count,
                                        blank,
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
                                        .child(stack::EMPTY_TITLE)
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
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.pick_blank(Some(i), w, cx)
                                        }))
                                }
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
                                gpui_component::tooltip::Tooltip::new(stack::EMPTY_TITLE)
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.pick_blank(None, w, cx))),
                    )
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
                            .child("Вернуть в основное окно")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if blank.is_some() {
                                    s.close_blank(true, w, cx)
                                } else {
                                    s.finish(false, w, cx)
                                }
                            })),
                    ),
            )
            .when(blank.is_some(), |d| d.child(self.start_page(s, cx)))
            .when_some(t.filter(|_| blank.is_none()), |d, t| {
                let id = t.e.entity_id();
                d.child(
                    div()
                        .p_4()
                        .flex_1()
                        .min_h_0()
                        .font_family(font)
                        .text_size(size)
                        .id(("live-window", id))
                        .on_mouse_move(cx.listener(move |p, e: &MouseMoveEvent, w, cx| {
                            p.preview_link(id, e, w, cx)
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, ev: &MouseDownEvent, w, cx| {
                                let _ = s.desk.read_with(cx, |d, cx| {
                                    if let Some(t) = d
                                        .window_tab(w.window_handle())
                                        .filter(|t| t.e.entity_id() == id)
                                    {
                                        t.live_press(ev, cx)
                                    }
                                });
                            }),
                        )
                        .on_click(cx.listener(move |s, ev: &ClickEvent, w, cx| {
                            let Some(hit) = s
                                .desk
                                .read_with(cx, |d, cx| {
                                    d.window_tab(w.window_handle())
                                        .filter(|t| t.e.entity_id() == id)
                                        .and_then(|t| t.live_hit(ev, cx))
                                })
                                .ok()
                                .flatten()
                            else {
                                return;
                            };
                            cx.stop_propagation();
                            match hit {
                                live::Hit::Tag(name, toggle) => {
                                    let _ = s.owner.update(cx, |_, parent, cx| {
                                        let _ = s.desk.update(cx, |desk, cx| {
                                            desk.select_tag(&name, toggle, parent, cx)
                                        });
                                        parent.activate_window();
                                    });
                                }
                                live::Hit::Link(cmd) => {
                                    let _ = s.owner.update(cx, |_, parent, cx| {
                                        let _ = s
                                            .desk
                                            .update(cx, |desk, cx| desk.action(cmd, parent, cx));
                                        parent.activate_window();
                                    });
                                }
                                live::Hit::Task(mark) => {
                                    let _ = s.desk.update(cx, |d, cx| {
                                        s.format_error = d.toggle_live(id, mark, w, cx).err();
                                    });
                                    cx.notify();
                                }
                            }
                        }))
                        .child(
                            Editor::new(&t.e)
                                .size_full()
                                .appearance(false)
                                .bordered(false)
                                .font_family(font)
                                .text_size(size)
                                .aria_label("Текст заметки"),
                        ),
                )
            })
            .child(
                div()
                    .bg(s.panel())
                    .px_4()
                    .py_1()
                    .text_color(s.accent())
                    .flex()
                    .items_center()
                    .gap_2()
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
                    .child(div().flex_1().min_w_0().truncate().child(status)),
            )
            .children(s.hover_card(Some(h), w, cx))
    }
}
