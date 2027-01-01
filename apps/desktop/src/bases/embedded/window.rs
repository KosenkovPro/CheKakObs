use super::*;

use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

#[derive(Clone)]
pub(super) enum Page {
    Reader(Weak<vault::ReadingSources>),
    Live(Rope),
}
impl Page {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Reader(a), Self::Reader(b)) => a.ptr_eq(b),
            (Self::Live(a), Self::Live(b)) => ropes_are_instances(a, b),
            _ => false,
        }
    }
}

impl WindowBlocks {
    pub(crate) fn live_in(&self, t: &Tab, cx: &App) -> bool {
        t.popout == Some(self.window) && self.linked_live_in(t, cx)
    }

    pub(crate) fn linked_live_in(&self, t: &Tab, cx: &App) -> bool {
        self.active
            && !t.opening
            && matches!(&self.page,Page::Live(text) if !t.e.read(cx).is_composing()
                && ropes_are_instances(text,t.e.read(cx).text()) && self.blocks.owner==t.n.path)
    }
}

impl Desk {
    // The writer's Live Preview switch also controls its linked editors.
    // Regular split panes have their own override and are guarded separately.
    pub(crate) fn pending_live_base(&self, source: EntityId) -> bool {
        let linked = |pane| self.pane_link(pane).is_some_and(|l| l.source == source);
        if self.embeds.bases.unfinished_input()
            && (linked(PaneTarget::Active)
                || (!self.preview()
                    && !self.special_view()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.e.entity_id() == source)))
        {
            return true;
        }
        if self
            .split
            .as_ref()
            .is_some_and(|p| p.embeds.bases.unfinished_input() && linked(PaneTarget::Secondary))
            || self.grid.branches.iter().any(|(_, p)| {
                p.embeds.bases.unfinished_input()
                    && linked(PaneTarget::Branch(p.mirror.entity_id()))
            })
        {
            return true;
        }
        self.window_blocks.iter().any(|(id, v)| {
            matches!(v.page, Page::Live(_))
                && v.blocks.unfinished_input()
                && (*id == source
                    || self
                        .window_rows
                        .get(&v.window.window_id())
                        .is_some_and(|row| {
                            row.links.values().any(|l| {
                                l.source == source
                                    && l.editor().is_some_and(|e| e.entity_id() == *id)
                            })
                        }))
        })
    }

    // The active tab owns the evaluation queue. Hidden tabs retain completed
    // views, and parsing a newer buffer suspends interaction with old rows.
    pub(crate) fn window_block_panels(
        &mut self,
        window: AnyWindowHandle,
        owner: AnyWindowHandle,
        popout: WeakEntity<crate::popout::Popout>,
        current: Option<(EntityId, &[vault::ReadingLine], &Arc<vault::ReadingSources>)>,
        live: Option<EntityId>,
        cx: &mut Context<Self>,
    ) -> BTreeMap<usize, Div> {
        let modules = (self.workspace.bases, self.workspace.search_enabled);
        let enabled = modules.0 || modules.1;
        let allow_live = enabled;
        let mirror = self
            .window_blanks
            .get(&window.window_id())
            .and_then(|b| b.iter().position(|v| *v))
            .and_then(|i| self.linked_tab(window, i))
            .filter(|link| {
                allow_live
                    && self.live_for(link.source)
                    && current.is_none()
                    && live.is_none()
                    && !self.window_slides.contains_key(&window.window_id())
            })
            .and_then(|link| {
                let id = link.editor()?.entity_id();
                let t = self.link_source(link.source)?;
                let (text, true) = t.window_block_snapshot(modules, cx)? else {
                    return None;
                };
                if link.inline_preview(cx) != Some(true) || self.linked_input(&link, cx).is_err() {
                    return None;
                }
                Some((id, link.source, Page::Live(text)))
            });
        let mut empty = None;
        let selected = current
            .filter(|_| enabled)
            .map(|(id, _, sources)| (id, Page::Reader(Arc::downgrade(sources))))
            .or_else(|| {
                let id = live.filter(|id| allow_live && self.live_for(*id))?;
                let t = self.window_tab(window).filter(|t| t.e.entity_id() == id)?;
                let (text, has_blocks) = t.window_block_snapshot(modules, cx)?;
                if !has_blocks {
                    empty = Some(id);
                    return None;
                }
                Some((id, Page::Live(text)))
            })
            .or_else(|| mirror.as_ref().map(|(id, _, page)| (*id, page.clone())));
        let mut changed = false;
        self.window_blocks.retain(|id, v| {
            if v.window != window {
                return true;
            }
            // Toggling Search must not destroy an unrelated Base editor. Keep
            // the old block state for retain() when rebuilding the query list.
            if v.modules.0 != modules.0
                || !enabled
                || empty == Some(*id)
                || (!allow_live && matches!(v.page, Page::Live(_)))
                // A background linked tab still owns its inline form. Only the
                // selected mirror is in 'mirror', so look up the whole strip.
                || (!self.window_rows.get(&window.window_id()).is_some_and(|row| {
                        row.links.values().any(|l| l.editor().is_some_and(|e| e.entity_id() == *id))
                    })
                    && !self.tabs.iter().any(|t| t.e.entity_id() == *id && t.popout == Some(window)))
            {
                changed = true;
                return false;
            }
            if v.modules.1 && !modules.1 {
                v.queries.stop();
                v.queries = Default::default();
                v.modules.1 = false;
                changed = true;
            }
            // While the parser is busy, keep the selected editor's worker.
            // live_in rejects stale layouts until the new snapshot arrives.
            let active = selected
                .as_ref()
                .is_some_and(|(selected, _)| selected == id)
                || (allow_live && live == Some(*id) && matches!(v.page, Page::Live(_)));
            if active != v.active {
                v.active = active;
                changed = true;
                if !active {
                    v.queries.stop();
                    for slot in v.blocks.slots.values_mut().filter(|s| s.pending) {
                        slot.reset(slot.selected);
                    }
                }
            }
            true
        });
        if changed {
            cx.notify();
        }
        let Some((id, page)) = selected else {
            return BTreeMap::new();
        };
        let Some(t) = mirror
            .as_ref()
            .and_then(|(_, source, _)| self.link_source(*source))
            .or_else(|| self.window_tab(window).filter(|t| t.e.entity_id() == id))
        else {
            return BTreeMap::new();
        };
        if !self.window_blocks.get(&id).is_some_and(|v| {
            v.page.same(&page)
                && v.modules == modules
                && v.window == window
                && (!modules.0 || v.blocks.belongs_to(&t.n.path, &self.window_epoch))
        }) {
            let path = t.n.path.clone();
            let mut blocks = match current {
                Some((_, rows, _)) if modules.0 => {
                    InlineBases::new(rows, &path, &self.window_epoch)
                }
                Some(_) => InlineBases::default(),
                None => t.window_live_bases(&self.window_epoch, modules.0),
            };
            let mut old = self.window_blocks.remove(&id);
            if let Some(previous) = &mut old {
                blocks.retain(&mut previous.blocks);
            }
            let queries = if let Some((_, rows, _)) = current.filter(|_| modules.1) {
                query_blocks::Blocks::new(
                    rows,
                    &path,
                    &old.map(|v| v.queries).unwrap_or_default(),
                    &self.v,
                    &self.workspace.search.excluded,
                )
            } else if current.is_none() && modules.1 {
                old.filter(|v| v.window == window && matches!(v.page, Page::Live(_)))
                    .map(|v| v.queries)
                    .unwrap_or_default()
            } else {
                Default::default()
            };
            self.window_blocks.insert(
                id,
                WindowBlocks {
                    popout,
                    window,
                    owner,
                    page,
                    active: true,
                    modules,
                    queries,
                    blocks,
                },
            );
            cx.notify();
        }
        let host = Host::Window(id);
        self.start_inline_bases(host, true, cx);
        // Live panels are created lazily by the editor's visible row layout.
        if current.is_none() {
            let visible = self.sync_live_queries(host, cx);
            self.start_block_search(host, visible, cx);
            return BTreeMap::new();
        }
        self.start_block_search(host, true, cx);
        let blocks = &self.window_blocks[&id].blocks;
        let mut panels = blocks
            .slots
            .keys()
            .map(|&row| (row, self.inline_panel(blocks, host, row, cx)))
            .collect();
        self.window_queries(id, &mut panels, cx);
        panels
    }

    pub(crate) fn window_base_panel(
        &self,
        id: EntityId,
        row: usize,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let v = self.window_blocks.get(&id)?;
        if let Some((tab, _)) = self.linked_block_host(Host::Window(id), cx) {
            if !v.blocks.belongs_to(&tab.n.path, &self.window_epoch)
                || !matches!(&v.page, Page::Live(text) if ropes_are_instances(text, tab.e.read(cx).text()))
            {
                return None;
            }
        } else {
            let tab = self.window_tab(v.window)?;
            if tab.e.entity_id() != id || !v.live_in(tab, cx) {
                return None;
            }
        }
        Some(self.inline_panel(&v.blocks, Host::Window(id), row, cx))
    }

    pub(crate) fn open_window_target(
        &self,
        id: EntityId,
        path: String,
        action: WindowAction,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = self
            .window_blocks
            .get(&id)
            .filter(|v| v.active && v.window == w.window_handle())
        else {
            return;
        };
        let window = v.window;
        let owner = v.owner;
        let page = v.page.clone();
        let desk = cx.weak_entity();
        let main_group = Arc::downgrade(&self.main_links[0].group);
        let checked = match &action {
            WindowAction::Search(_, Some(hit), _, _) if self.v.contains_note(&path) => Some(
                crate::search_navigation::WindowHit::start(self, path.clone(), hit.clone(), cx),
            ),
            _ => None,
        };
        let vault = Arc::downgrade(&self.v);
        // Wait until the child releases its GPUI window borrow before focusing it.
        cx.spawn(async move |_, cx| {
            let checked = match checked {
                Some(task) => Some(task.await),
                None => None,
            };
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if !match action {
                        WindowAction::Base(..) | WindowAction::Computed(_) => s.workspace.bases,
                        WindowAction::BasePlace(..) | WindowAction::BaseWeb { .. } => {
                            s.workspace.bases
                                && vault.ptr_eq(&Arc::downgrade(&s.v))
                                && main_group.ptr_eq(&Arc::downgrade(&s.main_links[0].group))
                        }
                        WindowAction::QueryBookmark(_, ref version)
                        | WindowAction::QueryPanel(_, ref version)
                        | WindowAction::Search(_, _, _, ref version) => {
                            s.workspace.search_enabled
                                && version.strong_count() > 0
                                && vault.ptr_eq(&Arc::downgrade(&s.v))
                                && !s.jump_busy(cx)
                                && s.picker.is_none()
                                && s.rename.is_none()
                                && s.deleting.is_none()
                        }
                    } || s.review.is_some()
                        || s.move_progress.is_some()
                        || !s.window_blocks.get(&id).is_some_and(|v| {
                            v.active
                                && v.window == window
                                && v.page.same(&page)
                                && match &v.page {
                                    Page::Reader(sources) => {
                                        sources.strong_count() > 0
                                            && s.window_tab(window)
                                                .is_some_and(|t| t.e.entity_id() == id)
                                    }
                                    Page::Live(text) => {
                                        s.live_for(id)
                                            && (s.window_tab(window).is_some_and(|t| {
                                                t.e.entity_id() == id && v.live_in(t, cx)
                                            }) || s
                                                .linked_block_host(Host::Window(id), cx)
                                                .is_some_and(|(t, _)| {
                                                    ropes_are_instances(text, t.e.read(cx).text())
                                                }))
                                    }
                                }
                        })
                    {
                        return;
                    }
                    if let WindowAction::BaseWeb { agent, opening } = action {
                        s.launch_viewer_link(&path, agent, opening, main, cx);
                        return;
                    }
                    if let WindowAction::BasePlace(fragment, opening) = action {
                        if s.place_base_target(None, path, fragment, opening, main, cx) {
                            main.activate_window();
                        }
                        return;
                    }
                    if let WindowAction::QueryBookmark(term, _) = action {
                        if s.workspace.bookmarks_enabled && !s.mcp_dialog_open() {
                            main.activate_window();
                            s.action(
                                Cmd::ToggleMark(vault::Bookmark::Search {
                                    term,
                                    case_sensitive: false,
                                }),
                                main,
                                cx,
                            );
                            cx.notify();
                        }
                        return;
                    }
                    if let WindowAction::QueryPanel(term, _) = action {
                        main.activate_window();
                        s.visit_mark(
                            vault::Bookmark::Search {
                                term,
                                case_sensitive: false,
                            },
                            main,
                            cx,
                        );
                        cx.notify();
                        return;
                    }
                    if let WindowAction::Search(_, hit, opening, _) = &action
                        && (checked.is_some() || s.v.contains_note(&path))
                    {
                        if let crate::search_panel::SearchOpen::Place(place) = opening {
                            if !main_group.ptr_eq(&Arc::downgrade(&s.main_links[0].group))
                                || s.mcp_dialog_open()
                                || (hit.is_some() && checked.is_none())
                            {
                                return;
                            }
                            match s.place_search_result(&path, *place, checked, main, cx) {
                                Ok(()) if *opening == crate::search_panel::SearchOpen::WINDOW => (),
                                Ok(()) => main.activate_window(),
                                Err(message) => s.status = message,
                            }
                            cx.notify();
                            return;
                        }
                        if let Err(message) = crate::popout::open_result(
                            s,
                            window,
                            path,
                            hit.clone(),
                            checked,
                            *opening == crate::search_panel::SearchOpen::Duplicate,
                            true,
                            main,
                            cx,
                        ) {
                            s.status = message;
                        }
                        cx.notify();
                        return;
                    }
                    if let WindowAction::Search(_, hit, opening, version) = &action
                        && opening.file_placement(&s.v, &path)
                    {
                        if main_group.ptr_eq(&Arc::downgrade(&s.main_links[0].group)) {
                            s.place_file_result(
                                &path,
                                hit.as_ref(),
                                *opening,
                                crate::search_navigation::ResultOrigin::Search(
                                    None,
                                    version.clone(),
                                ),
                                main,
                                cx,
                            );
                        }
                        return;
                    }
                    if let WindowAction::Search(_, _, opening, _) = &action
                        && s.search_viewer(
                            &path,
                            *opening != crate::search_panel::SearchOpen::Current,
                            main,
                            cx,
                        )
                    {
                        return;
                    }
                    if let WindowAction::Search(_, Some(hit), _, version) = &action
                        && hit.canvas.is_some()
                    {
                        s.resolve_canvas_hit(
                            path,
                            hit,
                            crate::search_navigation::ResultOrigin::Search(None, version.clone()),
                            crate::search_panel::SearchOpen::Current,
                            main,
                            cx,
                        );
                        main.activate_window();
                    } else if let WindowAction::Base(i, revision) = action {
                        if !s.v.is_base(&path) {
                            return;
                        }
                        s.open_base_request(
                            path,
                            Some(i),
                            Some(TabRequest::Numbered(revision)),
                            main,
                            cx,
                        );
                        main.activate_window();
                    } else if s.v.contains_note(&path) {
                        if !s
                            .tabs
                            .iter()
                            .any(|t| t.n.path == path && t.popout.is_some())
                        {
                            s.send_tree_notes(&[path.clone()].into(), &path, window, main, cx);
                        }
                        if let Some(t) = s.tabs.iter().find(|t| t.n.path == path)
                            && let Some(h) = t.popout
                        {
                            let target = match &action {
                                WindowAction::Search(row, _, _, _) => *row,
                                WindowAction::Computed(part) if !part.is_empty() => {
                                    let id = t.e.entity_id();
                                    if let Err(message) = s.window_fragment(h, id, part, cx) {
                                        s.status = message;
                                        cx.notify();
                                    }
                                    return;
                                }
                                _ => None,
                            };
                            let hit = if let Some(row) = target {
                                let text = t.e.read(cx).committed_text();
                                let lf = ropey::LineType::LF;
                                (row as usize <= text.byte_to_line_idx(text.len(), lf)).then(|| {
                                    let at = text.line_to_byte_idx(row as usize, lf);
                                    (row, at..at)
                                })
                            } else {
                                None
                            };
                            s.select_window_at(h, t.e.entity_id(), hit, cx);
                        }
                    } else if s.v.is_board(&path)
                        || s.v.is_base(&path)
                        || s.v.local_media(&path).is_some()
                    {
                        let command = match action {
                            WindowAction::Computed(part) if !part.is_empty() => {
                                Cmd::OpenFragment(path, part)
                            }
                            _ => Cmd::Open(path),
                        };
                        s.action(command, main, cx);
                        main.activate_window();
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
