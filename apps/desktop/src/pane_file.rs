use super::*;
use file_window::FileState;

impl Tab {
    pub(super) fn survives_close_others(&self, keep: &str) -> bool {
        self.pinned || self.popout.is_some() || self.n.path == keep
    }
}

pub(super) enum Preview {
    Board(Box<board::View>),
    Base(Box<bases::View>),
    Pdf(vault::PdfTarget, Box<vault::PdfState>),
    Error(String),
}
impl Preview {
    pub(super) fn relocate(&mut self, old: &str, new: &str) {
        let update = |path: &mut String| {
            if let Some(next) = vault::relocated(path, old, new) {
                *path = next;
            }
        };
        match self {
            Self::Board(view) => update(&mut view.path),
            Self::Base(view) => update(&mut view.path),
            Self::Pdf(target, state) => {
                update(&mut target.path);
                update(&mut state.path);
            }
            Self::Error(_) => {}
        }
    }

    pub fn images(&self) -> Option<&Arc<Vec<String>>> {
        match self {
            Self::Board(view) => Some(&view.images),
            Self::Base(view) => Some(&view.images),
            _ => None,
        }
    }
}

impl Desk {
    // Remove shared copies before closing the writer. Otherwise close_shared
    // can promote a disabled preview back into the main tab collection.
    pub(super) fn remove_module_previews(
        &mut self,
        disabled: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) {
        for row in &mut self.main_links {
            row.file_pins.retain(|path| !disabled(path));
        }
        let mut reload = Vec::new();
        for pane in self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
        {
            pane.branch_links.file_pins.retain(|path| !disabled(path));
            let state = &mut pane.state;
            state.shared.retain(|file| !disabled(file.path()));
            state.file_slots.retain(|(path, _)| !disabled(path));
            if !state.selected_file.as_deref().is_some_and(&disabled) {
                continue;
            }
            pane.file = None;
            state.selected_file = None;
            // The mirror already holds the last active note and its scroll.
            if !state.other.is_empty() || state.empty_tabs.contains(&true) {
                continue;
            }
            if let Some((path, _)) = state.file_slots.first() {
                reload.push((
                    pane.mirror.entity_id(),
                    path.clone(),
                    state.shared_view(path).cloned(),
                ));
                state.selected_file = Some(path.clone());
            } else if let Some(first) = state.empty_tabs.first_mut() {
                *first = true;
            } else {
                state.empty_tabs.push(true);
            }
        }
        for (id, path, shared) in reload {
            let preview = self.preview_file(&path, shared.as_ref(), cx);
            if let Some(pane) = self
                .split
                .iter_mut()
                .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
                .find(|pane| pane.mirror.entity_id() == id)
            {
                pane.file = Some(preview);
            }
        }
    }

    pub(super) fn other_file_path(&self) -> Option<&str> {
        let state = &self.split.as_ref()?.state;
        let path = state.selected_file.as_deref()?;
        if state.empty_tabs.contains(&true) || !state.file_slots.iter().any(|(p, _)| p == path) {
            return None;
        }
        self.boards
            .iter()
            .any(|b| b.path == path)
            .then_some(path)
            .or_else(|| self.bases.iter().any(|b| b.path == path).then_some(path))
            .or_else(|| self.pdf.tabs.iter().any(|b| b.path == path).then_some(path))
    }

    pub(super) fn shared_file(&self, path: &str) -> bool {
        self.split
            .as_ref()
            .is_some_and(|p| p.state.shared_view(path).is_some())
    }
    pub(super) fn activate_file(
        &mut self,
        path: String,
        other: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if other && self.shared_file(&path) {
            let side = self.split.as_ref().unwrap().state.second_active;
            self.switch_group(None, w, cx);
            if self
                .split
                .as_ref()
                .is_some_and(|p| p.state.second_active == side)
            {
                return;
            }
        }
        self.action(Cmd::Open(path), w, cx);
    }
    pub(super) fn keep_file_tab(&self, path: &str, keep: &str) -> bool {
        path == keep
            || self.main_links[0].file_pins.contains(path)
            || self.files_out.contains_key(path)
    }
    pub(super) fn surviving_file_slots(&self, keep: &str) -> Vec<(String, usize)> {
        let notes = self.group_tabs();
        let row = self.file_row(notes.len());
        let mut rank = 0;
        let mut files = vec![];
        for &id in row.order.iter() {
            if let Some(t) = notes.get(id) {
                rank += usize::from(t.survives_close_others(keep));
            } else if let Some(i) = row.file(id) {
                let path = row.files[i].0;
                if self.keep_file_tab(path, keep) {
                    files.push((path.to_owned(), rank));
                }
            } else if let Some(i) = id.checked_sub(row.blank_start()) {
                rank += usize::from(
                    self.main_links[0]
                        .links
                        .get(&i)
                        .is_some_and(|l| l.pinned.get()),
                );
            }
        }
        files
    }
    pub(super) fn close_group_files(&mut self, keep: Option<&str>, files: Vec<(String, usize)>) {
        use file_window::FileState;
        if keep.is_none() {
            self.leave_board();
            self.leave_base();
        }
        let pins = &self.main_links[0].file_pins;
        if let Some(p) = &mut self.split {
            for view in std::mem::take(&mut p.state.shared) {
                if Some(view.path()) == keep
                    || pins.contains(view.path())
                    || self.files_out.contains_key(view.path())
                {
                    p.state.shared.push(view);
                } else {
                    view.put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
                }
            }
        }
        let outside = |path: &str| {
            Some(path) == keep
                || pins.contains(path)
                || self.files_out.contains_key(path)
                || self.grid.file(path).is_some()
                || self
                    .split
                    .as_ref()
                    .is_some_and(|p| p.state.file_slots.iter().any(|(p, _)| p == path))
        };
        self.file_openings.retain(|path, _| outside(path));
        self.boards.retain(|v| outside(&v.path));
        self.bases.retain(|v| outside(&v.path));
        self.pdf.tabs.retain(|v| outside(&v.path));
        self.pdf.prune_history();
        self.file_slots = files;
    }
    pub(super) fn close_shared(
        &mut self,
        visual: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(path) = self.active_file_path() else {
            return false;
        };
        self.file_openings
            .cancel_group(&path, &Arc::downgrade(&self.main_links[0].group));
        let Some(p) = &mut self.split else {
            return false;
        };
        let remaining = if let Some(i) = p.state.shared.iter().position(|v| v.path() == path) {
            p.state.shared.remove(i)
        } else if let Some(view) = self.grid.file(&path) {
            view.clone()
        } else {
            return false;
        };
        self.leave_board();
        self.leave_base();
        remaining.put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
        self.file_slots.retain(|(file, _)| file != &path);
        self.after_file_close(visual, w, cx);
        true
    }
    pub(super) fn preview_file(
        &self,
        path: &str,
        shared: Option<&vault::FileView>,
        cx: &mut Context<Self>,
    ) -> Preview {
        let local;
        let view = if let Some(view) = shared {
            view
        } else {
            local = vault::FileView::get(self, path);
            let Some(view) = local.as_ref() else {
                return Preview::Error("Файл недоступен".into());
            };
            view
        };
        match view {
            vault::FileView::Board(state) => {
                Preview::Board(Box::new(board::View::restore(state, &self.v, cx)))
            }
            vault::FileView::Base(state) => Preview::Base(Box::new(self.load_base(state, cx))),
            vault::FileView::Pdf(state) => {
                let target = state.target(self.v.pdf_stamp(path));
                Preview::Pdf(target, Box::new(state.clone()))
            }
        }
    }

    pub(super) fn file_content(&self, file: &Preview, cx: &Context<Self>) -> AnyElement {
        match file {
            Preview::Board(view) => self.board_view(view, cx).into_any_element(),
            Preview::Base(view) => self.base_view(view, cx).into_any_element(),
            Preview::Pdf(target, state) => self.pdf.inactive_page(target, state),
            Preview::Error(message) => div().p_3().child(message.clone()).into_any_element(),
        }
    }
    pub(super) fn inactive_file(&self, path: &str, file: &Preview, cx: &Context<Self>) -> Div {
        if let Some(parked) = self.parked_file_content(path, &self.main_links[1]) {
            return parked;
        }
        let content = self.file_content(file, cx);
        // The first click activates the pane. Its controls must never act on
        // a different document that happens to be open in the focused pane.
        let path = path.to_owned();
        let cover = div()
            .id("activate-file")
            .absolute()
            .inset_0()
            .occlude()
            .cursor_pointer()
            .on_click(cx.listener(move |s, _, w, cx| s.activate_file(path.clone(), true, w, cx)));
        #[cfg(all(test, windows))]
        let cover = smoke::toolbar_point(cover, 185101).absolute();
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .id("inactive-file")
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .child(content)
                    .child(cover),
            )
    }
}
