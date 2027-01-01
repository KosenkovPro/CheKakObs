use super::*;
use vault::{Layout, Layouts};

mod manager;
pub(crate) mod reading_search;
pub(super) use manager::{Manager, PlaybackReview};

// Keep the original data.tabs indices for independent window leaders, graph
// owners and search snapshots. Only compact ranks local to each main group.
fn compact_missing_notes(data: &mut Layout, tabs: &[Tab]) -> Option<usize> {
    if !data.empty_tabs.is_empty()
        && !(data.boards.is_empty() && data.bases.is_empty() && data.pdfs.is_empty())
    {
        data.file_slots = manager::main_file_ranks(data);
    }
    let opened: std::collections::HashMap<_, _> = tabs
        .iter()
        .enumerate()
        .map(|(i, tab)| (tab.n.path.as_str(), i))
        .collect();
    let current: Vec<_> = match &data.split {
        Some(split) => split.current.iter().map(String::as_str).collect(),
        None => data.tabs.iter().map(|view| view.path.as_str()).collect(),
    };
    let selected = data
        .tabs
        .get(data.active)
        .and_then(|v| current.iter().position(|&path| path == v.path))
        .unwrap_or(0);
    let present: Vec<_> = current
        .iter()
        .map(|path| opened.contains_key(path))
        .collect();
    let focus = data
        .empty_slots
        .compact_group(&present, &mut data.file_slots, selected)
        .and_then(|i| opened.get(current[i]).copied());
    for pane in data.split.iter_mut().chain(
        data.grid
            .iter_mut()
            .flat_map(|grid| grid.branches.iter_mut().map(|(_, pane)| pane)),
    ) {
        let selected = pane
            .other
            .iter()
            .position(|v| v.path == pane.selected)
            .unwrap_or(0);
        let present: Vec<_> = pane
            .other
            .iter()
            .map(|v| opened.contains_key(v.path.as_str()))
            .collect();
        if let Some(i) = pane
            .empty_slots
            .compact_group(&present, &mut pane.file_slots, selected)
        {
            pane.selected.clone_from(&pane.other[i].path);
        }
        pane.other.retain(|v| opened.contains_key(v.path.as_str()));
    }
    focus
}

impl Desk {
    pub(super) fn tab(&self, n: Note, w: &mut Window, cx: &mut Context<Self>) -> Tab {
        let e = cx.new(|cx| {
            settings::EditorDisplay::from(&self.workspace)
                .build(w, cx)
                .auto_close(self.workspace.auto_close)
                .markdown_pairing(self.workspace.pair_markdown(), formatting::markdown_body)
                .selection_pair(formatting::surround_policy(&self.workspace))
                .default_value(n.text.clone())
        });
        // New Live Preview views start at the body. restore_view subsequently
        // replaces this default with the saved selection, including inside YAML.
        if self.workspace.live
            && let Some(at) = (match self.workspace.live_property_display() {
                vault::PropertyDisplay::Visible => {
                    vault::live_properties(&n.text).map(|(at, _)| at)
                }
                vault::PropertyDisplay::Hidden => vault::live_yaml_end(&n.text),
                vault::PropertyDisplay::Source => None,
            })
        {
            e.update(cx, |state, cx| state.set_selected_range(at..at, cx));
        }
        words::observe(&e, cx);
        vim::State::observe(&e, cx);
        let live = live::attach(&e, self.workspace.live, cx);
        Tab {
            live_override: None,
            footer: None,
            show_footer: self.workspace.document_backlinks,
            saved_footer: None,
            popout: None,
            popout_selected: false,
            popout_order: 0,
            popout_pin: None,
            main_position: None,
            opening: false,
            reading: self.workspace.default_view.reading(self.preview()),
            open_window_reader: Default::default(),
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
            html_paste: Default::default(),
            vim: Default::default(),
            local_saves: Default::default(),
            save_cache: Default::default(),
            conflict: None,
        }
    }

    pub(crate) fn cli_tabs(
        &mut self,
        w: &Window,
        cx: &mut App,
    ) -> crate::workspace_snapshot::Reply {
        use crate::workspace_snapshot::{Reply, tabs};
        if self.layout_ready().is_err() {
            return Reply::Unavailable;
        }
        let layout = self.capture_layout(w, cx, Some(&mut PlaybackReview::default()));
        Reply::Tabs {
            area: format!("group-{}", layout.active_group()),
            rows: tabs(&layout),
        }
    }

    fn snapshot(&mut self, w: &Window, cx: &mut App) -> Layout {
        self.capture_layout(w, cx, None)
    }

    fn capture_layout(
        &mut self,
        w: &Window,
        cx: &mut App,
        review: Option<&mut PlaybackReview>,
    ) -> Layout {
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
                    view.detached_reading = popout::snapshot_reader(h, t, cx);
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
        let mut sidebar_positions = std::collections::BTreeMap::new();
        let mut capture_headers = |owner, host| {
            let positions = self.panel_headers.snapshot(host);
            if !positions.is_empty() {
                sidebar_positions.insert(owner, positions);
            }
        };
        capture_headers(0, None);
        let mut window_strips = std::collections::BTreeMap::new();
        let mut window_navigation = std::collections::BTreeMap::new();
        let mut graph_slots = std::collections::BTreeMap::new();
        for (window, (leader, _)) in &windows {
            capture_headers(*leader + 1, Some(*window));
            if let Some(h) = self.tabs[*leader].popout
                && let Some(history) = popout::snapshot_navigation(h, self, cx)
            {
                window_navigation.insert(*leader, history);
            }
            if let Some(row) = self.window_rows.get(window) {
                graph_slots.insert(row.graph_editor_id, leader + 1);
                if row.stacked
                    && let Some(pos) = row.stack_anchor.get()
                {
                    window_strips.insert(*leader, pos);
                } else if !row.stacked
                    && let Some(h) = self.tabs[*leader].popout
                    && let Some(pos) = popout::capture_strip(h, cx)
                {
                    window_strips.insert(*leader, pos);
                }
            }
        }
        let mut blank_slot = self.tabs.len();
        let mut result = Layout {
            grid: self.capture_grid(cx),
            group_strips: Default::default(),
            window_strips: Default::default(),
            window_navigation: Default::default(),
            sidebar_positions: Default::default(),
            group_reading_searches: Default::default(),
            window_reading_searches: Default::default(),
            file_windows: Default::default(),
            canvas_window_groups: Default::default(),
            extra_file_windows: Default::default(),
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
                    blank_slot += 1;
                    capture_headers(blank_slot, Some(h.window_id()));
                    if let Some(history) = popout::snapshot_navigation(*h, self, cx) {
                        window_navigation.insert(blank_slot - 1, history);
                    }
                    if let Some(row) = self.window_rows.get(&h.window_id()) {
                        graph_slots.insert(row.graph_editor_id, blank_slot);
                        if row.stacked
                            && let Some(pos) = row.stack_anchor.get()
                        {
                            window_strips.insert(blank_slot - 1, pos);
                        } else if !row.stacked
                            && let Some(pos) = popout::capture_strip(*h, cx)
                        {
                            window_strips.insert(blank_slot - 1, pos);
                        }
                    }
                    let mirrors = self.snapshot_mirrors(h.window_id(), cx);
                    Some(vault::BlankWindow {
                        stacked: self
                            .window_rows
                            .get(&h.window_id())
                            .is_some_and(|r| r.stacked),
                        window,
                        tabs,
                        mirrors,
                        quick_tabs: self.snapshot_quick_tabs(h.window_id()),
                        search: popout::snapshot_search(*h, self, cx),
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
            group_file_pins: Default::default(),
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
                        popout::snapshot_search(self.tabs[*leader].popout?, self, cx)?,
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
            window_stacked: windows
                .iter()
                .filter_map(|(id, (leader, _))| {
                    self.window_rows.get(id)?.stacked.then_some(*leader)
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
            pages: Vec::new(),
            graph_group: None,
            graph_slot: (!self.extra_graphs.is_empty()).then_some(self.graph_slot),
            extra_graphs: Vec::new(),
            peer_graphs: Default::default(),
            graph_windows: self.capture_graph_windows(cx),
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
            swapped_sidebars: Some(self.sidebars_swapped()),
            sidebar_tabs: Some(self.sidebar_tabs_snapshot()),
            ribbon: Some(self.layout_ribbon_snapshot()),
            navigation_percent: (self.navigation_percent != 50).then_some(self.navigation_percent),
            bookmarks: self.bookmarks,
            history: self.history.is_some() && !self.sidebar.secondary_history,
            backlinks: self.backlinks.is_some(),
            right_tab: Some(self.right_tab()),
            link_pin: self.pinned_path(),
            separate_outgoing: true,
            outgoing_pin: self.panel_path(RightTab::Outgoing),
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
            document_footers: self
                .tabs
                .iter()
                .map(|t| (t.n.path.clone(), t.snapshot_footer(cx)))
                .collect(),
            linked_sizes: self
                .linked_backlinks
                .iter()
                .filter_map(|l| {
                    let t = self.tabs.iter().find(|t| t.e.entity_id() == l.note)?;
                    (l.sizes != Default::default()).then(|| (t.n.path.clone(), l.sizes))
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
            &mut result.outgoing_pin,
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
            panel.pins.retain(|_, path| saved(path).is_some());
            if panel.pin.as_ref().is_some_and(|path| saved(path).is_none()) {
                panel.pin = None;
            }
            if panel.outline.as_ref().is_some_and(|o| {
                saved(&o.path) != Some(&o.revision)
                    || panel
                        .target(RightTab::Outline)
                        .is_some_and(|p| p != &o.path)
            }) {
                panel.outline = None;
            }
        }
        if let Some(graph) = &self.graph_tab
            && result.split.is_some()
            && result.grid.as_ref().map_or(2, |g| g.order.len()) == self.graph_groups().len()
            && !Arc::ptr_eq(&self.graph_owner(graph), &self.main_links[0].group)
        {
            result.graph_group = Some(self.graph_position(graph));
        }
        let saved_groups = if result.split.is_some() {
            result.grid.as_ref().map_or(2, |g| g.order.len())
        } else {
            1
        };
        result.pages = self.capture_pages(saved_groups, review, cx);
        // Unsaved pages must not invalidate an otherwise recoverable split.
        // Leave a local fallback without persisting the destination.
        if self.web.active.is_some()
            && result.split.as_ref().is_some_and(|s| s.current.is_empty())
            && !result.has_foreground_page()
        {
            let group = result.active_group();
            if let Some(page) = result.pages.iter_mut().find(|p| p.group == group) {
                page.selected = true;
            } else if let Some(first) = result.empty_tabs.first_mut() {
                *first = true;
            } else {
                result.empty_tabs.push(true);
            }
        }
        result.extra_graphs = self
            .extra_graphs
            .iter()
            .map(|g| {
                let group = if saved_groups == self.graph_groups().len() {
                    self.graph_position(g)
                } else {
                    1
                };
                (group, g.state(false, cx))
            })
            .collect();
        if result.split.is_some() && saved_groups == self.graph_groups().len() {
            if result.graph_group.is_some()
                && self
                    .graph_tab
                    .as_ref()
                    .is_some_and(|g| self.graph_visible(g.query.entity_id()))
            {
                result.peer_graphs.insert(0);
            }
            for (i, g) in self.extra_graphs.iter().enumerate() {
                if self.graph_visible(g.query.entity_id()) {
                    result.peer_graphs.insert(i + 1);
                }
            }
        }
        // Window identities are process-local. Persist the layout slot instead.
        for graph in result
            .graph
            .iter_mut()
            .chain(result.extra_graphs.iter_mut().map(|(_, g)| g))
            .chain(result.graph_windows.iter_mut().map(|w| &mut w.graph))
        {
            if let Some(id) = graph.follow_editor.filter(|&n| n != 0) {
                graph.follow_editor = graph_slots.get(&id).copied();
                graph.follow_note = graph.follow_editor.is_some();
            }
        }
        self.capture_file_windows(&mut result, cx);
        if !self.main_links[0].file_pins.is_empty() {
            result.file_slots = self.group_file_slots(false);
        }
        let slots = std::iter::once(&result.file_slots)
            .chain(result.split.iter().map(|s| &s.file_slots))
            .chain(
                result
                    .grid
                    .iter()
                    .flat_map(|g| g.branches.iter().map(|(_, s)| &s.file_slots)),
            );
        let rows = self
            .main_links
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links));
        for (i, (row, files)) in rows.zip(slots).enumerate() {
            let mut pins = row.file_pins.clone();
            pins.retain(|p| files.iter().any(|(path, _)| path == p));
            if !pins.is_empty() {
                result.group_file_pins.insert(i, pins);
            }
        }
        result.window_strips = window_strips;
        for (key, mut history) in window_navigation {
            history.back.retain(|v| result.window_visit_allowed(key, v));
            history
                .forward
                .retain(|v| result.window_visit_allowed(key, v));
            if !history.is_empty() {
                result.window_navigation.insert(key, history);
            }
        }
        result.sidebar_positions = sidebar_positions;
        let current = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        let strips = std::iter::once((&self.strips[current], result.stacked))
            .chain(
                result
                    .split
                    .iter()
                    .map(|p| (&self.strips[1 - current], p.stacked)),
            )
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, p)| (&p.branch_strip, p.state.stacked)),
            );
        let rows = self
            .main_links
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links));
        for (i, ((strip, stacked), row)) in strips.zip(rows).enumerate() {
            let position = if stacked {
                row.stack_anchor.get()
            } else {
                tabs::position::capture(strip.viewport())
            };
            if let Some(pos) = position {
                result.group_strips.insert(i, pos);
            }
        }
        manager::StripOrder::capture_groups(self, &mut result);
        reading_search::capture(self, &mut result, cx);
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
            return Err(self
                .appearance
                .language
                .text(
                    "Открываются окна. Повторите действие после их загрузки.",
                    "Windows are opening. Try again once they load.",
                )
                .into());
        }
        Ok(())
    }

    pub(super) fn save_session(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_session_pinned(w, cx).is_some()
    }

    pub(super) fn prepare_session_exit(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<vault::ParkedNoteGuard>> {
        if !self.guard_window_fields_for(true, cx) || !self.sync(w, cx) {
            return None;
        }
        match self.pin_parked_notes(cx) {
            Ok(guards) => Some(guards),
            Err(error) => {
                self.status = error;
                cx.notify();
                None
            }
        }
    }

    pub(super) fn save_session_pinned(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<vault::ParkedNoteGuard>> {
        let guards = self.prepare_session_exit(w, cx)?;
        if self.v.name().is_none()
            || std::env::var_os("CK_BENCH").is_some()
            || std::env::var_os("CK_TABS").is_some()
        {
            return Some(guards);
        }
        if let Err(message) = self.layout_ready() {
            self.status = message;
            cx.notify();
            return None;
        }
        let mut next = self.layouts.clone();
        next.recent.clone_from(&self.recent_documents);
        next.last = Some(self.snapshot(w, cx));
        if let Err(e) = self.commit_layouts(next) {
            self.layout_error = Some(e);
            cx.notify();
            return None;
        }
        self.verify_parked_notes(&guards, cx).ok()?;
        Some(guards)
    }

    #[cfg(test)]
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
        self.startup_for_document(layouts, false, w, cx)
    }

    pub(super) fn startup_for_document(
        &mut self,
        layouts: vault::Result<Layouts>,
        explicit_document: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.index_events = self
            .v
            .name()
            .map(|_| index_events::Monitor::start(&self.v, cx));
        if self.v.name().is_none() {
            self.focus_document(w, cx);
            return;
        }
        self.scan_startup_drafts(cx);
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
            self.layout_swapped = None;
            self.layout_sidebar_tabs = None;
            self.panel_headers.restore(None, Default::default());
            self.layout_ribbon = None;
            self.navigation_percent = 50;

            self.case_sensitive = false;
            self.bookmarks = !self.workspace.files_enabled
                && !self.workspace.search_enabled
                && self.workspace.bookmarks_enabled;
            self.collapsed.clear();
            self.term.clear();
            self.q.update(cx, |q, cx| q.set_value("", w, cx));
            // Explorer supplies the first document on the next frame. An existing
            // layout above still restores its tabs in full.
            let start = if explicit_document {
                None
            } else {
                self.v.startup_document(&self.workspace).map(str::to_owned)
            };
            self.refresh_at(self.v.clone(), start.clone(), cx);
            if let Some(p) = start {
                self.action(Cmd::Open(p), w, cx)
            } else {
                self.focus_document(w, cx)
            }
        }
        self.daily_pending = self.workspace.journal.daily
            && self.workspace.journal.autorun
            && self.layout_error.is_none()
            && std::env::var_os("CK_BENCH").is_none()
            && std::env::var_os("CK_TABS").is_none();
        self.pending_move(w, cx);
    }

    pub(super) fn apply_layout(&mut self, data: Layout, w: &mut Window, cx: &mut Context<Self>) {
        self.restore_layout_windows(data, w, cx);
    }

    fn restore_layout_windows(
        &mut self,
        mut data: Layout,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut tabs = Vec::new();
        let mut missing = 0;
        // Preserve the saved strip order before missing files and unavailable views
        // are removed. A position alone cannot identify the original tab.
        let outgoing_pin = data.outgoing_target().cloned();
        let strip_order = manager::StripOrder::saved(&data);
        let unavailable: std::collections::BTreeSet<_> = data
            .boards
            .iter()
            .filter(|t| !self.workspace.canvas || !self.v.is_board(&t.path))
            .map(|t| t.path.clone())
            .chain(
                data.bases
                    .iter()
                    .filter(|t| !self.workspace.bases || !self.v.is_base(&t.path))
                    .map(|t| t.path.clone()),
            )
            .chain(
                data.pdfs
                    .iter()
                    .filter(|t| {
                        self.v.local_media(&t.path) != Some(vault::LocalMedia::Pdf)
                            || self.v.pdf_stamp(&t.path).is_none()
                    })
                    .map(|t| t.path.clone()),
            )
            .collect();
        manager::restore_file_focus(&mut data, &unavailable);
        missing += unavailable.len();
        // Match live instances before resetting the old groups and selections.
        let group_count = 1
            + usize::from(data.split.is_some())
            + data.grid.as_ref().map_or(0, |grid| grid.branches.len());
        let page_plan = self.saved_page_plan(&data.pages, group_count);
        let preserve_peer = self.needs_peer_for_views(&data, &page_plan);
        missing += self.prepare_graph_restore(&mut data);
        let reading_searches = reading_search::take(&mut data);
        let mut detached = std::collections::BTreeMap::new();
        let mut graph_ids = std::collections::BTreeMap::new();
        for graph in data
            .graph
            .iter_mut()
            .chain(data.extra_graphs.iter_mut().map(|(_, g)| g))
            .chain(data.graph_windows.iter_mut().map(|w| &mut w.graph))
        {
            if let Some(slot) = graph.follow_editor.filter(|&n| n != 0) {
                graph.follow_editor =
                    Some(*graph_ids.entry(slot).or_insert_with(graph::editor::next_id));
            }
        }
        let mut active = 0;
        let restore_search = self.workspace.search_enabled && data.shows_search();
        for (i, view) in data.tabs.iter().enumerate() {
            let leader = view.window_tab.unwrap_or(i);
            let order = view.window_order.unwrap_or(i);
            let Ok(n) = self.read_note_for_tab(&view.path) else {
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
            if let Some(footer) = data.document_footers.get(&view.path) {
                t.show_footer = footer.visible;
                t.saved_footer = footer.visible.then(|| footer.clone());
            }
            t.pinned = view.pinned;
            t.reading = data.reading;
            t.live_override = view.live_override;
            t.restore_view(view, cx);
            if t.live_override.is_some() {
                t.e.update(cx, |_, cx| cx.notify());
            }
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
        if tabs.len() < data.tabs.len()
            && let Some(replacement) = compact_missing_notes(&mut data, &tabs)
        {
            active = replacement;
        }
        self.reader_find = None;
        self.split = None;
        self.grid = Default::default();
        self.empty_tabs.clear();
        self.empty_slots = Default::default();
        self.stacked = data.stacked;
        self.strips = Default::default();
        self.tabs = tabs;
        self.window_rows.clear();
        self.main_links = Default::default();
        self.linked_sources.clear();
        // A note may have only linked views after its writer was closed.
        // Recover their shared editing mode before attaching any mirrors.
        let mirror_modes: std::collections::BTreeMap<_, _> = data
            .window_mirrors
            .values()
            .chain(data.blank_windows.iter().map(|w| &w.mirrors))
            .chain([&data.main_mirrors, &data.secondary_mirrors])
            .chain(data.branch_mirrors.values())
            .flat_map(|slots| slots.values())
            .filter_map(|visit| match visit {
                vault::Visit::At(view) | vault::Visit::Linked { view, .. } => {
                    Some((view.path.as_str(), view.live_override?))
                }
                vault::Visit::Path(_) => None,
            })
            .collect();
        for path in data.mirror_sources.keys() {
            if self.tabs.iter().any(|t| t.n.path == *path) {
                continue;
            }
            if let Ok(note) = self.read_note_for_tab(path) {
                let mut t = self.tab(note, w, cx);
                t.live_override = mirror_modes.get(path.as_str()).copied();
                t.e.update(cx, |_, cx| cx.notify());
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
        self.panel_headers = Default::default();
        self.graph_editor = Default::default();
        self.window_epoch = Arc::new(());
        self.property_steps = Default::default();
        self.sync_scroll = Default::default();
        self.window_openings = Default::default();
        self.active = active;
        let mut catalog = std::mem::take(&mut self.sidebar.catalog);
        catalog.reset_view();
        catalog.active = data.main_panel.catalog_active;
        catalog.by_count = data.main_panel.catalog_by_count;
        catalog.reverse = data.main_panel.catalog_reverse;
        catalog.parked = data.main_panel.catalog_position.clone();
        catalog.initial_query = data.main_panel.catalog_filter.clone();
        self.sidebar = Default::default();
        self.sidebar.catalog = catalog;
        self.footnote_list.take();
        self.restore_main_panel(data.main_panel);
        self.linked_backlinks.clear();
        self.window_mentions.clear();
        if self.workspace.backlinks {
            for path in &data.linked_backlinks {
                if let Some(t) = self.tabs.iter().find(|t| t.n.path == *path) {
                    self.show_linked(t.e.entity_id(), w, cx);
                    if let Some(l) = self.linked_backlinks.last_mut() {
                        l.slot = data.linked_slots.get(path).copied();
                        l.sizes = data.linked_sizes.get(path).copied().unwrap_or_default();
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
        self.extra_graphs.clear();
        self.graph_slot = 0;
        self.base = None;
        self.bases.clear();
        self.web.leave();
        self.board = None;
        self.boards.clear();
        self.canvas_cache = Default::default();
        self.file_slots.clear();
        self.pdf.leave();
        self.pdf.tabs.clear();
        self.pdf.prune_history();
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
        self.layout_swapped = data.swapped_sidebars;
        self.layout_sidebar_tabs = data.sidebar_tabs.clone();
        self.panel_headers
            .restore(None, data.sidebar_positions.remove(&0).unwrap_or_default());
        self.layout_ribbon = data.ribbon.clone();
        self.ribbon_scroll = ScrollHandle::new();
        self.ribbon_motion = Default::default();
        self.ribbon_restore = std::rc::Rc::new(std::cell::RefCell::new(
            data.ribbon.as_ref().and_then(|r| r.position.clone()),
        ));
        self.navigation_percent = data.navigation_percent.unwrap_or(50).clamp(20, 80);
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
        self.sidebar.outgoing_pin = restored(outgoing_pin.as_ref());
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
            // Restore the primary inspector before routing any command to the lower section.
            let left = self.left;
            self.left = false;
            self.action(command, w, cx);
            self.left = left;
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
                if unavailable.contains(&state.path) {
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
                if unavailable.contains(&state.path) {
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
            if unavailable.contains(&tab.path) {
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
        let mut pins = data.group_file_pins;
        let available: std::collections::BTreeSet<_> = self
            .file_items()
            .into_iter()
            .map(|(p, _)| p.to_owned())
            .collect();
        self.file_slots.retain(|(path, _)| available.contains(path));
        let mut queries = data.group_quick_tabs;
        let mut restore_queries = |i: usize, row: &mut tabs::WindowRow, len: usize| {
            row.file_pins = pins.remove(&i).unwrap_or_default();
            row.file_pins.retain(|p| available.contains(p));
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
                .retain(|(path, _)| available.contains(path));
            // The graph and page owners are assigned after the panes exist.
            if preserve_peer
                && split.other.is_empty()
                && split.file_slots.is_empty()
                && split.empty_tabs.is_empty()
            {
                split.empty_tabs.push(true);
            }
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
        }
        let groups = self.graph_groups();
        let mut visible_graphs = Vec::new();
        if let Some(g) = self.graph.as_mut().or(self.graph_tab.as_mut()) {
            let group = data
                .graph_group
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| groups.get(i))
                .unwrap_or(&self.main_links[0].group);
            g.group = Arc::downgrade(group);
            if data.peer_graphs.contains(&0) {
                visible_graphs.push((group.clone(), g.query.entity_id()));
            }
        }
        if self.workspace.graph {
            for (index, (position, state)) in data.extra_graphs.into_iter().enumerate() {
                if state
                    .options
                    .local
                    .as_ref()
                    .is_some_and(|p| !self.v.contains_note(p))
                {
                    missing += 1;
                    continue;
                }
                let mut g = self.make_graph(state, w, cx);
                let owner = position
                    .checked_sub(1)
                    .and_then(|i| groups.get(i))
                    .unwrap_or(&self.main_links[0].group);
                g.group = Arc::downgrade(owner);
                if data.peer_graphs.contains(&(index + 1)) {
                    visible_graphs.push((owner.clone(), g.query.entity_id()));
                }
                self.extra_graphs.push(g);
                if index < data.graph_slot.unwrap_or(0) {
                    self.graph_slot += 1;
                }
            }
            self.promote_graph();
            for (owner, id) in visible_graphs {
                self.restore_peer_graph(&owner, id, cx);
            }
        }
        self.empty_slots.retain_notes(self.group_tabs().len());
        if let Some(i) = self.empty_index() {
            self.show_empty(Some(i), w, cx);
        }
        let skipped_pages = self.restore_pages(data.pages, page_plan, w, cx);
        missing += skipped_pages;
        // Restore all non-document views before deciding if a pane is empty.
        if self
            .split
            .as_ref()
            .is_some_and(|p| p.state.current.is_empty())
            && !self.special_view()
            && self.graph.is_none()
        {
            self.settle_groups(w, cx);
        }
        if self.sidebar.saved.tree_position.is_some() {
            self.keep_manual_tree_position();
        }
        let current = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        strip_order.restore_groups(self, &mut data.group_strips);
        for (i, row) in self
            .main_links
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
            .enumerate()
        {
            row.stack_anchor
                .set(data.group_strips.get(&i).copied().filter(|p| p.stacked));
        }
        self.strips[current].restore_anchor(data.group_strips.remove(&0));
        if self.split.is_some() {
            self.strips[1 - current].restore_anchor(data.group_strips.remove(&1));
        }
        for (i, (_, pane)) in self.grid.branches.iter().enumerate() {
            pane.branch_strip
                .restore_anchor(data.group_strips.remove(&(i + 2)));
        }
        reading_search::restore(self, reading_searches, w, cx);
        if restore_search && data.search_focus && self.left && !self.bookmarks {
            self.q.update(cx, |q, cx| q.focus(w, cx))
        }
        for (index, blank) in data.blank_windows.into_iter().enumerate() {
            self.detach_group(
                vec![],
                blank.window.as_ref(),
                popout::WindowLayout {
                    restoring: true,
                    graph_editor_id: graph_ids.get(&(data.tabs.len() + index + 1)).copied(),
                    stacked: blank.stacked,
                    sidebar_positions: data
                        .sidebar_positions
                        .remove(&(data.tabs.len() + index + 1))
                        .unwrap_or_default(),
                    strip_position: data.window_strips.remove(&(data.tabs.len() + index)),
                    quick_tabs: blank.quick_tabs,
                    search: blank.search,
                    panel: blank.panel,
                    blanks: blank.tabs,
                    mirrors: blank.mirrors,
                    navigation: data
                        .window_navigation
                        .remove(&(data.tabs.len() + index))
                        .unwrap_or_default(),
                    ..Default::default()
                },
                w,
                cx,
            );
        }
        for (leader, mut members) in detached {
            members.sort_by_key(|&(order, _, _)| order);
            let readers = members
                .iter()
                .filter_map(|&(_, i, id)| {
                    let id = id?;
                    let tab = self.tabs.iter().find(|t| t.e.entity_id() == id)?;
                    let saved = data.tabs.get(i)?;
                    let position = saved.detached_reading.as_ref()?;
                    if saved.revision != tab.n.rev || saved.path != tab.n.path {
                        return None;
                    }
                    let view = tab.reading_view_at(position, cx);
                    Some((tab.e.clone(), view))
                })
                .collect();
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
            let strip_position = data.window_strips.remove(&leader).and_then(|pos| {
                let paths = members
                    .iter()
                    .filter_map(|&(_, i, editor)| editor.map(|_| data.tabs[i].path.as_str()));
                strip_order.window(leader, pos, paths)
            });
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
                    restoring: true,
                    blanks,
                    slots,
                    mirrors,
                    require_link: false,
                    graph_editor_id: graph_ids.get(&(leader + 1)).copied(),
                    stacked: data.window_stacked.contains(&leader),
                    strip_position,
                    sidebar_positions: data
                        .sidebar_positions
                        .remove(&(leader + 1))
                        .unwrap_or_default(),
                    panel: data.window_panels.get(&leader).cloned(),
                    navigation: data.window_navigation.remove(&leader).unwrap_or_default(),
                    quick_tabs: data
                        .window_quick_tabs
                        .get(&leader)
                        .cloned()
                        .unwrap_or_default(),
                    search: data.window_searches.get(&leader).cloned(),
                    readers,
                    reading_search: data
                        .window_reading_searches
                        .remove(&leader)
                        .map(|s| reading_search::Saved::new(&data.tabs[leader], s)),
                },
                w,
                cx,
            );
        }
        if self.workspace.graph {
            for saved in data.graph_windows {
                if saved
                    .graph
                    .options
                    .local
                    .as_ref()
                    .is_some_and(|path| !self.v.contains_note(path))
                    || self
                        .open_graph_window(
                            crate::graph::window::Origin::Restore,
                            saved.graph,
                            saved.panel,
                            saved.placement.as_ref(),
                            w,
                            cx,
                        )
                        .is_err()
                {
                    missing += 1;
                }
            }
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
            let group = data.canvas_window_groups.get(&path).copied();
            if self.file_items().iter().any(|(p, _)| *p == path) || group.is_some() {
                self.restore_file_window(path, &pos, group, w, cx);
            }
        }
        for (path, views) in data.extra_file_windows {
            for (slot, pos) in views {
                self.restore_file_window(path.clone(), &pos, Some(slot), w, cx);
            }
        }
        if missing > 0 {
            let lang = self.appearance.language;
            self.status = format!(
                "{} · {missing}",
                lang.text("Недоступные вкладки и окна", "Unavailable tabs and windows")
            );
            if skipped_pages > 0 {
                self.status.push_str(&format!(
                    " · {} {skipped_pages}",
                    lang.text("из них веб и видео", "including web and video tabs")
                ));
            }
            self.status.push_str(lang.text(
                ". Проверьте файлы, черновики и настройки",
                ". Check files, drafts and settings",
            ));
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
        let viewport = (f32::from(w.viewport_size().width) - self.ribbon_width()).max(0.);
        // Match detached windows on narrow displays. Shrink the rendered
        // panels only, leaving the saved layout intact when the window grows.
        let budget = (viewport * 0.70).max(0.);
        let available = viewport - 337.;
        let requested = self.widths.map(f32::from);
        if self.inspector_docked() {
            let strip = if self.inspector_strip() { 40. } else { 0. };
            let room = (available - strip).max(160.).min((budget - strip).max(0.));
            return [px(requested[0].min(room)), px(strip)];
        }
        if !self.left || !self.sidebar_visible() {
            return requested.map(|width| px(width.min(available.max(160.).min(budget))));
        }
        // Keep a narrow sidebar at its requested width and let the other use the spare room.
        let half = available.max(320.).min(budget) / 2.;
        std::array::from_fn(|i| {
            let spare = (half - requested[1 - i]).max(0.);
            px(requested[i].min(half + spare))
        })
    }

    pub(super) fn center_width(&self, w: &Window, widths: [Pixels; 2]) -> Pixels {
        let mut width = w.viewport_size().width - px(self.ribbon_width());
        if self.left {
            width -= widths[0] + px(5.);
        }
        if self.inspector_docked() {
            width -= widths[1];
        } else if self.sidebar_visible() {
            width -= widths[1] + px(5.);
        }
        width.max(px(0.))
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
