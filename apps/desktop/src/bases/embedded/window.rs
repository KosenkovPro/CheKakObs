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
        self.active
            && t.popout == Some(self.window)
            && !t.opening
            && matches!(&self.page,Page::Live(text) if !t.e.read(cx).is_composing()
                && ropes_are_instances(text,t.e.read(cx).text()) && self.blocks.owner==t.n.path)
    }
}

impl Desk {
    // The active tab owns the evaluation queue. Hidden tabs retain completed
    // views, and parsing a newer buffer suspends interaction with old rows.
    pub(crate) fn window_block_panels(
        &mut self,
        window: AnyWindowHandle,
        owner: AnyWindowHandle,
        current: Option<(EntityId, &[vault::ReadingLine], &Arc<vault::ReadingSources>)>,
        live: Option<EntityId>,
        cx: &mut Context<Self>,
    ) -> BTreeMap<usize, Div> {
        let modules = (self.workspace.bases, self.workspace.search_enabled);
        let enabled = modules.0 || modules.1;
        let allow_live = self.workspace.live && enabled;
        let mut empty = None;
        let selected = current
            .filter(|_| enabled)
            .map(|(id, _, sources)| (id, Page::Reader(Arc::downgrade(sources))))
            .or_else(|| {
                let id = live.filter(|_| allow_live)?;
                let t = self.window_tab(window).filter(|t| t.e.entity_id() == id)?;
                let (text, has_blocks) = t.window_block_snapshot(modules, cx)?;
                if !has_blocks {
                    empty = Some(id);
                    return None;
                }
                Some((id, Page::Live(text)))
            });
        let mut changed = false;
        self.window_blocks.retain(|id, v| {
            if v.window != window {
                return true;
            }
            if v.modules != modules
                || !enabled
                || empty == Some(*id)
                || (!allow_live && matches!(v.page, Page::Live(_)))
                || !self
                    .tabs
                    .iter()
                    .any(|t| t.e.entity_id() == *id && t.popout == Some(window))
            {
                changed = true;
                return false;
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
        let Some(t) = self.window_tab(window).filter(|t| t.e.entity_id() == id) else {
            return BTreeMap::new();
        };
        if !self.window_blocks.get(&id).is_some_and(|v| {
            v.page.same(&page)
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
        let tab = self.window_tab(v.window)?;
        if tab.e.entity_id() != id || !v.live_in(tab, cx) {
            return None;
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
                        WindowAction::Base(_) | WindowAction::Computed(_) => s.workspace.bases,
                        WindowAction::Search(_, _, _, ref version) => {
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
                                    Page::Reader(sources) => sources.strong_count() > 0,
                                    Page::Live(_) => {
                                        s.workspace.live
                                            && s.window_tab(window)
                                                .is_some_and(|t| v.live_in(t, cx))
                                    }
                                }
                        })
                        || !s.window_tab(window).is_some_and(|t| t.e.entity_id() == id)
                    {
                        return;
                    }
                    if let WindowAction::Search(_, hit, separate, _) = &action
                        && (checked.is_some() || s.v.contains_note(&path))
                    {
                        if let Err(message) = crate::popout::open_result(
                            s,
                            window,
                            path,
                            hit.clone(),
                            checked,
                            *separate,
                            true,
                            main,
                            cx,
                        ) {
                            s.status = message;
                        }
                        cx.notify();
                        return;
                    }
                    if let WindowAction::Search(_, _, separate, _) = &action
                        && s.search_viewer(&path, *separate, main, cx)
                    {
                        return;
                    }
                    if let WindowAction::Search(_, Some(hit), _, version) = &action
                        && hit.canvas.is_some()
                    {
                        s.resolve_canvas_hit(
                            path,
                            hit,
                            None,
                            true,
                            Some(version.clone()),
                            main,
                            cx,
                        );
                        main.activate_window();
                    } else if let WindowAction::Base(Some(i)) = action {
                        if !s.v.is_base(&path) {
                            return;
                        }
                        s.show_base(path, Some(i), main, cx);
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
                                    vault::fragment_row(&t.e.read(cx).value(), part)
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
