use super::*;
pub(crate) mod list;
mod position;
use file_window::FileState;
pub(super) use position::Place;
use vault::{FileView, GraphState, Split, View};

// Store view metadata only. Never resurrect a stale editor buffer.
pub(crate) const HISTORY_LIMIT: usize = 50;

pub(super) enum Closed {
    Blank(
        Option<std::rc::Rc<popout::linked::Linked>>,
        Place,
        Option<tabs::QuickTab>,
    ),
    Note(Box<View>, Place),
    File(FileView, Place),
    Graph(Box<GraphState>, Option<Place>),
    Suspended(vault::PageState, bool),
    Web(String, bool),
    Video(String, vault::MediaTime, bool),
}
impl Closed {
    pub(super) fn relocate(&mut self, old: &str, new: &str) {
        let relocate = |p: &mut String| {
            if let Some(path) = vault::relocated(p, old, new) {
                *p = path;
            }
        };
        match self {
            Self::Blank(link, place, quick) => {
                if let Some(q) = quick {
                    q.borrow_mut().relocate(old, new);
                }
                place.relocate(old, new);
                if let Some(l) = link {
                    popout::linked::Linked::relocate_closed(l, old, new);
                }
            }
            Self::Note(view, place) => {
                place.relocate(old, new);
                relocate(&mut view.path);
            }
            Self::File(view, place) => {
                place.relocate(old, new);
                relocate(view.path_mut());
            }
            Self::Graph(g, _) => {
                g.options.relocate(old, new);
            }
            Self::Video(p, ..) => relocate(p),
            Self::Suspended(page, _) => {
                if page.video_time.is_some() { relocate(&mut page.target); }
            }
            Self::Web(..) => {}
        }
    }
}
pub(super) struct Side {
    second: bool,
    down: bool,
    ratio: u16,
    stacked: bool,
}
impl Desk {
    pub(super) fn remember_closed(&mut self, entry: Closed) {
        if self.closed.len() >= HISTORY_LIMIT {
            self.closed.remove(0);
        }
        self.closed_epoch += 1;
        self.closed.push(entry);
    }
    pub(super) fn remember_note(&mut self, view: View, index: usize, other: bool) -> usize {
        let place = Place::capture(self, other, index, false);
        let visual = place.visual;
        self.remember_closed(Closed::Note(Box::new(view), place));
        visual
    }
    pub(super) fn close_group_page(&self, i: usize) -> bool {
        !self.web.items[i].pinned
            && self.web.items[i].host.is_none()
            && !self.parked_pages().any(|page| page == i)
    }
    pub(super) fn remember_others(&mut self, keep: &str, cx: &App) {
        let notes = self
            .group_tabs()
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.survives_close_others(keep))
            .map(|(i, t)| (t.capture_main(cx), i))
            .collect::<Vec<_>>();
        let mut entries = Vec::new();
        let local = self.group_file_slots(false);
        let closing =
            |path: &str| !self.keep_file_tab(path, keep) && local.iter().any(|(p, _)| p == path);
        entries.extend(
            self.board_states()
                .into_iter()
                .filter(|v| closing(&v.path))
                .map(|v| Closed::File(FileView::Board(v.clone()), Place::file(self, &v.path))),
        );
        entries.extend(
            self.base_states()
                .into_iter()
                .filter(|v| closing(&v.path))
                .map(|v| Closed::File(FileView::Base(v.clone()), Place::file(self, &v.path))),
        );
        entries.extend(
            self.pdf
                .states()
                .into_iter()
                .filter(|v| closing(&v.path))
                .map(|v| Closed::File(FileView::Pdf(v.clone()), Place::file(self, &v.path))),
        );
        entries.extend(
            self.web
                .items
                .iter()
                .enumerate()
                .filter(|(i, _)| self.close_group_page(*i))
                .map(|(_, p)| p.closed()),
        );
        for id in self.graphs_to_close() {
            if let Some(g) = self.graph_by_id(id) {
                entries.push(Closed::Graph(Box::new(g.state(true, cx)), Some(Place::graph(self, g))));
            }
        }
        for entry in entries.into_iter().rev() {
            self.remember_closed(entry)
        }
        for (v, i) in notes.into_iter().rev() {
            self.remember_note(v, i, false);
        }
    }
    pub(super) fn reopen_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.restore_closed(0, false, w, cx);
    }
    fn restore_closed(
        &mut self,
        index: usize,
        chosen: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slot) = self.closed.len().checked_sub(index + 1) else {
            self.status = "Нет закрытых вкладок".into();
            cx.notify();
            return false;
        };
        let epoch = self.closed_epoch;
        if !self.guard_file_edit(cx) || !self.sync(w, cx) || epoch != self.closed_epoch {
            return false;
        }
        let entry = self.closed.remove(slot);
        let result = match &entry {
            Closed::Blank(link, place, quick) => {
                self.reopen_blank(link.as_ref(), place, quick.clone(), w, cx)
            }
            Closed::Note(view, place) => self.reopen_note(view, place, w, cx),
            Closed::File(view, place) => self.reopen_file(view, place, w, cx),
            Closed::Suspended(page, remember) => self.reopen_suspended(page, *remember, w, cx),
            Closed::Video(path, time, pinned) => {
                let count = self.web.items.len();
                self.open_video(path.clone(), *time, w, cx);
                if let Some(i) = self.video_index(path, *time) {
                    if i >= count {
                        self.web.items[i].pinned = *pinned;
                    }
                    Ok(())
                } else {
                    Err(self.status.clone())
                }
            }
            Closed::Web(url, pinned) => {
                let count = self.web.items.len();
                self.try_open_web(url, w, cx).map(|()| {
                    if let Some(page) = self.web.items.get_mut(count) {
                        page.pinned = *pinned;
                    }
                })
            }
            Closed::Graph(state, place)
                if self.workspace.graph
                    && state
                        .options
                        .local
                        .as_ref()
                        .is_none_or(|p| self.v.contains_note(p)) =>
            {
                let focus = place.as_ref().map_or(Ok(()), |p| p.focus(self, w, cx));
                focus.map(|()| {
                    self.open_graph_tab(*state.clone(), w, cx);
                    if let Some(place) = place {
                        self.graph_slot = place.graph_slot(self);
                    }
                })
            }
            _ => Err("Документ недоступен или модуль отключён".into()),
        };
        let accepted = result.is_ok();
        if let Err(message) = result {
            self.status = message;
            let position = if chosen {
                slot.min(self.closed.len())
            } else {
                0
            };
            self.closed.insert(position, entry);
        }
        self.closed_epoch += 1;
        cx.notify();
        accepted
    }
    pub(super) fn remember_file(&mut self) -> Option<usize> {
        let path = self.active_file_path()?;
        let view = FileView::get(self, &path)?;
        let place = Place::file(self, &path);
        self.main_links[0].file_pins.remove(&path);
        let visual = place.visual;
        self.remember_closed(Closed::File(view, place));
        Some(visual)
    }

    fn reopen_file(
        &mut self,
        view: &FileView,
        place: &Place,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let path = view.path();
        let available = match view {
            FileView::Board(_) => self.workspace.canvas && self.v.is_board(path),
            FileView::Base(_) => self.workspace.bases && self.v.is_base(path),
            FileView::Pdf(_) => self.v.pdf_stamp(path).is_some(),
        };
        if !available {
            return Err(format!("Документ недоступен или модуль отключён · {path}"));
        }
        place.focus(self, w, cx)?;
        if !self.group_file_slots(false).iter().any(|(p, _)| p == path) {
            // The other group may still display the same file. Preserve its
            // page, pan or selection before restoring the closed view here.
            if let Some(other) = FileView::get(self, path)
                && let Some(p) = self.split.as_mut()
                && p.state.file_slots.iter().any(|(p, _)| p == path)
                && p.state.shared_view(path).is_none()
            {
                p.state.shared.push(other);
            }
            place.insert_file(self, path);
            if place.file_pinned {self.main_links[0].file_pins.insert(path.to_owned());}
            view.clone()
                .put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
        }
        self.activate_file(path.to_owned(), false, w, cx);
        Ok(())
    }

    fn reopen_blank(
        &mut self,
        link: Option<&std::rc::Rc<popout::linked::Linked>>,
        place: &Place,
        quick: Option<tabs::QuickTab>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let link = link.map(|l| self.reconnect_link(l, w, cx)).transpose()?;
        if let Err(message) = place.focus(self, w, cx) {
            self.prune_linked_sources();
            return Err(message);
        }
        let rank = place.insert_rank(self);
        let notes = self.group_tabs().len();
        let i = self
            .empty_slots
            .insert_visual(rank, notes, 0, self.empty_tabs.len());
        self.empty_tabs.insert(i, false);
        self.main_links[0].insert_link(i, link.clone());
        if let Some(q) = quick {
            self.main_links[0].quick_tabs.insert(i, q);
        }
        self.show_empty(Some(i), w, cx);
        if let Some(link) = link
            && let Some(input) = link.prepare(self, cx)
        {
            let editor = link.sync_editor(input, w, cx);
            editor.update(cx, |e, cx| e.focus(w, cx));
            self.visit_document(&link.path(self).to_owned());
        }
        Ok(())
    }

    fn reopen_note(
        &mut self,
        view: &View,
        place: &Place,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let path = &view.path;
        // Read before changing focus or layout. A missing file leaves the
        // current group untouched and the history item available for retry.
        let incoming = if let Some(t) = self.tabs.iter().find(|t| t.n.path == *path) {
            if t.opening || t.conflict.is_some() || self.v.changed(path, &t.n.rev) {
                return Err(format!("Заметка изменилась или недоступна · {path}"));
            }
            None
        } else {
            Some(self.v.read(path)?)
        };
        place.focus(self, w, cx)?;
        let mut current: Vec<_> = self.group_tabs().iter().map(|t| t.n.path.clone()).collect();
        let already = current.contains(path);
        // Reopening never consumes an unrelated blank.
        self.empty_tabs.fill(false);
        if already {
            self.open(path.clone(), w, cx);
            return Ok(());
        }
        let rank = place.insert_rank(self);
        let index =
            self.empty_slots
                .place_note(None, rank, current.len(), 0, self.empty_tabs.len());
        self.open_prepared(path.clone(), incoming, w, cx);
        let t = &mut self.tabs[self.active];
        t.pinned = view.pinned;
        let exact = view.revision == t.n.rev;
        if t.popout.is_none() {
            t.restore_view(view, cx);
        } else if exact {
            t.main_position = Some((view.clone(), t.e.read(cx).text().clone()));
            t.reading_scroll.restore(view, t.e.read(cx).text());
        }
        if !exact {
            self.status = format!("Заметка изменилась · прежняя позиция пропущена · {path}");
        }
        current.insert(index.min(current.len()), path.clone());
        if let Some(p) = &mut self.split {
            p.state.current = current;
        } else {
            self.order_tabs(current);
        }
        self.reload_page(cx);
        self.focus_document(w, cx);
        Ok(())
    }
}
