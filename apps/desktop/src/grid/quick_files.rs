use super::*;

impl Desk {
    // Canvas, Bases and PDF have one tab per path in a strip.
    pub(crate) fn document_tab_behavior(&self, path: &str) -> Option<&'static str> {
        if self.can_new_document_tab(path) {
            Some("new")
        } else if !self.file_openings.contains_key(path)
            && (!self.files_out.contains_key(path) || self.docked_document_slot(path).is_some())
            && ((self.workspace.canvas && self.v.is_board(path))
                || (self.workspace.bases && self.v.is_base(path))
                || self.v.local_media(path) == Some(vault::LocalMedia::Pdf))
        {
            Some("openOrFocus")
        } else {
            None
        }
    }

    pub(crate) fn can_open_document_tab(&self, path: &str) -> bool {
        self.document_tab_behavior(path).is_some()
    }

    pub(crate) fn open_document_tab(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.can_new_document_tab(path) {
            return self.new_document_tab(path.to_owned(), w, cx);
        }
        if !self.can_open_document_tab(path) {
            return Err(self
                .appearance
                .language
                .text(
                    "Вкладка недоступна. Верните файл из отдельного окна или обновите список",
                    "Tab unavailable. Dock the file or refresh the list",
                )
                .into());
        }
        self.v.explorer_target(path)?;
        if self.files_out.contains_key(path) {
            if self.focus_docked_document(path, w, cx) {
                return Ok(());
            }
            return Err(self
                .appearance
                .language
                .text(
                    "Не удалось переключиться на вкладку документа",
                    "Could not activate the document tab",
                )
                .into());
        }
        self.open_quick_file(path, false, w, cx)
    }
    // Resolve the fragment before changing focus. Do not send an explicit
    // tab request through path-only window routing after selecting a group.
    pub(crate) fn document_tab_at(
        &mut self,
        path: String,
        fragment: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.v.indexed_page_source(&path) {
            return self.new_media_tab(path, vault::MediaTime::parse(fragment)?, w, cx);
        }
        let page =
            if !fragment.is_empty() && self.v.local_media(&path) == Some(vault::LocalMedia::Pdf) {
                Some(vault::PdfTarget::new(path.clone()).fragment(fragment)?)
            } else {
                None
            };
        let name = if self.v.is_base(&path) {
            vault::bases::view_fragment(fragment)?
        } else {
            None
        };
        if let Some(name) = &name {
            self.v.check_base_view_name(&path, name)?;
        }
        self.located_document_tab(path, page, name.map(|n| (None, Some(n))), w, cx)
    }

    pub(crate) fn pdf_tab_at(
        &mut self,
        target: vault::PdfTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.located_document_tab(target.path.clone(), Some(target), None, w, cx)
    }

    pub(crate) fn base_tab_at(
        &mut self,
        path: String,
        index: usize,
        name: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let index = name.is_none().then_some(index);
        self.located_document_tab(path, None, Some((index, name)), w, cx)
    }

    fn located_document_tab(
        &mut self,
        path: String,
        page: Option<vault::PdfTarget>,
        base: Option<(Option<usize>, Option<String>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.check_open_file(&path)?;
        if (page.is_some() || base.is_some()) && !self.files_out.contains_key(&path) {
            if !self.can_open_document_tab(&path)
                || self.picker.is_some()
                || self.jump_busy(cx)
                || self.rename.is_some()
                || self.deleting.is_some()
                || !self.guard_file_edit(cx)
            {
                return Err(self
                    .appearance
                    .language
                    .text("Вкладка недоступна", "Tab unavailable")
                    .into());
            }
            self.v.explorer_target(&path)?;
        } else {
            self.open_document_tab(&path, w, cx)?;
        }
        if let Some(target) = page {
            self.show_pdf(target, false, w, cx);
        } else if let Some((index, name)) = base {
            self.open_base_selection(path.clone(), index, name, w, cx);
        } else {
            return Ok(());
        }
        if self.active_file_path().as_deref() != Some(&path) || self.active_file_parked(&path) {
            return Err(self.status.clone());
        }
        w.activate_window();
        Ok(())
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
            FileTarget::Image(path) => self.quick_file_split(&path, down, w, cx),
            FileTarget::Video(path, time) | FileTarget::Audio(path, time) => {
                self.split_media_at(path, time, down, w, cx)
            }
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
        self.check_open_file(path).is_ok()
            && !self.file_openings.contains_key(path)
            && self.can_share_file_windows(path)
            && ((self.workspace.canvas && self.v.is_board(path))
                || (self.workspace.bases && self.v.is_base(path))
                || self.v.local_media(path) == Some(vault::LocalMedia::Pdf)
                || (self.graph_host.is_none() && self.v.indexed_page_source(path)))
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
                view_revision: None,
                view_name: None,
                position: None,
            })
        } else {
            let target = vault::PdfTarget::new(path.clone());
            FileView::Pdf(vault::PdfState {
                continuous: false,
                spread: Default::default(),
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
            return Err(lang
                .text(
                    "Группа документа недоступна. Обновите список и повторите открытие",
                    "Document group unavailable. Refresh the list and try again",
                )
                .into());
        }
        if self.v.indexed_page_source(path) {
            return self.split_media_at(path.to_owned(), Default::default(), down, w, cx);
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
        if !self.guard_file_windows(|_, p| p == path, cx) {
            return Err(self.status.clone());
        }
        // While a document is detached its backing slot can be older than
        // the live view. Clone only the presentation, never a pending edit.
        let detached = self.files_out.get(path).and_then(|first| {
            let group = Arc::downgrade(&self.main_links[0].group);
            self.files_out
                .for_group(path, Some(&group))
                .or_else(|| self.docked_document_slot(path).is_none().then_some(first))
        });
        let view = if let Some(link) = detached {
            FileView::get(link.view.read(cx), path).ok_or_else(|| {
                lang.text(
                    "Представление документа изменилось",
                    "Document view changed",
                )
                .to_owned()
            })?
        } else {
            self.quick_file_state(path)
        };
        if !self.bind_file_windows(path) {
            return Err(lang
                .text("Группа документа изменилась", "Document group changed")
                .into());
        }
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
        if self.active_file_parked(path) || self.active_file_path().as_deref() != Some(path) {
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
