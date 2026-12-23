use super::*;
impl Desk {
    pub(super) fn module_available(&self, c: &Cmd) -> bool {
        match c {
            Cmd::NewBase | Cmd::InsertBase => self.workspace.bases,
            Cmd::NewCanvas => self.workspace.canvas,
            Cmd::Backlinks
            | Cmd::LinkedBacklinks
            | Cmd::SelectLinked(_)
            | Cmd::CloseLinked(_)
            | Cmd::DocumentBacklinks
            | Cmd::DocumentMention(_, _)
            | Cmd::Unlinked
            | Cmd::Mention(_) => self.workspace.backlinks,
            Cmd::Outgoing | Cmd::LinkPage(_) => self.workspace.outgoing,
            Cmd::PinLinks => self.workspace.backlinks || self.workspace.outgoing,
            Cmd::History
            | Cmd::HistoryEdge(_)
            | Cmd::ReloadHistory
            | Cmd::HistoryPeriod
            | Cmd::PreviewExpiry
            | Cmd::RecoverExpiry(_)
            | Cmd::ApplyExpiry(_) => self.workspace.recovery_enabled,
            Cmd::FilesPane | Cmd::RevealTree | Cmd::VisitMark(vault::Bookmark::Folder(_)) => {
                self.workspace.files_enabled
            }
            Cmd::Search
            | Cmd::SearchPane
            | Cmd::SearchPanel(_)
            | Cmd::Case
            | Cmd::Clear
            | Cmd::MarkSearch
            | Cmd::VisitMark(vault::Bookmark::Search { .. }) => self.workspace.search_enabled,
            Cmd::Quick => self.workspace.quick_switcher,
            Cmd::Layouts | Cmd::SaveLayout | Cmd::LoadLayout(_) | Cmd::RemoveLayout(_) => {
                self.workspace.workspaces
            }
            Cmd::Graph(_) | Cmd::ResumeGraph | Cmd::GraphControl(_) => self.workspace.graph,
            _ => true,
        }
    }
    pub(super) fn enabled(&self, c: &Cmd) -> bool {
        if !self.module_available(c) || !self.supports_view_command(c) {
            return false;
        }
        match c {
            Cmd::NewBase => self.v.name().is_some(),
            Cmd::DocumentBacklinks | Cmd::LinkedBacklinks => {
                !self.special_view()
                    && self.graph.is_none()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.popout.is_none())
            }
            Cmd::InsertBase => {
                !self.preview()
                    && !self.special_view()
                    && self.graph.is_none()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.conflict.is_none() && t.popout.is_none())
            }
            Cmd::RotateGroups | Cmd::NextGroup => self.split.is_some(),
            Cmd::Spread(_) => self.active_file_path().is_some() && self.split.is_none(),
            Cmd::Format(_) | Cmd::Lines(_) | Cmd::Table(_) | Cmd::Cells(_) => {
                !self.tabs.is_empty() && !self.preview() && self.graph.is_none()
            }
            Cmd::Compose(extract) => {
                self.workspace.composer
                    && !self.tabs.is_empty()
                    && self.graph.is_none()
                    && (!extract || !self.preview())
            }
            Cmd::Pair => self.workspace.pairing && self.v.name().is_some(),
            Cmd::Publish => self.workspace.publish && self.v.name().is_some(),
            Cmd::RecoverRecording => {
                self.workspace.recorder && !self.audio.busy() && self.v.name().is_some()
            }
            Cmd::StartRecording => {
                self.workspace.recorder
                    && !self.audio.busy()
                    && self.graph.is_none()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.popout.is_none())
            }
            Cmd::StopRecording | Cmd::CancelRecording => self.audio.busy() && !self.audio.saving,
            Cmd::PausePlayback | Cmd::SeekPlayback(_) | Cmd::StopPlayback => self.audio.playing(),
            Cmd::Web => self.workspace.web,
            Cmd::Slides => {
                self.workspace.slides
                    && !self.audio.busy()
                    && self.graph.is_none()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.popout.is_none())
            }
            Cmd::UndoComposition => self.workspace.composer,
            Cmd::Palette => self.workspace.palette,
            Cmd::Tags => self.workspace.tags,
            Cmd::Footnotes => self.workspace.footnotes,
            Cmd::Bookmarks
            | Cmd::NewMarkGroup
            | Cmd::ManageMark(_)
            | Cmd::MarkFile(_)
            | Cmd::ToggleMark(_)
            | Cmd::VisitMark(_) => self.workspace.bookmarks_enabled,
            Cmd::MarkSearch => self.workspace.bookmarks_enabled && !self.term.trim().is_empty(),
            Cmd::Bookmark => self.can_mark_tab(),
            Cmd::MarkSelection => {
                self.workspace.bookmarks_enabled && !self.selection.files.is_empty()
            }
            Cmd::MarkTabs => {
                self.workspace.bookmarks_enabled && (self.can_mark_tab() || !self.tabs.is_empty())
            }
            Cmd::MarkCursor(_) => {
                self.workspace.bookmarks_enabled
                    && self.graph.is_none()
                    && !self.tabs.is_empty()
                    && !self.preview()
            }
            Cmd::Outline => self.workspace.outline,
            Cmd::Properties | Cmd::Property(..) | Cmd::AddProperty | Cmd::AddInlineProperty => {
                self.workspace.properties
            }
            Cmd::RandomNote => self.workspace.journal.random,
            Cmd::UniqueNote => self.workspace.journal.unique,
            Cmd::Today | Cmd::Nearby(_) => self.workspace.journal.daily,
            Cmd::Clock(_) | Cmd::Templates | Cmd::InsertTemplate(..) => {
                self.workspace.journal.templates
            }
            _ => true,
        }
    }
    pub(super) fn journal_action(
        &mut self,
        c: Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.enabled(&c) {
            return Err("Модуль выключен".into());
        }
        if self.v.name().is_none() {
            return Err("Сначала откройте папку".into());
        }
        let j = &self.workspace.journal;
        if matches!(c, Cmd::RandomNote) {
            let path = self.v.random_note(j)?;
            self.navigate(path, w, cx);
            return Ok(());
        }
        if matches!(c, Cmd::UniqueNote | Cmd::Today | Cmd::Nearby(_)) {
            let j = j.clone();
            if !self.sync(w, cx) {
                return Ok(());
            }
            let path = if let Cmd::Nearby(next) = c {
                let current = self.tabs.get(self.active).map_or("", |t| t.n.path.as_str());
                self.v.nearby_daily(&j, current, next)?
            } else {
                let v = Arc::make_mut(&mut self.v);
                let path = if matches!(c, Cmd::UniqueNote) {
                    v.unique_note(&j)?
                } else {
                    v.today(&j)?
                };
                self.refresh(cx);
                path
            };

            self.edit_note(path, w, cx);
            return Ok(());
        }
        let t = self
            .tabs
            .get(self.active)
            .ok_or("Сначала откройте заметку")?;
        if self.graph.is_some() || self.preview() {
            return Err("Перейдите в режим правки заметки".into());
        }
        if matches!(c, Cmd::Templates) {
            let mut paths = self.v.templates(j)?;
            paths.retain(|p| p != &t.n.path);
            if paths.is_empty() {
                return Err("Нет других шаблонов в выбранной папке".into());
            }
            // Flush preceding typing so autosave while the picker is open cannot invalidate its own target.
            if !self.sync(w, cx) {
                return Ok(());
            }
            let t = &self.tabs[self.active];
            self.start_picker(
                picker::Mode::Templates {
                    paths,
                    target: t.n.path.clone(),
                    revision: t.n.rev.clone(),
                },
                w,
                cx,
            );
            return Ok(());
        }
        if t.conflict.is_some() || self.v.changed(&t.n.path, &t.n.rev) {
            return Err("Заметка изменилась. Проверьте её перед вставкой".into());
        }
        let editor = t.e.read(cx);
        if editor.is_composing() || editor.selections().len() != 1 {
            return Err("Завершите ввод и оставьте один курсор".into());
        }
        let src = editor.value();
        let selection = editor.selected_range();
        let mut select = None;
        let text = match c {
            Cmd::InsertCallout => {
                let (replacement, range) = vault::wrap_callout(&src, selection.clone())?;
                select = Some(range);
                replacement
            }
            Cmd::Clock(time) => j.clock_text(time)?,
            Cmd::InsertTemplate(path, target, revision) => {
                if t.n.path != target || t.n.rev != revision {
                    return Err("Заметка изменилась. Откройте список шаблонов снова".into());
                }
                self.v.template_text(j, &path, &target)?
            }
            _ => return Ok(()),
        };
        vault::check_insertion(&src, selection.start, &text)?;
        t.e.update(cx, |e, cx| {
            e.focus(w, cx);
            e.replace(text, w, cx);
            if let Some(range) = select {
                e.set_selected_range(range, cx)
            }
        });
        self.status = "Вставлено · Ctrl+Z для отмены".into();
        self.checkpoint(cx);
        Ok(())
    }
}
