use super::*;
use vault::{BaseState, BoardState, GraphState, PdfState, Split, View};

// Store view metadata only. Never resurrect a stale editor buffer.
pub(super) enum Closed {
    Empty,
    Note(Box<View>, usize, Option<Side>),
    Canvas(BoardState),
    Base(BaseState),
    Pdf(PdfState),
    Graph(Box<GraphState>),
    Web(String),
}
pub(super) struct Side {
    second: bool,
    down: bool,
    ratio: u16,
    stacked: bool,
}
impl Desk {
    pub(super) fn remember_closed(&mut self, entry: Closed) {
        if self.closed.len() >= 50 {
            self.closed.remove(0);
        }
        self.closed.push(entry);
    }
    pub(super) fn remember_note(&mut self, view: View, index: usize, other: bool) {
        let side = self.split.as_ref().map(|p| Side {
            second: p.state.second_active != other,
            down: p.state.down,
            ratio: p.state.ratio,
            stacked: if other { p.state.stacked } else { self.stacked },
        });
        self.remember_closed(Closed::Note(Box::new(view), index, side))
    }
    pub(super) fn remember_others(&mut self, cx: &App) {
        let notes = self
            .group_tabs()
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.pinned && t.n.path != self.tabs[self.active].n.path)
            .map(|(i, t)| (t.capture(&t.e, cx), i))
            .collect::<Vec<_>>();
        let mut entries = Vec::new();
        entries.extend(self.empty_tabs.iter().map(|_| Closed::Empty));
        let local = self.group_file_slots(false);
        let closing = |path: &str| local.iter().any(|(p, _)| p == path);
        entries.extend(
            self.board_states()
                .into_iter()
                .filter(|v| closing(&v.path))
                .map(Closed::Canvas),
        );
        entries.extend(
            self.base_states()
                .into_iter()
                .filter(|v| closing(&v.path))
                .map(Closed::Base),
        );
        entries.extend(
            self.pdf
                .states()
                .into_iter()
                .filter(|v| closing(&v.path))
                .map(Closed::Pdf),
        );
        entries.extend(self.web.items.iter().map(|p| Closed::Web(p.url.clone())));
        if let Some(g) = &self.graph_tab {
            entries.push(Closed::Graph(Box::new(g.state(true, cx))))
        }
        for entry in entries.into_iter().rev() {
            self.remember_closed(entry)
        }
        for (v, i) in notes.into_iter().rev() {
            self.remember_note(v, i, false)
        }
    }
    pub(super) fn reopen_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(entry) = self.closed.pop() else {
            self.status = "Нет закрытых вкладок".into();
            cx.notify();
            return;
        };
        match entry {
            Closed::Empty => self.show_empty(None, w, cx),
            Closed::Note(view, index, side) => self.reopen_note(*view, index, side, w, cx),
            Closed::Canvas(mut state) if self.workspace.canvas && self.v.is_board(&state.path) => {
                let path = state.path.clone();
                if !self.boards.iter().any(|b| b.path == path) {
                    state.active = false;
                    self.boards.push(state);
                }
                self.show_board(path, w, cx)
            }
            Closed::Base(mut state) if self.workspace.bases && self.v.is_base(&state.path) => {
                let path = state.path.clone();
                if !self.bases.iter().any(|b| b.path == path) {
                    state.active = false;
                    self.bases.push(state);
                }
                self.show_base(path, None, w, cx)
            }
            Closed::Pdf(mut state) if self.v.pdf_stamp(&state.path).is_some() => {
                let path = state.path.clone();
                if !self.pdf.tabs.iter().any(|t| t.path == path) {
                    state.active = false;
                    self.pdf.tabs.push(state);
                }
                self.select_pdf(path, w, cx)
            }
            Closed::Web(url) => self.open_web(&url, w, cx),
            Closed::Graph(state)
                if self.workspace.graph
                    && state
                        .options
                        .local
                        .as_ref()
                        .is_none_or(|p| self.v.contains_note(p)) =>
            {
                if self.graph_tab.is_some() {
                    self.resume_graph(w, cx)
                } else if self.graph.is_none() {
                    self.leave_board();
                    self.leave_base();
                    self.restore_graph(*state, w, cx)
                }
            }
            _ => self.status = "Документ недоступен или модуль отключён".into(),
        }
        cx.notify()
    }
    fn reopen_note(
        &mut self,
        view: View,
        index: usize,
        side: Option<Side>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = view.path.clone();
        let existing = self.tabs.iter().any(|t| t.n.path == path);
        let current: Vec<_> = self.group_tabs().iter().map(|t| t.n.path.clone()).collect();
        if !existing {
            let n = match self.v.read(&path) {
                Ok(n) => n,
                Err(e) => {
                    self.status = e;
                    return;
                }
            };
            let mut t = self.tab(n, w, cx);
            t.pinned = view.pinned;
            self.tabs.push(t);
        }
        self.leave_board();
        self.leave_base();
        self.leave_graph();
        if let Some(side) = side
            && !current.is_empty()
            && self
                .split
                .as_ref()
                .is_none_or(|p| p.state.second_active != side.second)
        {
            self.sync_mirror(w, cx);
            let mut state = self.capture_split(cx).unwrap_or_else(|| Split {
                shared: vec![],
                selected_file: None,
                file_slots: vec![],
                empty_tabs: vec![],
                empty_slots: Default::default(),
                second_active: !side.second,
                down: side.down,
                ratio: side.ratio,
                stacked: side.stacked,
                current,
                other: vec![],
                selected: path.clone(),
                reading: false,
                back: vec![],
                ahead: vec![],
            });
            if !state.other.iter().any(|v| v.path == path) {
                state.other.insert(index.min(state.other.len()), view);
            }
            state.empty_tabs.fill(false);
            state.selected = path;
            self.restore_split(state, w, cx);
            self.switch_group(None, w, cx);
            return;
        }
        let already = current.contains(&path);
        self.open(path.clone(), w, cx);
        if already {
            return;
        }
        let t = &mut self.tabs[self.active];
        t.restore_view(&view, cx);
        if let Some(p) = &mut self.split {
            let order = &mut p.state.current;
            order.retain(|p| p != &path);
            order.insert(index.min(order.len()), path);
        } else {
            let mut order = current;
            order.insert(index.min(order.len()), path);
            self.order_tabs(order);
        }
        self.reload_page(cx);
        self.focus_document(w, cx);
    }
}
