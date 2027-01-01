use super::*;
mod background;
use reading::find::Host;
impl Host for Popout {
    fn open_find_source(
        &mut self,
        owner: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let f = self
            .reader_find
            .as_ref()
            .filter(|f| f.owner == owner)
            .ok_or("Reading panel changed")?;
        let r = self
            .readers
            .get(&owner)
            .ok_or("Reading window unavailable")?;
        if self.id != Some(owner) || r.loading || r.error.is_some() || self.blank.active.is_some() {
            return Err("Wait for reading layout");
        }
        let (target, action) = self
            .desk
            .read_with(cx, |d, cx| {
                let tab = d
                    .window_tab(w.window_handle())
                    .filter(|t| t.e.entity_id() == owner && r.current_for(t, cx))
                    .ok_or("Reading window changed")?;
                f.source_hit(&r.sources, &r.rows, r.map.as_deref(), d, tab, cx)
            })
            .map_err(|_| "Owner closed")??;
        let run = self.reader_source_runner(owner, Some(target), cx);
        self.find_action(owner, reading::find::Op::Dismiss, w, cx);
        run(action, w, cx);
        Ok(())
    }
    fn select_find_hit(&mut self, owner: EntityId, cx: &App) -> Result<(), &'static str> {
        let f = self
            .reader_find
            .as_ref()
            .filter(|f| f.owner == owner)
            .ok_or("Reading panel unavailable")?;
        let r = self
            .readers
            .get(&owner)
            .ok_or("Reading window unavailable")?;
        if self.id != Some(owner) || r.loading || r.error.is_some() || !f.on_page(&r.sources) {
            return Err("Wait for reading layout");
        }
        let hidden = self
            .desk
            .read_with(cx, |d, _| d.selection_hidden(&r.rows))
            .map_err(|_| "Owner closed")?;
        self.reader_selection.select_hit(
            &r.sources,
            &r.rows,
            &hidden,
            &r.scroll,
            f.visible_hit(cx)?,
        )
    }
    fn find_content(
        &self,
        owner: EntityId,
    ) -> Option<(
        &reading::find::Find,
        &[vault::ReadingLine],
        Option<&reading::viewport::Page>,
    )> {
        let f = self.reader_find.as_ref().filter(|f| f.owner == owner)?;
        let reader = self.readers.get(&owner)?;
        Some((f, &reader.rows, reader.map.as_deref()))
    }
    fn reveal_match(
        &mut self,
        owner: EntityId,
        generation: &std::sync::Weak<vault::ReadingSources>,
        index: usize,
    ) -> bool {
        if self.id != Some(owner) || self.blank.active.is_some() {
            return false;
        }
        let Some(r) = self.readers.get_mut(&owner) else {
            return false;
        };
        if !generation.ptr_eq(&Arc::downgrade(&r.sources)) || index >= r.rows.len() {
            return false;
        }
        Desk::reveal_reading_row(&mut r.rows, index);
        r.scroll.remember_folds(&r.rows);
        true
    }
    fn key_owner(&self, _: &Window, _: &App) -> Option<EntityId> {
        self.id
    }
    fn find_slot(&mut self, _: EntityId) -> &mut Option<reading::find::Find> {
        &mut self.reader_find
    }
}
impl Popout {
    pub(super) fn restore_reading_search(
        &mut self,
        saved: crate::layout::reading_search::Saved,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.id else { return };
        if self.blank.active.is_some() || self.reader_find.is_some() {
            return;
        }
        let Some(parent) = self.desk.upgrade() else {
            return;
        };
        let desk = parent.read(cx);
        let Some(t) = desk.window_tab(w.window_handle()) else {
            return;
        };
        if t.e.entity_id() != id || !saved.matches(t) || t.e.read(cx).is_composing() {
            return;
        }
        let lang = desk.appearance.language;
        if !self.readers.contains_key(&id) {
            self.refresh_reader(w, cx);
        }
        if let Some(r) = self.readers.get(&id) {
            self.install_find(
                id,
                r.scroll.clone(),
                r.focus.clone(),
                lang,
                Some(&saved.search),
                w,
                cx,
            );
            cx.notify();
        }
    }

    pub(super) fn start_reader_find(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = self.readers.get(&id) {
            let seed = self
                .desk
                .read_with(cx, |d, _| {
                    self.reader_selection.find_text(
                        &r.sources,
                        &r.rows,
                        &d.selection_hidden(&r.rows),
                    )
                })
                .ok()
                .flatten();
            self.start_find(
                id,
                r.scroll.clone(),
                r.focus.clone(),
                self.input_language,
                seed,
                w,
                cx,
            );
        }
    }
}
mod pdfs;
use gpui_component::input::Rope;
use ropey::{LineType, extra::esoterica::ropes_are_instances};

pub(super) struct Reader {
    tables: reading::tables::Cache,
    pub(super) code: reading::code::Blocks,
    pub(super) rows: Vec<vault::ReadingLine>,
    source: Rope,
    pub(super) path: String,
    pub(super) revision: String,
    pub(super) images: Vec<String>,
    pub(super) sources: Arc<vault::ReadingSources>,
    tree: std::sync::Weak<Vault>,
    selection_session: std::sync::Weak<()>,
    pub(super) map: Option<std::rc::Rc<reading::viewport::Page>>,
    pending: Option<Arc<()>>,
    queued: bool,
    pub(super) loading: bool,
    pub(super) after_task: Option<(Option<bool>, vault::Task)>,
    pub(super) error: Option<String>,
    pub(super) figures: Vec<vault::Figure>,
    pub(super) history: reading::TaskTrail,
    pub(super) section: Option<outline::Restore>,
    pdf_indices: Vec<usize>,
    pub(super) pdf_pages: std::collections::BTreeMap<usize, vault::PdfTarget>,
    pub(super) scroll: reading::Viewport,
    restore: Option<vault::View>,
    pub(super) moving_search: Option<crate::layout::reading_search::Saved>,
    pub(super) moving_selection: Option<Arc<reading::selection::MovedSelection>>,
    entry_top: Option<reading::viewport::EditorTop>,
    pub(super) focus: FocusHandle,
    pub(super) cursor: usize,
}

impl Reader {
    pub(super) fn new(path: String, e: &EditorState, focus: FocusHandle) -> Self {
        Self {
            tables: Default::default(),
            code: Default::default(),
            rows: vec![],
            source: e.committed_text().clone(),
            path,
            revision: String::new(),
            images: vec![],
            sources: Arc::default(),
            figures: vec![],
            history: Default::default(),
            section: None,
            after_task: None,
            pdf_indices: vec![],
            pdf_pages: Default::default(),
            scroll: Default::default(),
            restore: None,
            moving_search: None,
            moving_selection: None,
            entry_top: None,
            focus,
            cursor: e.selected_range().start,
            tree: Default::default(),
            selection_session: Default::default(),
            map: None,
            pending: None,
            queued: false,
            loading: false,
            error: None,
        }
    }

    pub(super) fn pending_view_matches(&self, tab: &Tab) -> bool {
        self.restore
            .as_ref()
            .is_some_and(|v| v.path == tab.n.path && v.revision == tab.n.rev)
    }

    pub(super) fn defer_restore(&mut self, view: vault::View) {
        self.entry_top = None;
        self.restore = Some(view);
        self.queued = true;
    }

    pub(super) fn snapshot(&self, t: &Tab, cx: &App) -> Option<vault::DetachedReading> {
        if let Some(view) = &self.restore
            && view.path == t.n.path
            && view.revision == t.n.rev
        {
            return Some(vault::DetachedReading {
                y: view.reading_y.min(0),
                anchor: view.reading_anchor,
                folds: view.reading_folds.clone(),
            });
        }
        let current = self.current_for(t, cx) && self.revision == t.n.rev;
        Some(vault::DetachedReading {
            y: if current {
                f32::from(self.scroll.offset().y).round().min(0.) as i32
            } else {
                0
            },
            anchor: current
                .then(|| self.scroll.capture(t.e.read(cx).text()))
                .flatten(),
            folds: current.then(|| self.scroll.saved_folds()).flatten(),
        })
    }

    pub(super) fn current_for(&self, t: &Tab, cx: &App) -> bool {
        self.path == t.n.path
            && !self.loading
            && self.error.is_none()
            && self.after_task.is_none()
            && ropes_are_instances(&self.source, t.e.read(cx).committed_text())
    }

    pub(super) fn at_position(&self, byte: usize) -> bool {
        let Some(top) = self.scroll.at_body_row() else {
            return false;
        };
        byte <= self.source.len()
            && self.source.is_char_boundary(byte)
            && self.rows.get(top).is_some_and(|l| {
                l.depth == 0
                    && l.covers_row(self.source.byte_to_line_idx(byte, LineType::LF) as u32)
            })
    }
    pub(super) fn focus_page(&self, w: &mut Window, cx: &mut App) {
        self.focus.focus(w, cx);
    }
    pub(super) fn jump_heading(&mut self, index: usize, cursor: usize) {
        self.entry_top = None;
        self.restore = None;
        self.cursor = cursor;
        Desk::reveal_reading_row(&mut self.rows, index);
        self.scroll.remember_folds(&self.rows);
        self.scroll.scroll_to_top_of_item(index);
    }
    pub(super) fn follow_selection(&mut self) {
        self.entry_top = None;
        self.restore = None;
        // A second jump to the same marker still has to scroll back to it.
        self.cursor = usize::MAX;
    }
    pub(super) fn restore_visit(&mut self, view: &vault::View, cursor: usize) {
        self.entry_top = None;
        self.cursor = cursor;
        if self.revision == view.revision && self.path == view.path {
            self.restore = None;
            self.scroll.restore(view, &self.source);
            self.scroll
                .install_folds(&self.sources, &self.revision, &mut self.rows);
        } else {
            self.restore = Some(view.clone());
        }
    }

    fn jump(&mut self, row: usize) {
        let index = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, l)| l.depth == 0 && l.source_row as usize <= row)
            .map(|(i, _)| i)
            .next_back()
            .unwrap_or(0);
        if index < self.rows.len() {
            Desk::reveal_reading_row(&mut self.rows, index);
            self.scroll.remember_folds(&self.rows);
            if index == 0 && row < self.rows[0].source_row as usize {
                self.scroll.scroll_to_start();
            } else {
                self.scroll.scroll_to_top_of_item(index);
            }
        }
    }
    fn reveal(&mut self, byte: usize) {
        self.cursor = byte.min(self.source.len());
        self.jump(self.source.byte_to_line_idx(self.cursor, LineType::LF));
    }
}

impl Popout {
    pub(super) fn toggle_reader(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use reading::find::Transfer;
        let Some(id) = self.id else { return };
        let Some(parent) = self.desk.upgrade() else {
            return;
        };
        let h = w.window_handle();
        if parent.read(cx).window_base_edit(h, id) {
            parent.update(cx, |d, cx| d.guard_base_blocks(Some(h), cx));
            return;
        }
        let Some(t) = parent
            .read(cx)
            .window_tab(h)
            .filter(|t| t.e.entity_id() == id)
        else {
            return;
        };
        let editor = t.e.clone();
        if editor.read(cx).is_composing()
            || self.reader_find.as_ref().is_some_and(|f| f.composing(cx))
        {
            return;
        }
        if let Some(r) = self.readers.remove(&id) {
            let returns = parent.read(cx).reading_returns.clone();
            returns.take(&editor);
            if r.current_for(t, cx) {
                let moved = self.reader_selection.active(&r.sources)
                    && self.reader_selection.apply_to_editor(
                        &returns,
                        &editor,
                        &r.sources,
                        &r.rows,
                        &parent.read(cx).selection_hidden(&r.rows),
                        cx,
                    );
                if !moved && self.reader_find.is_none() {
                    crate::sync_scroll::Surface::return_to_editor(&r.scroll, &editor, cx);
                }
            }
            self.leave_reading_search(&editor, cx);
            self.resume_editor = true;
            self.format_error = None;
        } else {
            let top = reading::viewport::EditorTop::capture(editor.read(cx));
            self.refresh_reader(w, cx);
            if let Some(r) = self.readers.get_mut(&id) {
                r.entry_top = top;
                let scroll = r.scroll.clone();
                let focus = r.focus.clone();
                self.enter_reading_search(&editor, scroll, focus, self.input_language, w, cx);
            }
        }
        cx.notify();
    }
    pub(super) fn refresh_reader(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        let Some(t) = d.window_tab(h) else { return };
        let id = t.e.entity_id();
        let e = t.e.read(cx);
        if e.is_composing() || t.opening || self.id != Some(id) {
            return;
        }
        if !self.readers.contains_key(&id) {
            self.card_history = None;
            let focus = cx.focus_handle();
            self.readers
                .insert(id, Reader::new(t.n.path.clone(), e, focus));
            self.readers[&id].focus.focus(w, cx);
            self.clear_preview(w, cx);
        }
        self.format_error = None;
        self.request_page(h, true, cx);
        cx.notify();
    }
    pub(super) fn sync_reader(
        &mut self,
        parent: &Entity<Desk>,
        h: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = parent.read(cx).window_tab(h) else {
            return;
        };
        let id = t.e.entity_id();
        let Some(reader) = self.readers.get_mut(&id) else {
            return;
        };
        let e = t.e.read(cx);
        if reader.pending.is_none()
            && reader.error.is_none()
            && (reader.queued
                || reader.sources.strict_line_breaks
                    != parent.read(cx).workspace.strict_line_breaks
                || reader.sources.folding != parent.read(cx).workspace.folding()
                || reader.path != t.n.path
                || !ropes_are_instances(&reader.source, e.committed_text())
                || !reader.tree.ptr_eq(&Arc::downgrade(&parent.read(cx).v)))
        {
            self.request_page(h, true, cx);
            return;
        }
        let cursor = e.selected_range().start;
        if reader.cursor != cursor && ropes_are_instances(&reader.source, e.committed_text()) {
            reader.reveal(cursor);
        }
        if self.palette.is_none() && self.link_choice.is_none() && e.focus_handle(cx).is_focused(w)
        {
            reader.focus.focus(w, cx);
        }
    }
    fn reading_selection_command(&mut self, command: reading::selection::Command, cx: &mut App) {
        let Some(reader) = self.id.and_then(|id| self.readers.get(&id)) else {
            return;
        };
        if command.scroll_only(&reader.scroll) {
            return;
        }
        let Ok((hidden, error)) = self.desk.read_with(cx, |d, _| {
            (d.selection_hidden(&reader.rows), command.failure(d))
        }) else {
            return;
        };
        self.format_error = self
            .reader_selection
            .apply(
                command,
                &reader.sources,
                &reader.rows,
                &hidden,
                &reader.scroll,
                cx,
            )
            .err()
            .map(|_| error.to_owned());
    }

    pub(super) fn reader_scroll(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(reader) = self.id.and_then(|id| self.readers.get(&id)) else {
            return false;
        };
        if reader.focus.is_focused(w)
            && !reader.loading
            && reader.error.is_none()
            && let Some(command) = self.reader_selection.shortcut(e, &reader.sources)
        {
            if !e.is_held || command.repeats() {
                self.reading_selection_command(command, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return true;
        }
        if reader.focus.is_focused(w)
            && let Some(key) = hotkeys::chord(&e.keystroke)
            && matches!(key.as_str(), "Ctrl+Z" | "Ctrl+Y" | "Ctrl+Shift+Z")
        {
            let redo = key != "Ctrl+Z";
            if !e.is_held
                && let Some(id) = self.id
            {
                self.history_press.claim(&e.keystroke);
                if reader.loading || reader.after_task.is_some() || reader.error.is_some() {
                    cx.stop_propagation();
                    w.prevent_default();
                    return true;
                }
                if let Some(task) = reader.history.next(id, redo).cloned() {
                    self.reader_task(id, task, Some(redo), w, cx);
                } else if reader
                    .section
                    .as_ref()
                    .is_some_and(|step| step.redo == redo)
                {
                    self.replay_window_section(id, redo, w, cx);
                }
            }
            cx.stop_propagation();
            w.prevent_default();
            return true;
        }
        false
    }
    pub(super) fn activate_reader_property(
        &mut self,
        id: EntityId,
        click: reading::metadata::Activation,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.id != Some(id)
            || self.blank.active.is_some()
            || self.field_sheet.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.search.input.read(cx).is_composing()
            || cx.has_active_drag()
        {
            return;
        }
        let Some(r) = self.readers.get(&id) else {
            return;
        };
        let Ok(Some(cmd)) = self.desk.read_with(cx, |d, cx| {
            let t = d.window_tab(w.window_handle())?;
            if t.e.entity_id() != id
                || t.conflict.is_some()
                || t.opening
                || d.jump_busy(cx)
                || !r.current_for(t, cx)
            {
                return None;
            }
            let panel = reading::metadata::panel(&d.workspace, &r.scroll, r.map.as_deref());
            click.command(d, t, panel, m)
        }) else {
            return;
        };
        match cmd {
            Cmd::SearchProperty(query) => {
                self.try_property_or_tag_search("", false, Some(query), w, cx);
            }
            Cmd::CheckProperty(key, item, checked, _, _) => {
                self.check_reading_field(id, key, item, checked, w, cx)
            }
            Cmd::Property(key, op, _, _) => self.edit_reading_field(id, key, op, w, cx),
            Cmd::AddInlineProperty => self.edit_reading_field(
                id,
                String::new(),
                vault::properties::Action::Add(vault::properties::Format::Text),
                w,
                cx,
            ),
            _ => self.route_link(cmd, w, cx),
        }
    }

    pub(super) fn reader_view(
        &self,
        d: &Desk,
        id: EntityId,
        mut panels: std::collections::BTreeMap<usize, Div>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let r = &self.readers[&id];
        let page = r
            .scroll
            .attach(div(), &r.map, &self.reader_selection.layouts, &d.appearance)
            .id(("window-read", id))
            .track_focus(&r.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&r.scroll);
        if r.rows.is_empty() && r.revision.is_empty() {
            return page
                .child(
                    r.error
                        .clone()
                        .unwrap_or_else(|| "Подготовка страницы…".into()),
                )
                .into_any_element();
        }
        let find = self.reader_find.as_ref().filter(|f| f.owner == id);
        if let Some(f) = find {
            f.begin();
        }
        let owner = cx.weak_entity();
        let run: reading::metadata::Handler = std::rc::Rc::new(move |click, m, w, cx| {
            let _ = owner.update(cx, |p, cx| p.activate_reader_property(id, click, m, w, cx));
        });
        let writable = d
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .is_some_and(|t| !t.opening && t.conflict.is_none() && t.e.read(cx).is_editable());
        let mut page = reading::metadata::Content::new(
            page,
            d,
            &r.scroll,
            r.map.as_deref(),
            find,
            &r.path,
            writable,
            run,
        );
        let mut block_tail = false;
        let mut hidden = vec![false; r.rows.len()];
        let mut folded_until = 0;
        for (i, line) in r.rows.iter().enumerate() {
            if let Some(f) = find {
                f.track_row(i, line);
            }
            if let Some(parent) = line.parent_callout {
                hidden[i] = hidden[parent]
                    || r.rows[parent]
                        .callout
                        .as_ref()
                        .is_some_and(|c| c.fold == Some(true));
            }
            if hidden[i] || i < folded_until {
                hidden[i] = true;
                let panel = (d.workspace.bases && line.base.is_some()) || panels.contains_key(&i);
                let mut skip = panel;
                if let Some(code) = &line.code {
                    if let Some(header) = &code.header {
                        skip |= header
                            .diagram
                            .as_ref()
                            .is_some_and(|key| d.figures.ready(key));
                    } else {
                        skip |= block_tail;
                    }
                    block_tail = skip && !code.last;
                } else {
                    block_tail = false;
                }
                if !skip
                    && !r.pdf_pages.contains_key(&i)
                    && let Some(f) = find
                {
                    f.hidden_row(i, line, d, true);
                }
                page = page.child(div().h(px(0.)));
                continue;
            }
            if line.layout.folded
                && let Some(end) = line.layout.fold_end
            {
                folded_until = end;
            }
            if (d.workspace.bases && line.base.is_some()) || panels.contains_key(&i) {
                block_tail = line.code.as_ref().is_some_and(|c| !c.last);
                let panel = panels.remove(&i).unwrap_or_else(|| {
                    div()
                        .p_2()
                        .child("Достигнут лимит встроенных баз на странице")
                });
                let mut container = div().py_2();
                if let Some(header) = line.code.as_ref().and_then(|code| code.header.as_ref())
                    && header.language == "query"
                {
                    let displayed = Arc::downgrade(&r.sources);
                    container =
                        container
                            .px_3()
                            .bg(d.panel())
                            .rounded_md()
                            .child(d.reading_code_header(
                                i,
                                header,
                                None,
                                None,
                                move |p, _| {
                                    p.id == Some(id)
                                        && p.readers.get(&id).is_some_and(|reader| {
                                            displayed.ptr_eq(&Arc::downgrade(&reader.sources))
                                        })
                                },
                                cx,
                            ));
                }
                page = page.child(container.child(panel));
                continue;
            }
            if let Some(code) = &line.code {
                if let Some(header) = &code.header {
                    block_tail = false;
                    if let Some(rendered) =
                        header.diagram.as_ref().and_then(|key| d.figures.view(key))
                    {
                        block_tail = !code.last;
                        page = page.child(div().py_2().child(rendered));
                        continue;
                    }
                } else if block_tail {
                    block_tail = !code.last;
                    page = page.child(div().h(px(0.)));
                    continue;
                }
            } else {
                block_tail = false;
            }
            let quoted = line.layout.quotes;
            let quote = (quoted > 0 && line.callout.is_none() && line.parent_callout.is_none())
                .then(|| {
                    reading::colors::quote(
                        d.appearance.light,
                        f32::from(d.appearance.note_font()),
                        d.accent(),
                    )
                });
            let indent = quote.map_or_else(
                || (line.depth + quoted).min(16) as f32 * 16.,
                |q| line.depth.min(16) as f32 * 14. + q.extra(quoted, 1.),
            );
            let list_indent = reading::lists::indent(
                line.layout.list_depth,
                d.appearance.note_font(),
                d.appearance.light,
            );
            if let Some(height) = reading::lists::paragraph_row(
                line.layout,
                reading::colors::tasks(d.appearance.light),
                f32::from(d.appearance.note_font()),
            ) {
                let row = div()
                    .id(("reader-row", i))
                    .h(height)
                    .flex_none()
                    .ml(px(indent));
                page = page.child(self.source_row(d, id, r, row, i, cx));
                continue;
            }
            let mut row = div()
                .id(("reader-row", i))
                .mt(reading::lists::gap(
                    line.layout,
                    d.appearance.note_font(),
                    d.appearance.light,
                ))
                .ml(px(indent
                    + list_indent
                    + reading::lists::plain_indent(
                        line.layout,
                        d.appearance.note_font(),
                    )))
                .when(
                    (list_indent > 0. || line.layout.plain_guides != 0)
                        && d.workspace.show_indent_guides(),
                    |s| {
                        s.relative().child(reading::lists::guides(
                            line.layout,
                            d.appearance.note_font(),
                            d.appearance.light,
                        ))
                    },
                )
                .min_h(px(21.))
                .px_2()
                .py_1()
                .when(
                    line.depth > 0 || line.layout.quotes > 0 || line.parent_callout.is_some(),
                    |b| b.border_l_2().border_color(d.selected()),
                )
                .when_some(quote, |b, q| q.nested(b, quoted, 1.))
                .when(line.task.as_ref().is_some_and(|t| t.done), |b| {
                    b.text_color(reading::colors::completed_task(d.appearance.light))
                        .when(
                            reading::colors::tasks(d.appearance.light).strike == Some(true),
                            |el| el.line_through(),
                        )
                })
                .when(line.heading, |b| {
                    let em = f32::from(d.appearance.note_font());
                    let style = reading::colors::tasks(d.appearance.light);
                    reading::lists::heading_text(
                        b.mt(reading::lists::heading_margin(line, style, em)
                            + reading::lists::gap(
                                line.layout,
                                d.appearance.note_font(),
                                d.appearance.light,
                            )),
                        style,
                        line.heading_level,
                        em,
                        em * reading::lists::heading_scale(line.heading_level),
                    )
                    .text_color(reading::colors::heading(
                        d.appearance.light,
                        line.heading_level,
                        d.accent(),
                    ))
                });
            if let Some(c) = line.callout.as_ref().or_else(|| {
                line.parent_callout
                    .and_then(|p| r.rows.get(p)?.callout.as_ref())
            }) {
                let color = reading::callout_color(c.kind, &c.identifier, d.appearance.light);
                row = reading::colors::frame(
                    row.bg(Rgba { a: 0.1, ..color }),
                    &r.rows,
                    i,
                    color,
                    d.appearance.light,
                    d.appearance.note_font() as f32,
                );
                if line.callout.is_some() {
                    row = row
                        .flex()
                        .gap_2()
                        .text_color(color)
                        .font_weight(FontWeight(
                            reading::colors::tasks(d.appearance.light).semibold_weight(),
                        ))
                        .child(reading::callout_icons::element(
                            c,
                            d.appearance.light,
                            color,
                            d.appearance.note_font() as f32,
                        ));
                }
            }
            if let Some(code) = &line.code {
                row = row
                    .px_3()
                    .py_0()
                    .bg(reading::colors::color(
                        d.appearance.light,
                        "--code-background",
                        d.panel(),
                    ))
                    .when_some(
                        reading::colors::get(d.appearance.light, "--code-normal"),
                        |el, c| el.text_color(c),
                    )
                    .when(code.last || line.layout.folded, |b| b.pb_2().rounded_b_md());
                if let Some(header) = &code.header {
                    let displayed = Arc::downgrade(&r.sources);
                    let generation = displayed.clone();
                    let fold = reading::code::fold_button(
                        i,
                        line,
                        d.appearance.language,
                        move |p, cx| {
                            if p.id == Some(id)
                                && let Some(reader) = p.readers.get_mut(&id)
                                && generation.ptr_eq(&Arc::downgrade(&reader.sources))
                            {
                                reading::lists::toggle_block(&mut reader.rows, i, false);
                                reader.scroll.remember_folds(&reader.rows);
                                if let Some(find) = &p.reader_find {
                                    find.invalidate_layout();
                                }
                                cx.notify();
                            }
                        },
                        cx,
                    );
                    row = row.rounded_t_md().child(d.reading_code_header(
                        i,
                        header,
                        r.code.at(&r.rows, i),
                        fold,
                        move |p, _| {
                            p.id == Some(id)
                                && p.readers.get(&id).is_some_and(|reader| {
                                    displayed.ptr_eq(&Arc::downgrade(&reader.sources))
                                })
                        },
                        cx,
                    ));
                }
                let body = r.code.body(
                    &r.rows,
                    i,
                    d.appearance.note_font(),
                    self.reader_run(d, i, line, 0..line.text.len(), cx),
                    cx,
                );
                page = page.child(self.source_row(d, id, r, row.child(body), i, cx));
                continue;
            }
            if line.layout.fold_end.is_some()
                || line.layout.list_depth > 0
                || line.layout.indent_columns.is_some()
                || line.heading
            {
                let displayed = Arc::downgrade(&r.sources);
                row = row.flex().items_start().child(reading::lists::gutter(
                    d,
                    line,
                    ("reader-block-fold", i),
                    cx.listener(move |p, e: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(reader) = p.readers.get_mut(&id)
                            && displayed.ptr_eq(&Arc::downgrade(&reader.sources))
                        {
                            reading::lists::toggle_block(&mut reader.rows, i, e.modifiers().shift);
                            reader.scroll.remember_folds(&reader.rows);
                            if let Some(find) = &p.reader_find {
                                find.invalidate_layout();
                            }
                            cx.notify();
                        }
                    }),
                ));
            }
            if let Some(c) = &line.callout
                && let Some(folded) = c.fold
            {
                let displayed = Arc::downgrade(&r.sources);
                row = row.flex().gap_2().child(
                    div()
                        .id(("reader-fold", i))
                        .role(Role::Button)
                        .aria_label(if folded {
                            d.appearance
                                .language
                                .text("Развернуть выноску", "Expand callout")
                        } else {
                            d.appearance
                                .language
                                .text("Свернуть выноску", "Collapse callout")
                        })
                        .cursor_pointer()
                        .child(if folded { "▸" } else { "▾" })
                        .on_click(cx.listener(move |p, e: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(reader) = p
                                .readers
                                .get_mut(&id)
                                .filter(|r| displayed.ptr_eq(&Arc::downgrade(&r.sources)))
                                && reading::lists::set_callout(
                                    &mut reader.rows,
                                    i,
                                    e.modifiers().shift,
                                    !folded,
                                )
                            {
                                reader.scroll.remember_folds(&reader.rows);
                                if let Some(find) = &p.reader_find {
                                    find.invalidate_layout();
                                }
                                cx.notify();
                            }
                        })),
                );
            }
            if line.layout.rule && line.code.is_none() && line.table.is_none() {
                let rule = div()
                    .w_full()
                    .h(px(1.))
                    .bg(reading::rule_color(d.appearance.light));
                page = page.child(self.source_row(d, id, r, row.py_3().child(rule), i, cx));
                continue;
            }
            if let Some(target) = r.pdf_pages.get(&i).or(line.pdf.as_ref()) {
                row = row.child(self.reader_pdf(d, id, i, target, cx));
            } else if let Some(attachment) = self.reader_attachment(d, i, line, cx) {
                row = row.child(attachment);
            } else if d.workspace.canvas
                && let Some(pic) = &line.canvas
            {
                row = row.child(self.reader_picture(d, i, 0, pic, cx));
            } else if let Some(pic) = &line.picture {
                row = row.child(self.reader_picture(d, i, 0, pic, cx));
            } else if line.table.is_some() {
                row = row.py_0().min_w_0();
            } else {
                let mut start = line.layout.prefix_bytes;
                if let Some(task) = line.task.clone() {
                    let displayed = Arc::downgrade(&r.sources);
                    start = "☐  ".len();
                    row = row.flex().items_start().child(
                        reading::task_box::control(
                            ("reader-task", i),
                            &line.text,
                            task.done,
                            d.appearance.light,
                            d.appearance.note_font(),
                            d.appearance.language,
                        )
                        .on_click(cx.listener(move |p, _, w, cx| {
                            cx.stop_propagation();
                            if p.readers
                                .get(&id)
                                .is_some_and(|r| displayed.ptr_eq(&Arc::downgrade(&r.sources)))
                            {
                                p.reader_task(id, task.clone(), None, w, cx);
                            }
                        })),
                    );
                }
                row = row.child(self.reader_text(d, i, line, start..line.text.len(), cx));
            }
            page = page.child(self.source_row(d, id, r, row, i, cx));
        }
        let page = self.reader_selection.track_page(
            page.finish(),
            &r.sources,
            &r.scroll,
            &r.code,
            |p| Some(&mut p.reader_selection),
            cx,
        );
        if let Some(f) = find {
            f.wrap(
                page,
                &r.sources,
                &r.code,
                d,
                !r.loading && r.error.is_none(),
                cx,
            )
        } else {
            page.into_any_element()
        }
    }

    pub(super) fn reader_source_runner(
        &self,
        id: EntityId,
        target: Option<reading::source::Target>,
        cx: &Context<Self>,
    ) -> impl Fn(reading::source::Action, &mut Window, &mut App) + Clone + use<> {
        use reading::source::{Action, Location};
        let view = cx.weak_entity();
        let owner = self.owner;
        let desk = self.desk.clone();
        move |action, w: &mut Window, cx: &mut App| {
            let Some(target) = &target else { return };
            if matches!(action, Action::Page(_) | Action::Find) {
                let _ = view.update(cx, |p, cx| {
                    if p.id == Some(id)
                        && p.blank.active.is_none()
                        && let Some(reader) = p.readers.get(&id)
                        && !reader.loading
                        && reader.error.is_none()
                        && target.page.ptr_eq(&Arc::downgrade(&reader.sources))
                    {
                        if let Action::Page(command) = action {
                            reader.focus.focus(w, cx);
                            p.reading_selection_command(command, cx);
                        } else {
                            p.start_reader_find(id, w, cx);
                        }
                        cx.notify();
                    }
                });
                return;
            }
            let h = w.window_handle();
            let (view, desk, target) = (view.clone(), desk.clone(), target.clone());
            // The editor can live in this same window. Release the event borrow
            // before selecting it and keep the originating reader unborrowed.
            cx.defer(move |cx| {
                let _ = owner.update(cx, |_, main, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        let Some(view) = view.upgrade() else { return };
                        let p = view.read(cx);
                        let current = p.id == Some(id)
                            && p.blank.active.is_none()
                            && p.palette.is_none()
                            && p.link_choice.is_none()
                            && d.window_tab(h)
                                .is_some_and(|t| t.e.entity_id() == id && !t.opening)
                            && p.readers.get(&id).is_some_and(|r| {
                                !r.loading
                                    && r.error.is_none()
                                    && target.page.ptr_eq(&Arc::downgrade(&r.sources))
                            });
                        let result = if current && matches!(action, Action::OpenSelection | Action::Selected(..) | Action::SelectedCells(..)) {
                            let selected = p.readers.get(&id).and_then(|r|
                                p.reader_selection.editor_target(&r.sources, &r.rows, &d.selection_hidden(&r.rows)));
                            match selected {
                                Some((source, selection)) if action == Action::OpenSelection
                                    || (action == selection && Arc::ptr_eq(&target.origin, &source.origin)) =>
                                    d.resolve_reader_action(Location::Window(h), &source, selection, main, cx),
                                Some(_) => Err(d.appearance.language.text("Выделение изменилось", "Selection changed").into()),
                                None => Err(d.appearance.language.text(
                                    "Выделите непрерывный текст без скрытой разметки или ячейки одной полной таблицы",
                                    "Select continuous text without hidden markup or cells in one complete table").into()),
                            }
                        } else if current {
                            d.resolve_reader_action(Location::Window(h), &target, action, main, cx)
                        } else {
                            Err("Страница изменилась. Повторите действие в режиме чтения".into())
                        };
                        if result.is_ok() && matches!(action, Action::Reveal | Action::Bookmark | Action::BookmarkHeading) {
                            main.activate_window();
                        }
                        view.update(cx, |p, cx| {
                            if p.id == Some(id) {
                                p.format_error = result.err();
                                cx.notify();
                            }
                        });
                        cx.notify();
                    });
                });
            });
        }
    }

    fn source_row(
        &self,
        d: &Desk,
        id: EntityId,
        reader: &Reader,
        row: Stateful<Div>,
        i: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        use reading::source::Target;
        let line = &reader.rows[i];
        let target = Target::new(line, &reader.sources);
        let enabled = target.is_some();
        let run = self.reader_source_runner(id, target, cx);
        let row = if let Some(table) = &line.table {
            row.child(d.table_row(
                table,
                reader.tables.columns(d, &reader.rows, i, table, cx),
                i,
                |range| self.reader_text(d, i, line, range, cx),
                run.clone(),
                |j, cell| {
                    self.reader_selection.bind_cell(
                        cell,
                        &reader.sources,
                        table,
                        i,
                        j,
                        reader.focus.clone(),
                        d.accent().opacity(0.28),
                        |p| Some(&mut p.reader_selection),
                        cx,
                    )
                },
            ))
        } else {
            row
        };
        if !enabled {
            return row.into_any_element();
        }
        let owner = cx.weak_entity();
        let page = Arc::downgrade(&reader.sources);
        d.source_menu(
            row,
            line,
            i,
            Some((
                self.reader_selection.active(&reader.sources),
                self.reader_selection.has_cells(&reader.sources),
            )),
            move |cx| {
                owner
                    .read_with(cx, |p, cx| {
                        let Some(r) = p.readers.get(&id).filter(|r| {
                            !r.loading
                                && r.error.is_none()
                                && page.ptr_eq(&Arc::downgrade(&r.sources))
                        }) else {
                            return false;
                        };
                        p.desk
                            .read_with(cx, |desk, _| {
                                p.reader_selection
                                    .editor_target(
                                        &r.sources,
                                        &r.rows,
                                        &desk.selection_hidden(&r.rows),
                                    )
                                    .is_some()
                            })
                            .unwrap_or(false)
                    })
                    .unwrap_or(false)
            },
            run,
        )
    }
    fn reader_text(
        &self,
        d: &Desk,
        i: usize,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        if range.is_empty() {
            return div().into_any_element();
        }
        let mut start = range.start;
        let mut flow = div().flex().flex_wrap().min_w_0().items_center();
        let mut objects = Vec::new();
        let mut child = 0;
        for (r, span) in &line.spans {
            if r.start < start || r.end > range.end || r.is_empty() {
                continue;
            }
            let item = match span {
                vault::Inline::Picture(pic) => self.reader_picture(d, i, r.start, pic, cx),
                vault::Inline::Formula(key) => {
                    let Some(view) = d.figures.view(key) else {
                        continue;
                    };
                    view
                }
                _ => continue,
            };
            if r.start > start {
                flow = flow.child(self.reader_run(d, i, line, start..r.start, cx));
            }
            child += usize::from(r.start > start);
            objects.push((child, r.clone()));
            child += 1;
            flow = flow.child(item);
            start = r.end;
        }
        if start == range.start {
            return self.reader_run(d, i, line, range, cx);
        }
        if start < range.end {
            flow = flow.child(self.reader_run(d, i, line, start..range.end, cx));
        }
        if reading::selection::selectable(line)
            && let Some(reader) = self.id.and_then(|id| self.readers.get(&id))
        {
            flow = self.reader_selection.measured_flow(
                flow,
                &reader.sources,
                i,
                line,
                objects,
                d.accent().opacity(0.32),
            );
        }
        flow.into_any_element()
    }
    pub(super) fn follow_reader_marker(
        &mut self,
        id: EntityId,
        index: usize,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_current(w, cx);
        if let Some(reader) = self.readers.get_mut(&id) {
            Desk::reveal_reading_row(&mut reader.rows, index);
            reader.scroll.remember_folds(&reader.rows);
            reader.scroll.scroll_to_top_of_item(index);
            cx.notify();
        }
    }

    fn reader_run(
        &self,
        d: &Desk,
        i: usize,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let reader = self
            .id
            .and_then(|id| self.readers.get(&id))
            .filter(|_| reading::selection::selectable(line));
        let selected = reader
            .map(|r| {
                self.reader_selection
                    .highlights(&r.sources, i, range.clone())
            })
            .unwrap_or_default();
        let (text, overlay) = d.reader_range_selected(
            line,
            range.clone(),
            self.reader_find.as_ref(),
            selected,
            self.id
                .and_then(|id| self.readers.get(&id))
                .and_then(|r| self.reader_selection.link_at(&r.sources, i, range.start)),
            true,
        );
        let layout = text.layout().clone();
        let origin = line.origin.clone();
        let generation = self.id.and_then(|id| {
            self.readers
                .get(&id)
                .map(|r| (id, Arc::downgrade(&r.sources)))
        });
        let spans = line
            .spans
            .iter()
            .filter(|(r, _)| r.start >= range.start && r.end <= range.end)
            .cloned()
            .collect::<Vec<_>>();
        let bind = |div| {
            if let Some(reader) = reader {
                self.reader_selection.bind(
                    div,
                    &reader.sources,
                    i,
                    range.clone(),
                    layout.clone(),
                    reader.focus.clone(),
                    |p| Some(&mut p.reader_selection),
                    cx,
                )
            } else {
                div
            }
        };
        let label = reader.map_or_else(div, |reader| {
            self.reader_selection
                .measured_label(&reader.sources, i, line, &range, &layout)
        });
        if spans.is_empty() {
            return bind(
                label
                    .id(("reading-text", range.start))
                    .min_w_0()
                    .child(text),
            )
            .into_any_element();
        }
        let hover_layout = layout.clone();
        let hover_page = generation.clone();
        let leave_page = generation.clone();
        let spans = std::rc::Rc::new(spans);
        let links = spans.clone();
        let base = range.start;
        let pointer_layout = layout.clone();
        let pointer_spans = spans.clone();
        let cursor = canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hit, w, _| {
                if hit.is_hovered(w)
                    && let Ok(at) = pointer_layout.index_for_position(w.mouse_position())
                    && pointer_spans.iter().any(|(r, _)| r.contains(&(base + at)))
                {
                    w.set_cursor_style(CursorStyle::PointingHand, &hit);
                }
            },
        )
        .absolute()
        .inset_0();
        bind(
            label
                .min_w_0()
                .relative()
                .when(
                    links
                        .iter()
                        .any(|(_, a)| matches!(a, vault::Inline::Link { .. })),
                    |d| {
                        d.on_mouse_move(cx.listener(move |p, e: &MouseMoveEvent, w, cx| {
                            let Some((id, page)) = &hover_page else {
                                return;
                            };
                            let link = hover_layout
                                .index_for_position(e.position)
                                .ok()
                                .and_then(|at| links.iter().find(|(r, _)| r.contains(&(base + at))))
                                .filter(|(_, action)| matches!(action, vault::Inline::Link { .. }));
                            if p.reader_selection.hover_link(
                                page,
                                i,
                                base,
                                link.map(|(r, _)| r.start),
                            ) {
                                cx.notify();
                            }
                            let Some((_, vault::Inline::Link { from, target })) = link else {
                                return;
                            };
                            let Some(reader) = p.readers.get(id).filter(|r| {
                                p.id == Some(*id) && page.ptr_eq(&Arc::downgrade(&r.sources))
                            }) else {
                                return;
                            };
                            let h = w.window_handle();
                            let _ = p.desk.update(cx, |s, cx| {
                                if let Some(t) = s
                                    .window_tab(h)
                                    .filter(|t| t.e.entity_id() == *id && reader.current_for(t, cx))
                                {
                                    s.reader_link_preview(
                                        t.e.clone(),
                                        Some(h),
                                        page.clone(),
                                        from,
                                        target,
                                        e,
                                        cx,
                                    );
                                }
                            });
                        }))
                    },
                )
                .id(SharedString::from(format!("read-span-{i}-{}", range.start)))
                .on_hover(cx.listener(move |p, over: &bool, _, cx| {
                    if !*over
                        && let Some((_, page)) = &leave_page
                        && p.reader_selection.hover_link(page, i, base, None)
                    {
                        cx.notify();
                    }
                }))
                .child(text)
                .children(overlay)
                .child(cursor),
        )
        .on_click(cx.listener(move |p, event: &ClickEvent, w, cx| {
            if p.id
                .and_then(|id| p.readers.get(&id))
                .is_some_and(|r| p.reader_selection.active(&r.sources))
            {
                cx.stop_propagation();
                return;
            }
            let Ok(at) = layout.index_for_position(event.position()) else {
                return;
            };
            let Some((span, action)) = spans.iter().find(|(r, _)| r.contains(&(at + range.start)))
            else {
                return;
            };
            if let ClickEvent::Mouse(mouse) = event
                && !layout
                    .index_for_position(mouse.down.position)
                    .is_ok_and(|down| span.contains(&(down + range.start)))
            {
                return;
            }
            let Some((id, page)) = &generation else {
                return;
            };
            if p.id != Some(*id)
                || !p
                    .readers
                    .get(id)
                    .is_some_and(|r| page.ptr_eq(&Arc::downgrade(&r.sources)))
            {
                return;
            }
            if matches!(
                action,
                vault::Inline::Link { .. }
                    | vault::Inline::Footnote(_)
                    | vault::Inline::Return(..)
                    | vault::Inline::Tag(_)
            ) {
                cx.stop_propagation();
            }
            match action {
                vault::Inline::Link { from, target } => p.route_from(
                    Cmd::clicked_link(from.clone(), target.clone(), event.modifiers(), false),
                    Some(links::Origin::Reading(*id, page.clone())),
                    None,
                    w,
                    cx,
                ),
                vault::Inline::Footnote(_) | vault::Inline::Return(..) => {
                    if let Some(origin) = &origin
                        && let Some(id) = p.id
                        && let Some(reader) = p.readers.get(&id)
                        && let Some(index) = Desk::footnote_row(&reader.rows, origin, action)
                    {
                        p.follow_reader_marker(id, index, w, cx);
                    }
                }
                vault::Inline::Tag(tag) => {
                    p.search_tag(tag, crate::hotkeys::primary(event.modifiers()), w, cx);
                }
                _ => {}
            }
        }))
        .into_any_element()
    }
}

impl Popout {
    pub(super) fn mcp_window_find(
        &mut self,
        id: EntityId,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let h = w.window_handle();
        if self.id != Some(id)
            || self.blank.active.is_some()
            || self.field_sheet.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.blank.quick.is_some()
            || self.search.input.read(cx).is_composing()
        {
            return Err("Focus the selected note and close dialogs first");
        }
        let reading = self.readers.get(&id);
        let (path, generation, lang) = self
            .desk
            .read_with(cx, |d, cx| {
                if d.mcp_dialog_open()
                    || d.window_slides.contains_key(&h.window_id())
                    || palette::Target::current(d, h) != Some(palette::Target::Editor(id))
                {
                    return Err("Window unavailable");
                }
                let tab = d
                    .window_tab(h)
                    .filter(|t| t.e.entity_id() == id && !t.opening && !t.e.read(cx).is_composing())
                    .ok_or("Note unavailable")?;
                let generation = reading
                    .filter(|r| r.current_for(tab, cx))
                    .map(|r| Arc::as_ptr(&r.sources) as usize);
                Ok((tab.n.path.clone(), generation, d.appearance.language))
            })
            .map_err(|_| "Owner closed")??;
        if reading.is_some() {
            return self.mcp_reading_find(id, &path, generation, lang, name, a, w, cx);
        }
        self.desk
            .update(cx, |d, cx| {
                let tab = d
                    .window_tab(h)
                    .filter(|t| t.e.entity_id() == id)
                    .ok_or("Note unavailable")?;
                d.editor_find(tab, name, a, w, cx)
            })
            .map_err(|_| "Owner closed")?
    }
}
