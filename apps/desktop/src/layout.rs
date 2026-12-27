use super::*;
use vault::{Layout, Layouts};

mod manager;
pub(super) use manager::Manager;
impl Desk {
    pub(super) fn tab(&self, n: Note, w: &mut Window, cx: &mut Context<Self>) -> Tab {
        let e = cx.new(|cx| {
            settings::EditorDisplay::from(&self.workspace).build(w, cx)
                .auto_close(self.workspace.auto_close)
                .selection_pair(self.workspace.auto_surround.then_some(formatting::selection_pair))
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
        let live = live::attach(&e, self.workspace.live, cx);
        Tab {
            footer: None,
            show_footer: self.workspace.document_backlinks,
            popout: None,
            popout_selected: false,
            popout_order: 0,
            popout_pin: None,
            main_position: None,
            opening: false,
            reading: self.preview(),
            outline: Default::default(),
            reading_scroll: Default::default(),
            live,
            counts: None,
            window_selection: None,
            pinned: false,
            n,
            e,
            draft: None,
            picture_paste: Default::default(),
            local_saves: Default::default(),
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
            media_windows: self.capture_media_windows(cx),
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
                    let mirrors = self.snapshot_mirrors(h.window_id(), cx);
                    Some(vault::BlankWindow {
                        window,
                        tabs,
                        mirrors,
                        quick_tabs: self.snapshot_quick_tabs(h.window_id()),
                        search: popout::snapshot_search(*h, cx),
                        panel: self.snapshot_window_panel(h.window_id(), cx),
                    })
                })
                .collect(),
            window_pins: self
                .tabs
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    t.popout?;
                    Some((i, t.popout_pin?))
                })
                .collect(),
            main_positions: self
                .tabs
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    t.popout?;
                    let (saved, before) = t.main_position.as_ref()?;
                    let mut view = saved.clone();
                    let editor = t.e.read(cx);
                    if editor.is_composing() || editor.value().as_ref() != t.n.text {
                        return Some((i, vault::Visit::Path(t.n.path.clone())));
                    }
                    groups::track_ranges(&mut view, before, editor.text());
                    view.path.clone_from(&t.n.path);
                    view.revision.clone_from(&t.n.rev);
                    Some((i, vault::Visit::At(Box::new(view))))
                })
                .collect(),
            mirror_sources: Default::default(),
            group_quick_tabs: [
                (&self.main_links[0], self.empty_tabs.len()),
                (
                    &self.main_links[1],
                    self.split.as_ref().map_or(0, |p| p.state.empty_tabs.len()),
                ),
            ]
            .into_iter()
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, p)| (&p.branch_links, p.state.empty_tabs.len())),
            )
            .enumerate()
            .filter_map(|(i, (row, len))| {
                let saved = Self::snapshot_blank_queries(row, len);
                (!saved.is_empty()).then_some((i, saved))
            })
            .collect(),
            main_mirrors: self.snapshot_main_links(&self.main_links[0], cx),
            secondary_mirrors: self.snapshot_main_links(&self.main_links[1], cx),
            branch_mirrors: self
                .grid
                .branches
                .iter()
                .enumerate()
                .filter_map(|(i, (_, p))| {
                    let links = self.snapshot_main_links(&p.branch_links, cx);
                    (!links.is_empty()).then_some((i, links))
                })
                .collect(),
            main_panel: self.snapshot_main_panel(cx),
            window_quick_tabs: windows
                .iter()
                .filter_map(|(id, (leader, _))| {
                    let quick = self.snapshot_quick_tabs(*id);
                    (!quick.is_empty()).then_some((*leader, quick))
                })
                .collect(),
            window_searches: windows
                .values()
                .filter_map(|(leader, _)| {
                    Some((
                        *leader,
                        popout::snapshot_search(self.tabs[*leader].popout?, cx)?,
                    ))
                })
                .collect(),
            window_panels: windows
                .iter()
                .filter_map(|(id, (leader, _))| {
                    Some((*leader, self.snapshot_window_panel(*id, cx)?))
                })
                .collect(),
            window_mirrors: windows
                .iter()
                .filter_map(|(id, (leader, _))| {
                    let mirrors = self.snapshot_mirrors(*id, cx);
                    (!mirrors.is_empty()).then_some((*leader, mirrors))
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
            linked_windows: self
                .linked_backlinks
                .iter()
                .filter_map(|l| {
                    let anchor = l.anchor?;
                    let tab = self
                        .tabs
                        .iter()
                        .find(|t| t.e.entity_id() == anchor && t.popout.is_some())?;
                    let source = self.tabs.iter().find(|t| t.e.entity_id() == l.note)?;
                    Some((source.n.path.clone(), tab.n.path.clone()))
                })
                .collect(),
            linked_slots: self
                .linked_backlinks
                .iter()
                .filter_map(|l| {
                    let slot = l.slot.filter(|&s| s < self.linked_slot_count())?;
                    self.tabs
                        .iter()
                        .find(|t| t.e.entity_id() == l.note)
                        .map(|t| (t.n.path.clone(), slot))
                })
                .collect(),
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
            footnote_pin: self.panel_path(RightTab::Footnotes),
            outline_pin: self.panel_path(RightTab::Outline),
            property_pin: self.panel_path(RightTab::Properties),
            main_search: self.main_search_snapshot(&query),
            query,
            search_open,
            case_sensitive: self.case_sensitive,
            search_focus,
            collapsed: self.collapsed.clone(),
            back: self.back.clone(),
            ahead: self.ahead.clone(),
        };
        let displayed: std::collections::HashSet<_> = result
            .window_mirrors
            .values()
            .chain(result.blank_windows.iter().map(|w| &w.mirrors))
            .chain([&result.main_mirrors, &result.secondary_mirrors])
            .chain(result.branch_mirrors.values())
            .flat_map(|slots| slots.values().map(vault::Visit::path))
            .collect();
        result.mirror_sources = self
            .linked_sources
            .values()
            .filter(|t| displayed.contains(t.n.path.as_str()))
            .map(|t| (t.n.path.clone(), t.n.rev.clone()))
            .collect();
        for pin in [
            &mut result.link_pin,
            &mut result.outline_pin,
            &mut result.footnote_pin,
            &mut result.property_pin,
        ] {
            if pin.as_ref().is_some_and(|path| {
                !result.mirror_sources.contains_key(path)
                    && !result.tabs.iter().any(|t| t.path == *path)
            }) {
                *pin = None;
            }
        }
        let saved = |path: &str| {
            result
                .tabs
                .iter()
                .find(|t| t.path == path)
                .map(|t| &t.revision)
                .or_else(|| result.mirror_sources.get(path))
        };
        for panel in result.window_panels.values_mut().chain(
            result
                .blank_windows
                .iter_mut()
                .filter_map(|w| w.panel.as_mut()),
        ) {
            if panel.pin.as_ref().is_some_and(|path| saved(path).is_none()) {
                panel.pin = None;
            }
            if panel.outline.as_ref().is_some_and(|o| {
                saved(&o.path) != Some(&o.revision)
                    || panel.pin.as_ref().is_some_and(|p| p != &o.path)
            }) {
                panel.outline = None;
            }
        }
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

    fn layout_ready(&self) -> vault::Result<()> {
        if std::rc::Rc::weak_count(&self.window_openings) != 0 {
            return Err("Открываются окна. Повторите действие после их загрузки.".into());
        }
        Ok(())
    }

    pub(super) fn save_session(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.guard_window_fields(cx) || !self.sync(w, cx) {
            return false;
        }
        if self.v.name().is_none()
            || std::env::var_os("CK_BENCH").is_some()
            || std::env::var_os("CK_TABS").is_some()
        {
            return true;
        }
        if let Err(message) = self.layout_ready() {
            self.status = message;
            cx.notify();
            return false;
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
        self.restore_layout_windows(data, w, cx);
    }

    fn restore_layout_windows(
        &mut self,
        data: Layout,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut tabs = Vec::new();
        let mut missing = 0;
        let mut detached = std::collections::BTreeMap::new();
        let mut active = 0;
        let restore_search = self.workspace.search_enabled && data.shows_search();
        for (i, view) in data.tabs.iter().enumerate() {
            let leader = view.window_tab.unwrap_or(i);
            let order = view.window_order.unwrap_or(i);
            let Ok(n) = self.v.read(&view.path) else {
                // Missing editors still occupy an original position, needed to
                // remap the pathless slots around the remaining notes.
                if view.detached {
                    detached
                        .entry(leader)
                        .or_insert_with(Vec::new)
                        .push((order, i, None));
                }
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
                t.popout_pin = data.window_pins.get(&i).copied();
                if let Some(position) = data.main_positions.get(&i) {
                    let saved = match position {
                        vault::Visit::At(v) if v.path == t.n.path && v.revision == t.n.rev => {
                            (**v).clone()
                        }
                        _ => t.capture(&t.e, cx),
                    };
                    t.main_position = Some((saved, t.e.read(cx).text().clone()));
                }
                t.popout_order = order;
                detached
                    .entry(leader)
                    .or_default()
                    .push((order, i, Some(t.e.entity_id())));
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
        self.main_links = Default::default();
        self.linked_sources.clear();
        for path in data.mirror_sources.keys() {
            if self.tabs.iter().any(|t| t.n.path == *path) {
                continue;
            }
            if let Ok(note) = self.v.read(path) {
                let t = self.tab(note, w, cx);
                self.linked_sources.insert(t.e.entity_id(), t);
            } else {
                missing += 1;
            }
        }
        self.window_slides.clear();
        self.slides = None;
        self.window_blanks.clear();
        self.clear_file_windows(cx);
        self.popouts.clear();
        self.window_epoch = Arc::new(());
        self.sync_scroll = Default::default();
        self.window_openings = Default::default();
        self.active = active;
        let mut catalog = std::mem::take(&mut self.sidebar.catalog);
        catalog.reset_view();
        self.sidebar = Default::default();
        self.sidebar.catalog = catalog;
        self.footnote_list.take();
        self.sidebar.saved = data.main_panel;
        self.linked_backlinks.clear();
        self.window_mentions.clear();
        if self.workspace.backlinks {
            for path in &data.linked_backlinks {
                if let Some(t) = self.tabs.iter().find(|t| t.n.path == *path) {
                    self.show_linked(t.e.entity_id(), w, cx);
                    if let Some(l) = self.linked_backlinks.last_mut() {
                        l.slot = data.linked_slots.get(path).copied();
                        l.anchor = data.linked_windows.get(path).and_then(|a| {
                            self.tabs
                                .iter()
                                .find(|t| &t.n.path == a)
                                .map(|t| t.e.entity_id())
                        });
                    }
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
        self.canvas_cache = Default::default();
        self.file_slots.clear();
        self.pdf.leave();
        self.pdf.tabs.clear();
        self.trash = None;
        self.drafts = None;
        self.move_log = None;
        self.task_trail = Default::default();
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
        self.restore_main_search(&data.query, data.main_search);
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
        } else {
            self.status = "Нет открытых заметок".into();
            self.focus_document(w, cx)
        }
        let restored = |path: Option<&String>| {
            self.tabs
                .iter()
                .chain(self.linked_sources.values())
                .find(|t| Some(&t.n.path) == path)
                .map(|t| t.e.entity_id())
        };
        self.sidebar.pin = restored(data.link_pin.as_ref());
        self.sidebar.footnote_pin = restored(data.footnote_pin.as_ref());
        self.sidebar.outline_pin = restored(data.outline_pin.as_ref());
        self.sidebar.property_pin = restored(data.property_pin.as_ref());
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
        let mut queries = data.group_quick_tabs;
        let mut restore_queries = |i: usize, row: &mut tabs::WindowRow, len: usize| {
            row.quick_tabs = queries
                .remove(&i)
                .unwrap_or_default()
                .into_iter()
                .filter(|(slot, _)| *slot < len && !row.links.contains_key(slot))
                .map(|(slot, q)| (slot, std::rc::Rc::new(std::cell::RefCell::new(q))))
                .collect();
        };
        self.main_links[0].links = self.restore_mirrors(data.main_mirrors, self.empty_tabs.len());
        self.main_links[1].links = self.restore_mirrors(
            data.secondary_mirrors,
            data.split.as_ref().map_or(0, |s| s.empty_tabs.len()),
        );
        restore_queries(0, &mut self.main_links[0], self.empty_tabs.len());
        restore_queries(
            1,
            &mut self.main_links[1],
            data.split.as_ref().map_or(0, |s| s.empty_tabs.len()),
        );
        if let Some(mut split) = data.split {
            split
                .file_slots
                .retain(|(p, _)| self.file_items().iter().any(|(path, _)| path == p));
            self.restore_split(split, w, cx);
            if let Some(grid) = data.grid {
                self.restore_grid(grid, w, cx);
                for (i, (_, pane)) in self.grid.branches.iter_mut().enumerate() {
                    restore_queries(i + 2, &mut pane.branch_links, pane.state.empty_tabs.len());
                }
                for (i, slots) in data.branch_mirrors {
                    if let Some((_, pane)) = self.grid.branches.get(i) {
                        let links = self.restore_mirrors(slots, pane.state.empty_tabs.len());
                        self.grid.branches[i].1.branch_links.links = links;
                    }
                }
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
                popout::WindowLayout {
                    quick_tabs: blank.quick_tabs,
                    search: blank.search,
                    panel: blank.panel,
                    blanks: blank.tabs,
                    mirrors: blank.mirrors,
                    ..Default::default()
                },
                w,
                cx,
            );
        }
        for (leader, mut members) in detached {
            members.sort_by_key(|&(order, _, _)| order);
            let mut slots = data.window_slots.get(&leader).cloned().unwrap_or_default();
            let mut blanks = data.window_blanks.get(&leader).cloned().unwrap_or_default();
            let mirrors = data
                .window_mirrors
                .get(&leader)
                .cloned()
                .unwrap_or_default();
            let selected = members
                .iter()
                .position(|&(_, i, _)| i == leader)
                .unwrap_or(0);
            let (mut ids, selected) =
                slots.compact_window(members.into_iter().map(|(_, _, editor)| editor), selected);
            if ids.is_empty() {
                if blanks.is_empty() {
                    continue;
                }
                if !blanks.contains(&true) {
                    let first = mirrors
                        .iter()
                        .find_map(|(&slot, visit)| {
                            self.tabs
                                .iter()
                                .chain(self.linked_sources.values())
                                .any(|t| t.n.path == visit.path())
                                .then_some(slot)
                        })
                        .unwrap_or(0);
                    blanks[first] = true;
                }
            } else {
                // Creation focuses the first ID; popout_order controls the strip.
                ids.swap(0, selected.unwrap_or(0));
            }
            self.detach_group(
                ids,
                data.tabs[leader].window.as_ref(),
                popout::WindowLayout {
                    blanks,
                    slots,
                    mirrors,
                    require_link: false,
                    panel: data.window_panels.get(&leader).cloned(),
                    quick_tabs: data
                        .window_quick_tabs
                        .get(&leader)
                        .cloned()
                        .unwrap_or_default(),
                    search: data.window_searches.get(&leader).cloned(),
                },
                w,
                cx,
            );
        }
        for (path, state) in data.media_windows {
            if let Some(kind @ (vault::LocalMedia::Picture | vault::LocalMedia::Audio)) =
                self.v.local_media(&path)
            {
                self.open_media_window(path, kind, Some(&state), w, cx);
            } else {
                missing += 1;
            }
        }
        for (path, pos) in data.file_windows {
            if self.file_items().iter().any(|(p, _)| *p == path) {
                self.detach_file(path, Some(&pos), w, cx);
            }
        }
        if missing > 0 {
            self.status =
                format!("Недоступных вкладок и окон · {missing}. Проверьте файлы и черновики")
        }
        cx.notify();
        missing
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
    pub(super) fn panel_widths(&self, w: &Window) -> [Pixels; 2] {
        let available = (f32::from(w.viewport_size().width) - 380.).max(160.);
        let requested = self.widths.map(f32::from);
        if !self.left || !self.sidebar_visible() {
            return requested.map(|width| px(width.min(available)));
        }
        // Keep a narrow sidebar at its requested width and let the other use the spare room.
        let half = (available / 2.).max(160.);
        std::array::from_fn(|i| {
            let spare = (half - requested[1 - i]).max(0.);
            px(requested[i].min(half + spare))
        })
    }

    pub(super) fn divider(&self, i: usize, cx: &Context<Self>) -> impl IntoElement {
        let accent = self.accent();
        div()
            .id(("divider", i))
            .w(px(5.))
            .h_full()
            .flex_none()
            .bg(self.panel())
            .border_r_1()
            .border_color(self.chrome_line())
            .cursor(CursorStyle::ResizeColumn)
            .hover(move |d| d.bg(accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if e.click_count == 2 {
                        s.resize = None;
                        s.widths[i] = vault::Layout::default().widths[i];
                    } else {
                        let width = f32::from(s.panel_widths(w)[i]).round() as u16;
                        s.resize = Some((i, e.position.x, width));
                    }
                    cx.stop_propagation();
                    cx.notify()
                }),
            )
    }
}
