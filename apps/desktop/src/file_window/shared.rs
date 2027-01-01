use super::*;

pub(super) type Group = std::sync::Weak<()>;

impl Desk {
    // Slots in a saved layout are relative to the focused strip. While a
    // window is alive, follow the strip identity through swaps and promotion.
    pub(super) fn file_row_at(&self, slot: usize) -> Option<&tabs::WindowRow> {
        match slot {
            0 => Some(&self.main_links[0]),
            1 => self.split.as_ref().map(|_| &self.main_links[1]),
            i => self.grid.branches.get(i - 2).map(|(_, p)| &p.branch_links),
        }
    }

    pub(super) fn file_group_slot(&self, group: &Group) -> Option<usize> {
        (0..2 + self.grid.branches.len()).find(|&slot| {
            self.file_row_at(slot)
                .is_some_and(|r| group.ptr_eq(&Arc::downgrade(&r.group)))
        })
    }

    pub(super) fn file_in_slot(&self, path: &str, slot: usize) -> bool {
        match slot {
            0 => {
                let stored = self.file_slots.iter().any(|(file, _)| file == path);
                let assigned = self
                    .split
                    .as_ref()
                    .is_some_and(|p| p.state.file_slots.iter().any(|(file, _)| file == path));
                self.file_in_strip(path, false, assigned, stored)
                    && (self.boards.iter().any(|t| t.path == path)
                        || self.bases.iter().any(|t| t.path == path)
                        || self.pdf.tabs.iter().any(|t| t.path == path))
            }
            1 => self
                .split
                .as_ref()
                .is_some_and(|p| p.state.file_slots.iter().any(|(k, _)| k == path)),
            i => self
                .grid
                .branches
                .get(i - 2)
                .is_some_and(|(_, p)| p.state.file_slots.iter().any(|(k, _)| k == path)),
        }
    }

    pub(super) fn file_origin(&self, path: &str, requested: Option<Group>) -> Option<Group> {
        if let Some(group) = requested {
            let slot = self.file_group_slot(&group)?;
            return self.file_in_slot(path, slot).then_some(group);
        }
        let slot = (0..2 + self.grid.branches.len()).find(|&i| self.file_in_slot(path, i))?;
        Some(Arc::downgrade(&self.file_row_at(slot)?.group))
    }

    fn single_document_group(&self, path: &str) -> Option<Group> {
        let mut slots = (0..2 + self.grid.branches.len()).filter(|&i| self.file_in_slot(path, i));
        let slot = slots.next()?;
        if slots.next().is_some() {
            return None;
        }
        Some(Arc::downgrade(&self.file_row_at(slot)?.group))
    }

    pub(crate) fn can_share_file_windows(&self, path: &str) -> bool {
        let links = self.files_out.links(path);
        if let [link] = links
            && link.owner_group.is_none()
        {
            return self.single_document_group(path).is_some();
        }
        links.iter().all(|link| {
            link.owner_group
                .as_ref()
                .and_then(|g| self.file_group_slot(g))
                .is_some_and(|slot| self.file_in_slot(path, slot))
        })
    }

    pub(crate) fn bind_file_windows(&mut self, path: &str) -> bool {
        if let [link] = self.files_out.links(path)
            && link.owner_group.is_none()
        {
            let Some(group) = self.single_document_group(path) else {
                return false;
            };
            return self.files_out.bind_single(path, group);
        }
        self.can_share_file_windows(path)
    }

    pub(crate) fn docked_document_slot(&self, path: &str) -> Option<usize> {
        (0..2 + self.grid.branches.len()).find(|&slot| {
            self.file_row_at(slot)
                .is_some_and(|row| !self.file_parked_in(path, row))
                && self.file_in_slot(path, slot)
        })
    }

    // Distinguish the same set of paths after a group moved or a second
    // window detached. Group identity is used only inside the MCP digest.
    pub(crate) fn file_group_signature(&self, path: &str) -> Vec<(String, Option<String>)> {
        (0..2 + self.grid.branches.len())
            .filter_map(|slot| {
                let row = self.file_row_at(slot)?;
                if !self.file_in_slot(path, slot) {
                    return None;
                }
                let group = Arc::downgrade(&row.group);
                let host = self
                    .files_out
                    .for_group(path, Some(&group))
                    .map(|link| format!("{:?}", link.view.entity_id()));
                Some((format!("{:p}", group.as_ptr()), host))
            })
            .collect()
    }

    pub(crate) fn focus_docked_document(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.jump_busy(cx)
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.picker.is_some()
            || !self.guard_file_edit(cx)
        {
            return false;
        }
        let Some(slot) = self.docked_document_slot(path) else {
            return false;
        };
        let Some(row) = self.file_row_at(slot) else {
            return false;
        };
        let target = Arc::downgrade(&row.group);
        match slot {
            0 | 1 => self.activate_file(path.into(), slot == 1, w, cx),
            i => self.pick_branch(i - 2, crate::grid::Pick::File(path.into()), w, cx),
        }
        let selected = target.ptr_eq(&Arc::downgrade(&self.main_links[0].group))
            && !self.active_file_parked(path)
            && self.active_file_path().as_deref() == Some(path);
        if selected {
            w.activate_window();
        }
        selected
    }

    pub(crate) fn supports_group_window(&self, path: &str) -> bool {
        self.v.is_board(path)
            || self.v.is_base(path)
            || self.v.local_media(path) == Some(vault::LocalMedia::Pdf)
    }

    pub(super) fn group_file_state(&self, path: &str, group: &Group) -> Option<File> {
        let slot = self.file_group_slot(group)?;
        if !self.file_in_slot(path, slot) {
            return None;
        }
        let pane = match slot {
            0 => None,
            1 => self.split.as_ref(),
            i => self.grid.branches.get(i - 2).map(|(_, p)| p),
        };
        let mut file = pane
            .and_then(|p| p.state.shared_view(path))
            .cloned()
            .or_else(|| File::get(self, path))?;
        if let Some(pane_file::Preview::Base(view)) = pane.and_then(|p| p.file.as_ref())
            && view.path == path
            && let File::Base(state) = &mut file
        {
            if view.unfinished_input() {
                return None;
            }
            view.capture(state);
        }
        match &file {
            File::Board(_) if self.v.is_board(path) && self.workspace.canvas => Some(file),
            File::Base(_) if self.v.is_base(path) && self.workspace.bases => Some(file),
            File::Pdf(_) if self.v.local_media(path) == Some(vault::LocalMedia::Pdf) => Some(file),
            _ => None,
        }
    }

    pub(crate) fn parked_file_row(&self, path: &str) -> Option<&tabs::WindowRow> {
        let group = self.files_out.get(path)?.owner_group.as_ref()?;
        self.file_row_at(self.file_group_slot(group)?)
    }
    pub(crate) fn link_row(&self, path: &str, link: &Link) -> &tabs::WindowRow {
        link.owner_group
            .as_ref()
            .and_then(|g| self.file_group_slot(g))
            .and_then(|slot| self.file_row_at(slot))
            .unwrap_or_else(|| self.detached_file_row(path))
    }
    pub(crate) fn parked_file_content(&self, path: &str, row: &tabs::WindowRow) -> Option<Div> {
        let link = self
            .files_out
            .for_group(path, Some(&Arc::downgrade(&row.group)))?;
        link.owner_group.as_ref()?;
        let window = link.window;
        let label = self
            .appearance
            .language
            .text("Перейти в окно документа ↗", "Focus document window ↗");
        let hover = self.chrome_hover();
        Some(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(div().truncate().child(path.to_owned()))
                .child(
                    div()
                        .id("parked-canvas")
                        .role(Role::Button)
                        .aria_label(label)
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .text_color(self.accent())
                        .hover(move |d| d.bg(hover))
                        .child(label)
                        .on_click(move |_, _, cx| {
                            let _ = window.update(cx, |_, w, _| w.activate_window());
                        }),
                ),
        )
    }

    pub(crate) fn file_parked_in(&self, path: &str, row: &tabs::WindowRow) -> bool {
        self.files_out
            .for_group(path, Some(&Arc::downgrade(&row.group)))
            .is_some()
    }

    pub(crate) fn active_file_parked(&self, path: &str) -> bool {
        self.file_parked_in(path, &self.main_links[0])
    }

    pub(crate) fn return_parked_file(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(path) = self.active_file_path()
            && self.active_file_parked(&path)
            && let Some(link) = self
                .files_out
                .for_group(&path, Some(&Arc::downgrade(&self.main_links[0].group)))
            && self.parked_file_row(&path).is_some()
        {
            self.dock_file_view(&path, link.window, None, w, cx);
            return true;
        }
        false
    }

    pub(crate) fn detach_from_strip(
        &mut self,
        path: String,
        group: Group,
        saved: Option<&vault::Placement>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.supports_group_window(&path) && self.group_file_state(&path, &group).is_none() {
            return false;
        }
        if !self.supports_group_window(&path) || self.split.is_none() {
            self.detach_file(path.clone(), saved, w, cx);
        } else {
            self.detach_document(
                path.clone(),
                saved,
                None,
                None,
                false,
                Some(group.clone()),
                w,
                cx,
            );
        }
        self.file_openings.pending(&path, Some(&group))
    }

    // Return a secondary or branch view directly to its backing state. Never
    // replace the primary view when the same path also has a primary view.
    pub(super) fn restore_file_peer(
        &mut self,
        file: &File,
        group: &Group,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slot) = self.file_group_slot(group).filter(|&i| i > 0) else {
            return false;
        };
        let target = if slot == 1 {
            PaneTarget::Secondary
        } else {
            PaneTarget::Branch(self.grid.branches[slot - 2].1.mirror.entity_id())
        };
        let path = file.path();
        let Some(p) = target.pane_mut(self) else {
            return false;
        };
        let selected = p.state.selected_file.as_deref() == Some(path);
        if let Some(state) = p.state.shared.iter_mut().find(|f| f.path() == path) {
            state.update_from_window(file);
        } else {
            file.clone()
                .put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
        }
        if selected {
            let mut preview = self.preview_file(path, Some(file), cx);
            if let pane_file::Preview::Board(board) = &mut preview
                && let Some(id) = group.upgrade()
            {
                self.canvas_cache.resume_preview(board, &id);
            }
            if let Some(p) = target.pane_mut(self) {
                p.file = Some(preview);
            }
        }
        true
    }
}
