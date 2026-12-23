use super::*;
use vault::{Layout, Layouts};

pub(super) struct Manager {
    pub name: Entity<InputState>,
    confirm: Option<String>,
    message: String,
    search_focus: bool,
}
impl Desk {
    pub(super) fn tab(&self, n: Note, w: &mut Window, cx: &mut Context<Self>) -> Tab {
        let e = cx.new(|cx| {
            EditorState::new(w, cx)
                .language("markdown")
                .line_number(self.workspace.numbers)
                .tab_size(settings::tab_size(&self.workspace))
                .soft_wrap(self.workspace.wrap)
                .searchable(true)
                .default_value(n.text.clone())
        });
        // New Live Preview views start at the body. restore_view subsequently
        // replaces this default with the saved selection, including inside YAML.
        if self.workspace.live
            && let Some((at, _)) = vault::live_properties(&n.text)
        {
            e.update(cx, |state, cx| state.set_selected_range(at..at, cx));
        }
        words::observe(&e, cx);
        let live = live::attach(&e, cx);
        Tab {
            footer: None,
            show_footer: self.workspace.document_backlinks,
            popout: None,
            popout_selected: false,
            popout_order: 0,
            opening: false,
            reading: self.preview(),
            outline: Default::default(),
            reading_scroll: Default::default(),
            live,
            counts: None,
            pinned: false,
            n,
            e,
            draft: None,
            conflict: None,
        }
    }

    fn snapshot(&mut self, w: &Window, cx: &mut App) -> Layout {
        let mut windows = std::collections::HashMap::new();
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(h) = t.popout {
                let entry = windows.entry(h.window_id()).or_insert_with(|| {
                    (
                        i,
                        h.update(cx, |_, other, cx| placement::capture(other, cx))
                            .ok()
                            .flatten(),
                    )
                });
                if t.popout_selected {
                    entry.0 = i;
                }
            }
        }
        let mut ranks = std::collections::HashMap::new();
        for (leader, _) in windows.values() {
            let h = self.tabs[*leader].popout.unwrap();
            for (rank, t) in self.window_tabs(h).into_iter().enumerate() {
                ranks.insert(t.e.entity_id(), rank);
            }
        }
        let tabs = self
            .tabs
            .iter_mut()
            .map(|t| {
                let mut view = t.capture(&t.e, cx);
                t.outline.sync_filter(cx);
                view.outline = t.outline.snapshot(&t.n);
                view.detached = t.popout.is_some();
                if let Some(h) = t.popout {
                    let (i, placement) = &windows[&h.window_id()];
                    view.window_tab = Some(*i);
                    view.window_order = Some(ranks[&t.e.entity_id()]);
                    view.window = placement.clone();
                }
                view
            })
            .collect();
        let search_focus = self.workspace.search_enabled
            && self.left
            && !self.bookmarks
            && self.manager.as_ref().map_or_else(
                || self.q.read(cx).focus_handle(cx).is_focused(w),
                |m| m.search_focus,
            );
        let mut query = self.q.read(cx).value().to_string();
        let open = self.search_open || search_focus || !query.is_empty();
        if !open && let Some(parked) = &self.parked_query {
            query.clone_from(parked);
        }
        let search_open = (open != (search_focus || !query.is_empty())).then_some(open);
        let mut result = Layout {
            grid: self.capture_grid(cx),
            file_windows: Default::default(),
            window: placement::capture(w, cx),
            stacked: self.stacked,
            split: self.capture_split(cx),
            blank_windows: self
                .popouts
                .iter()
                .filter_map(|h| {
                    if windows.contains_key(&h.window_id()) {
                        return None;
                    }
                    let mut tabs = self
                        .window_blanks
                        .get(&h.window_id())
                        .filter(|v| !v.is_empty())?
                        .clone();
                    if !tabs.contains(&true) {
                        tabs[0] = true;
                    }
                    let window = h
                        .update(cx, |_, other, cx| placement::capture(other, cx))
                        .ok()?;
                    Some(vault::BlankWindow { window, tabs })
                })
                .collect(),
            window_slots: windows
                .iter()
                .filter_map(|(id, (leader, _))| {
                    let mut slots = self.window_rows.get(id)?.slots.clone();
                    slots.retain_notes(
                        self.tabs
                            .iter()
                            .filter(|t| t.popout.is_some_and(|h| h.window_id() == *id))
                            .count(),
                    );
                    (slots != vault::EmptySlots::default()).then_some((*leader, slots))
                })
                .collect(),
            window_blanks: windows
                .iter()
                .filter_map(|(id, (leader, _))| {
                    self.window_blanks
                        .get(id)
                        .filter(|v| !v.is_empty())
                        .map(|tabs| (*leader, tabs.clone()))
                })
                .collect(),
            file_slots: self.saved_file_slots(),
            boards: self.board_states(),
            pdfs: self.pdf.states(),
            bases: self.base_states(),
            graph: self
                .graph
                .as_ref()
                .or(self.graph_tab.as_ref())
                .map(|g| g.state(self.graph.is_some(), cx)),
            tabs,
            empty_tabs: self.empty_tabs.clone(),
            empty_slots: {
                let mut slots = self.empty_slots.clone();
                slots.retain_notes(self.group_tabs().len());
                slots
            },
            active: self.active,
            reading: self.preview(),
            left: self.left,
            right: self.right,
            widths: self.widths,
            bookmarks: self.bookmarks,
            history: self.history.is_some(),
            backlinks: self.backlinks.is_some(),
            right_tab: Some(self.right_tab()),
            link_pin: self.pinned_path(),
            linked_backlinks: self
                .linked_backlinks
                .iter()
                .filter_map(|l| {
                    self.tabs
                        .iter()
                        .find(|t| t.e.entity_id() == l.note)
                        .map(|t| t.n.path.clone())
                })
                .collect(),
            outline_pin: self.panel_path(RightTab::Outline),
            property_pin: self.panel_path(RightTab::Properties),
            query,
            search_open,
            case_sensitive: self.case_sensitive,
            search_focus,
            collapsed: self.collapsed.clone(),
            back: self.back.clone(),
            ahead: self.ahead.clone(),
        };
        self.capture_file_windows(&mut result, cx);
        result
    }

    pub(super) fn commit_layouts(&mut self, next: Layouts) -> vault::Result<()> {
        if next != self.layouts {
            self.v.save_layouts(&self.layouts, &next)?;
            self.layouts = next;
        }
        Ok(())
    }

    pub(super) fn save_session(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.sync(w, cx) {
            return false;
        }
        if self.v.name().is_none()
            || std::env::var_os("CK_BENCH").is_some()
            || std::env::var_os("CK_TABS").is_some()
        {
            return true;
        }
        let mut next = self.layouts.clone();
        next.recent.clone_from(&self.recent_documents);
        next.last = Some(self.snapshot(w, cx));
        if let Err(e) = self.commit_layouts(next) {
            self.layout_error = Some(e);
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn startup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let layouts = if self.v.name().is_some() {
            self.v.layouts()
        } else {
            Ok(Layouts::default())
        };
        self.startup_with(layouts, w, cx)
    }
    pub(super) fn startup_with(
        &mut self,
        layouts: vault::Result<Layouts>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.v.name().is_none() {
            self.focus_document(w, cx);
            return;
        }
        self.layout_error = None;
        self.layouts = layouts.unwrap_or_else(|e| {
            self.layout_error = Some(e);
            Layouts::default()
        });
        if let Some(data) = self.layouts.last.clone()
            && std::env::var_os("CK_BENCH").is_none()
            && std::env::var_os("CK_TABS").is_none()
        {
            self.apply_layout(data, w, cx);
            // Restoring visible tabs is not a new visit after clearing history.
            self.recent_documents.clone_from(&self.layouts.recent);
        } else {
            self.recent_documents.clone_from(&self.layouts.recent);
            self.stacked = false;
            self.left = true;
            self.right = true;
            self.widths = Layout::default().widths;

            self.case_sensitive = false;
            self.bookmarks = !self.workspace.files_enabled
                && !self.workspace.search_enabled
                && self.workspace.bookmarks_enabled;
            self.collapsed.clear();
            self.term.clear();
            self.q.update(cx, |q, cx| q.set_value("", w, cx));
            let start = self.v.startup_document(&self.workspace).map(str::to_owned);
            self.refresh_at(self.v.clone(), start.clone(), cx);
            if let Some(p) = start {
                self.action(Cmd::Open(p), w, cx)
            } else {
                self.focus_document(w, cx)
            }
        }
        self.pending_move();
    }

    pub(super) fn apply_layout(&mut self, data: Layout, w: &mut Window, cx: &mut Context<Self>) {
        let mut tabs = Vec::new();
        let mut missing = 0;
        let mut detached = std::collections::BTreeMap::new();
        let mut active = 0;
        let restore_search = self.workspace.search_enabled && data.shows_search();
        for (i, view) in data.tabs.iter().enumerate() {
            let Ok(n) = self.v.read(&view.path) else {
                missing += 1;
                continue;
            };
            let mut t = self.tab(n, w, cx);
            t.pinned = view.pinned;
            t.reading = data.reading;
            t.restore_view(view, cx);
            if view.revision == t.n.rev
                && let Some(state) = &view.outline
            {
                t.outline.restore_layout(&t.n, state);
            }
            if view.detached {
                t.popout_order = view.window_order.unwrap_or(i);
                let key = view.window_tab.unwrap_or(i);
                let ids = detached.entry(key).or_insert_with(Vec::new);
                if key == i {
                    ids.insert(0, t.e.entity_id());
                } else {
                    ids.push(t.e.entity_id());
                }
            }
            if i <= data.active {
                active = tabs.len()
            }
            tabs.push(t)
        }
        self.split = None;
        self.grid = Default::default();
        self.empty_tabs.clear();
        self.empty_slots = Default::default();
        self.stacked = data.stacked;
        self.tabs = tabs;
        self.window_rows.clear();
        self.window_blanks.clear();
        self.clear_file_windows(cx);
        self.popouts.clear();
        self.window_epoch = Arc::new(());
        self.active = active;
        self.sidebar = Default::default();
        self.linked_backlinks.clear();
        if self.workspace.backlinks {
            for path in &data.linked_backlinks {
                if let Some(t) = self.tabs.iter().find(|t| t.n.path == *path) {
                    self.show_linked(t.e.entity_id(), w, cx);
                }
            }
        }
        self.tags = None;
        self.outline_panel = None;
        self.footnote_panel = false;
        self.backlinks = None;
        self.history = None;
        self.leave_graph();
        self.graph_tab = None;
        self.base = None;
        self.bases.clear();
        self.web.leave();
        self.board = None;
        self.boards.clear();
        self.file_slots.clear();
        self.pdf.leave();
        self.pdf.tabs.clear();
        self.trash = None;
        self.drafts = None;
        self.move_log = None;
        self.undo_task = None;
        self.redo_task = None;
        self.page.clear();
        self.embeds = Default::default();
        self.back = data
            .back
            .into_iter()
            .filter(|p| self.v.contains_note(p.path()))
            .collect();
        self.ahead = data
            .ahead
            .into_iter()
            .filter(|p| self.v.contains_note(p.path()))
            .collect();
        self.widths = data.widths;
        self.left = data.left;
        self.right = data.right;
        self.bookmarks = (data.bookmarks
            || (!self.workspace.files_enabled && !self.workspace.search_enabled))
            && self.workspace.bookmarks_enabled;
        self.collapsed = data.collapsed;
        self.case_sensitive = data.case_sensitive;
        self.search_open = restore_search;
        self.parked_query = None;
        if restore_search {
            self.term = data.query;
        } else {
            self.term.clear();
            if !data.query.is_empty() {
                self.parked_query = Some(data.query);
            }
        }
        self.offset = 0;
        self.q
            .update(cx, |q, cx| q.set_value(self.term.clone(), w, cx));
        self.refresh(cx);

        if let Some(t) = self.tabs.get(active) {
            self.open(t.n.path.clone(), w, cx);
            let restored = |path: Option<&String>| {
                self.tabs
                    .iter()
                    .find(|t| Some(&t.n.path) == path)
                    .map(|t| t.e.entity_id())
            };
            self.sidebar.pin = restored(data.link_pin.as_ref());
            self.sidebar.outline_pin = restored(data.outline_pin.as_ref());
            self.sidebar.property_pin = restored(data.property_pin.as_ref());
        } else {
            self.status = "Нет открытых заметок".into();
            self.focus_document(w, cx)
        }
        let kind = data.right_tab.unwrap_or(if data.history {
            RightTab::History
        } else if data.backlinks {
            RightTab::Backlinks
        } else {
            RightTab::Properties
        });
        let command = sidebar::command(kind);
        if self.right_tab() != kind && self.enabled(&command) {
            self.action(command, w, cx);
            self.focus_document(w, cx);
        }
        self.right = data.right;
        if self.workspace.graph
            && let Some(graph) = data.graph
        {
            if graph
                .options
                .local
                .as_ref()
                .is_some_and(|p| !self.v.contains_note(p))
            {
                missing += 1;
            } else {
                self.restore_graph(graph, w, cx)
            }
        }
        if self.workspace.canvas {
            let mut selected = None;
            for mut state in data.boards {
                if !self.v.is_board(&state.path) {
                    missing += 1;
                    continue;
                }
                if state.active {
                    selected = Some(state.path.clone());
                    state.active = false
                }
                self.boards.push(state);
            }
            if let Some(path) = selected {
                self.show_board(path, w, cx);
            }
        }
        if self.workspace.bases {
            let mut selected = None;
            for mut state in data.bases {
                if !self.v.is_base(&state.path) {
                    missing += 1;
                    continue;
                }
                if state.active {
                    selected = Some(state.path.clone());
                    state.active = false;
                }
                self.bases.push(state)
            }
            if let Some(path) = selected {
                self.show_base(path, None, w, cx);
            }
        }
        let mut active_pdf = None;
        for mut tab in data.pdfs {
            if self.v.local_media(&tab.path) != Some(vault::LocalMedia::Pdf)
                || self.v.pdf_stamp(&tab.path).is_none()
            {
                missing += 1;
                continue;
            }
            if tab.active {
                active_pdf = Some(tab.path.clone());
                tab.active = false;
            }
            self.pdf.tabs.push(tab)
        }
        if let Some(path) = active_pdf {
            self.select_pdf(path, w, cx)
        }
        self.file_slots = data.file_slots;
        self.empty_tabs.splice(..0, data.empty_tabs);
        self.empty_slots = data.empty_slots;
        if let Some(mut split) = data.split {
            split
                .file_slots
                .retain(|(p, _)| self.file_items().iter().any(|(path, _)| path == p));
            self.restore_split(split, w, cx);
            if let Some(grid) = data.grid {
                self.restore_grid(grid, w, cx);
            }
            if self
                .split
                .as_ref()
                .is_some_and(|p| p.state.current.is_empty())
                && !self.special_view()
                && self.graph.is_none()
            {
                self.settle_groups(w, cx);
            }
        }
        self.empty_slots.retain_notes(self.group_tabs().len());
        if let Some(i) = self.empty_index() {
            self.show_empty(Some(i), w, cx);
        }
        if restore_search && data.search_focus && self.left && !self.bookmarks {
            self.q.update(cx, |q, cx| q.focus(w, cx))
        }
        for blank in data.blank_windows {
            self.detach_group(
                vec![],
                blank.window.as_ref(),
                (blank.tabs, Default::default()),
                w,
                cx,
            );
        }
        for (i, ids) in detached {
            self.detach_group(
                ids,
                data.tabs[i].window.as_ref(),
                (
                    data.window_blanks.get(&i).cloned().unwrap_or_default(),
                    data.window_slots.get(&i).cloned().unwrap_or_default(),
                ),
                w,
                cx,
            );
        }
        for (path, pos) in data.file_windows {
            if self.file_items().iter().any(|(p, _)| *p == path) {
                self.detach_file(path, Some(&pos), w, cx);
            }
        }
        if missing > 0 {
            self.status = format!("Недоступных вкладок · {missing}. Проверьте файлы и черновики")
        }
        cx.notify()
    }
    // A branch can occlude its ancestors, so track captured motion at the
    // window level. The listener lives only for this paint.
    pub(super) fn divider_events(&self, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let up = owner.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase.bubble() || !e.dragging() {
                        return;
                    }
                    let _ = owner.update(cx, |s, cx| {
                        if s.drag_group_divider(e.position) {
                            cx.notify();
                            cx.stop_propagation();
                        }
                    });
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() || e.button != MouseButton::Left {
                        return;
                    }
                    let _ = up.update(cx, |s, cx| {
                        if s.drag_group_divider(e.position) {
                            s.end_resize();
                            cx.notify();
                            cx.stop_propagation();
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0()
    }
    pub(super) fn drag_group_divider(&mut self, position: Point<Pixels>) -> bool {
        if let Some(p) = self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
            .find(|p| p.resizing.is_some())
        {
            p.drag(position);
            return true;
        }
        false
    }
    pub(super) fn end_resize(&mut self) {
        self.resize = None;
        for p in self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
        {
            p.resizing = None;
        }
    }
    pub(super) fn divider(&self, i: usize, cx: &Context<Self>) -> impl IntoElement {
        let accent = self.accent();
        div()
            .id(("divider", i))
            .w(px(5.))
            .h_full()
            .flex_none()
            .bg(self.panel())
            .cursor(CursorStyle::ResizeColumn)
            .hover(move |d| d.bg(accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.resize = Some((i, e.position.x, s.widths[i]));
                    cx.stop_propagation();
                    cx.notify()
                }),
            )
    }

    pub(super) fn show_manager(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.v.name().is_none() {
            self.status = "Сначала откройте папку".into();
            return;
        }
        let name = cx.new(|cx| InputState::new(w, cx).placeholder("Название новой раскладки"));
        self.manager = Some(Manager {
            name: name.clone(),
            confirm: None,
            message: String::new(),
            search_focus: self.q.read(cx).focus_handle(cx).is_focused(w),
        });
        name.update(cx, |q, cx| q.focus(w, cx));
        cx.notify()
    }
    pub(super) fn manage(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.manager.as_mut() else {
            return;
        };
        let mut next = self.layouts.clone();
        let result = match cmd {
            Cmd::DismissLayouts => {
                let search = m.search_focus;
                self.manager = None;
                if search && self.workspace.search_enabled {
                    self.q.update(cx, |q, cx| q.focus(w, cx))
                } else {
                    self.focus_document(w, cx)
                }
                cx.notify();
                return;
            }
            Cmd::LoadLayout(name) => {
                if let Some(data) = next.named.remove(&name) {
                    self.manager = None;
                    if self.sync(w, cx) {
                        self.apply_layout(data, w, cx)
                    } else {
                        self.focus_document(w, cx)
                    }
                }
                cx.notify();
                return;
            }
            Cmd::RemoveLayout(name) => {
                if m.confirm.as_ref() != Some(&name) {
                    m.confirm = Some(name);
                    m.message =
                        "Повторите нажатие, чтобы удалить раскладку. Заметки сохранятся.".into();
                    cx.notify();
                    return;
                }
                next.named.remove(&name);
                self.commit_layouts(next)
            }
            Cmd::SaveLayout => {
                let name = m.name.read(cx).value().trim().to_owned();
                match next.named.entry(name) {
                    std::collections::btree_map::Entry::Occupied(_) => {
                        Err("Название уже занято".into())
                    }
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        if !self.sync(w, cx) {
                            Err("Сначала разрешите конфликт сохранения заметки".into())
                        } else {
                            slot.insert(self.snapshot(w, cx));
                            self.commit_layouts(next)
                        }
                    }
                }
            }
            _ => return,
        };
        let m = self.manager.as_mut().unwrap();
        m.confirm = None;
        m.message = match result {
            Ok(()) => {
                m.name.update(cx, |q, cx| q.set_value("", w, cx));
                "Список обновлён".into()
            }
            Err(e) => e,
        };
        cx.notify()
    }
    pub(super) fn manager_view(&self, m: &Manager, cx: &Context<Self>) -> impl IntoElement {
        let mut rows = div().id("layout-list").max_h(px(280.)).overflow_y_scroll();
        for (i, (name, data)) in self.layouts.named.iter().enumerate() {
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .child(div().min_w_0().flex_1().truncate().child(name.clone()))
                    .child(format!("{} вклад.", data.tabs.len()))
                    .child(self.btn(
                        95000 + i * 2,
                        "Открыть".into(),
                        Cmd::LoadLayout(name.clone()),
                        cx,
                    ))
                    .child(
                        self.btn(
                            95001 + i * 2,
                            if m.confirm.as_ref() == Some(name) {
                                "Подтвердить"
                            } else {
                                "Удалить"
                            }
                            .into(),
                            Cmd::RemoveLayout(name.clone()),
                            cx,
                        ),
                    ),
            )
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(65.))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x08071066))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            s.manage(Cmd::DismissLayouts, w, cx)
                        }),
                    ),
            )
            .child(
                div()
                    .id("layout-manager")
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w(px(600.))
                    .max_w(relative(0.94))
                    .max_h_full()
                    .bg(self.panel())
                    .border_1()
                    .border_color(self.selected())
                    .shadow_lg()
                    .rounded_lg()
                    .p_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().flex_1().text_lg().child("Рабочие пространства"))
                            .child(self.btn(94000, "Закрыть".into(), Cmd::DismissLayouts, cx)),
                    )
                    .child("Сохраните вкладки, панели и поиск для этой папки.")
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&m.name)))
                            .child(self.btn(94001, "Сохранить".into(), Cmd::SaveLayout, cx)),
                    )
                    .child(div().text_color(self.accent()).child(m.message.clone()))
                    .child(rows),
            )
    }
}
