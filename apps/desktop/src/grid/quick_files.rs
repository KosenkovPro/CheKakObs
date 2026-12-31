use super::*;

impl Desk {
    pub(crate) fn can_split_link(&self, from: &str, link: &str) -> bool {
        self.link_places(from, link).split
    }

    pub(crate) fn split_file_link(
        &mut self,
        file: vault::FileTarget,
        link: &str,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        use vault::FileTarget;
        match file {
            FileTarget::Canvas(path) => self.quick_file_split(&path, down, w, cx),
            FileTarget::Pdf(target) => {
                self.quick_file_split(&target.path, down, w, cx)?;
                if link.split('|').next().is_some_and(|s| s.contains('#')) {
                    self.show_pdf(target, false, w, cx);
                }
                Ok(())
            }
            FileTarget::Base(path) => {
                let name = vault::bases::view_fragment(link)?;
                if let Some(name) = &name {
                    self.v.check_base_view_name(&path, name)?;
                }
                self.quick_file_split(&path, down, w, cx)?;
                if let Some(name) = name {
                    self.open_base_selection(path, None, Some(name), w, cx);
                }
                Ok(())
            }
            _ => Err(self
                .appearance
                .language
                .text(
                    "Этот файл нельзя открыть в соседней группе",
                    "This file cannot open in a split group",
                )
                .into()),
        }
    }

    pub(crate) fn can_split_document(&self, path: &str) -> bool {
        self.v.contains_note(path) || self.can_split_quick_file(path)
    }

    pub(crate) fn split_document(
        &mut self,
        path: &str,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.v.contains_note(path) {
            self.note_in_split(path, down, w, cx)
        } else {
            self.quick_file_split(path, down, w, cx)
        }
    }

    pub(crate) fn can_split_quick_file(&self, path: &str) -> bool {
        !self.files_out.contains_key(path)
            && !self.file_openings.contains_key(path)
            && ((self.workspace.canvas && self.v.is_board(path))
                || (self.workspace.bases && self.v.is_base(path))
                || self.v.local_media(path) == Some(vault::LocalMedia::Pdf))
    }

    fn quick_file_state(&self, path: &str) -> FileView {
        if let Some(view) = FileView::get(self, path).or_else(|| self.grid.file(path).cloned()) {
            return view;
        }
        let path = path.to_owned();
        if self.v.is_board(&path) {
            FileView::Board(vault::BoardState {
                selection: None,
                path,
                active: false,
                zoom: 1.,
                pan: [0.; 2],
            })
        } else if self.v.is_base(&path) {
            FileView::Base(vault::BaseState {
                display: None,
                path,
                active: false,
                view: 0,
                view_name: None,
                position: None,
            })
        } else {
            let target = vault::PdfTarget::new(path.clone());
            FileView::Pdf(vault::PdfState {
                link: vault::PdfLink::capture(&target, self.v.pdf_stamp(&path)),
                path,
                active: false,
                page: target.page,
                sidebar: None,
                zoom: 0,
                width_top: None,
                scroll: [0; 2],
                region: None,
                text_selection: None,
            })
        }
    }

    pub(crate) fn quick_file_split(
        &mut self,
        path: &str,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        if !self.can_split_quick_file(path) {
            return Err(lang.text(
                "Выберите заметку, холст, базу или PDF. Сначала верните файл из отдельного окна",
                "Choose a note, canvas, base or PDF. Dock detached files first",
            ).into());
        }
        if self.jump_busy(cx)
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || !self.guard_file_edit(cx)
            || !self.sync(w, cx)
        {
            return Err(lang
                .text(
                    "Завершите правку перед открытием группы",
                    "Finish editing before splitting",
                )
                .into());
        }
        self.v.explorer_target(path)?;
        let view = self.quick_file_state(path);
        let mut state = Split {
            current: vec![],
            other: vec![],
            selected: String::new(),
            shared: vec![view],
            selected_file: Some(path.to_owned()),
            file_slots: vec![(path.to_owned(), 0)],
            empty_tabs: vec![],
            empty_slots: Default::default(),
            stacked: false,
            reading: false,
            ratio: 500,
            down,
            second_active: false,
            back: vec![],
            ahead: vec![],
        };
        self.dismiss_picker(w, cx);
        if let Some(peer) = &self.split {
            let side = usize::from(peer.state.second_active);
            // Branches own a view until install_secondary promotes them.
            let pane = self.make_pane(state, w, cx);
            let index = self.grid.branches.len();
            self.append_branch(side, pane, cx);
            self.pick_branch(index, Pick::Current, w, cx);
        } else {
            self.keep_start_page_for_split();
            state.current = self.tabs.iter().map(|t| t.n.path.clone()).collect();
            // Capture the original strip before registering a previously unopened file.
            self.file_slots = self.group_file_slots(false);
            if !self.file_slots.iter().any(|(p, _)| p == path) {
                for file in state.shared.drain(..) {
                    file.put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
                }
            }
            self.restore_split(state, w, cx);
            self.activate_file(path.to_owned(), true, w, cx);
        }
        cx.notify();
        if self.active_file_path().as_deref() != Some(path) {
            return Err(lang
                .text(
                    "Не удалось активировать файл в новой группе",
                    "Could not activate the file in the new group",
                )
                .into());
        }
        w.activate_window();
        Ok(())
    }
}
