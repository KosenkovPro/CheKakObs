use super::*;

mod navigation;
pub(crate) use self::navigation::DailyAnchor;

pub(crate) struct TemplateReview {
    pub scroll: ScrollHandle,
    pub plan: vault::TemplateInsertion,
    pub list: Arc<TemplateList>,
}

pub(crate) struct TemplateList {
    paths: Vec<String>,
    pub target: String,
    revision: String,
    editor: EntityId,
    window: Option<AnyWindowHandle>,
    pub selections: Vec<(std::ops::Range<usize>, bool)>,
    settings: vault::Journal,
    session: std::sync::Weak<()>,
}

impl TemplateList {
    pub(crate) fn rows(&self, query: &str) -> Vec<(String, Cmd)> {
        vault::quick::ranked_paths(&self.paths, query)
            .into_iter()
            .map(|path| {
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                (
                    format!("{}   {dir}", name.strip_suffix(".md").unwrap_or(name)),
                    Cmd::InsertTemplate(
                        path.to_owned(),
                        self.target.clone(),
                        self.revision.clone(),
                    ),
                )
            })
            .collect()
    }
}

impl Desk {
    pub(super) fn module_available(&self, c: &Cmd) -> bool {
        // The same tab strip hosts local video even without the web viewer.
        match c {
            Cmd::WebTab(i) => self
                .web
                .items
                .get(*i)
                .is_some_and(|p| p.video.is_some() || self.workspace.web),
            Cmd::WebOp(op) => self
                .web
                .active
                .and_then(|i| self.web.items.get(i))
                .is_some_and(|p| {
                    if p.video.is_some() {
                        matches!(op, web::Op::Close | web::Op::Dock | web::Op::Pin)
                            || (p.is_video() && matches!(op, web::Op::Fullscreen))
                    } else {
                        self.workspace.web && !matches!(op, web::Op::Fullscreen)
                    }
                }),
            _ => c.disabled_module(&self.workspace).is_none(),
        }
    }
    pub(super) fn enabled(&self, c: &Cmd) -> bool {
        if !self.module_available(c) || !self.supports_view_command(c) {
            return false;
        }
        match c {
            Cmd::QuickMenu => self.active_tree_path().is_some(),
            Cmd::CloseSide(right) => self.can_close_tab_side(*right),
            Cmd::RefreshIndex => self.can_refresh_index(),
            Cmd::SearchRebuild(stop) => self.can_rebuild_search(*stop),
            Cmd::ToggleRibbon | Cmd::FocusRibbon => {
                self.file_host.is_none()
                    && self.graph_host.is_none()
                    && self.v.name().is_some()
                    && (matches!(c, Cmd::ToggleRibbon) || self.ribbon_entry().is_some())
            }
            Cmd::Split(_) if self.web.active.is_some() => self
                .web
                .active
                .and_then(|i| self.page_session_info(i))
                .is_some_and(|(info, _)| info["canSplit"] == true),
            Cmd::PanStack(right) => {
                self.is_stack(false) && self.main_links[0].stack_step(*right).is_some()
            }
            Cmd::CenterStack => {
                self.is_stack(false) && self.main_links[0].stack_anchor.get().is_some()
            }
            Cmd::LocalGraphWindow => {
                self.graph_host.is_none() && self.visible_note().is_some_and(|t| !t.opening)
            }
            _ if self.selected_link(false).is_some() && editor_menu::linked_action(c) => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self.selected_link(false).is_some_and(|link| {
                        link.editor().is_some()
                            && self.link_source(link.source).is_some_and(|t| {
                                !t.opening && t.conflict.is_none() && !t.picture_paste.pending()
                            })
                    })
            }
            Cmd::CursorLink(_) if self.selected_link(false).is_some() => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self.selected_link(false).is_some_and(|link| {
                        link.editor().is_some()
                            && self
                                .link_source(link.source)
                                .is_some_and(|t| !t.opening && t.conflict.is_none())
                    })
            }
            Cmd::NoteProperties => {
                self.visible_note()
                    .is_some_and(|t| !t.opening && t.popout.is_none())
                    && self.review.is_none()
                    && self.move_progress.is_none()
            }
            Cmd::RefreshReading => {
                self.preview()
                    && self.visible_note().is_some_and(|t| !t.opening)
                    && self.review.is_none()
                    && self.move_progress.is_none()
            }
            Cmd::Read if self.selected_link(false).is_some() => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self
                        .selected_link(false)
                        .and_then(|l| self.link_source(l.source))
                        .is_some_and(|t| !t.opening)
            }
            Cmd::Read => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self.visible_note().is_some_and(|t| !t.opening)
            }
            Cmd::Pin => {
                self.graph.is_some()
                    || self.web.active.is_some()
                    || self.active_file_path().is_some()
                    || self.selected_link(false).is_some()
                    || self.visible_note().is_some()
            }
            Cmd::LinkedTab | Cmd::LinkedPopout => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && (self.selected_link(false).is_some()
                        || (!self.special_view()
                            && self.active_file_path().is_none()
                            && self.graph.is_none()
                            && self.tabs.get(self.active).is_some_and(|t| !t.opening)))
            }
            Cmd::FindTabs | Cmd::RecentTabs => {
                self.v.name().is_some() && self.review.is_none() && self.move_progress.is_none()
            }
            Cmd::SyncScroll => self.can_sync_scroll(),
            Cmd::CycleLeft(_) => self.can_cycle_left(),
            Cmd::CycleRight(_) => self.can_cycle_right(),
            Cmd::LoadLayout(name) => self.can_switch_layout(name),
            Cmd::NewBase => self.v.name().is_some(),
            Cmd::FoldAll(_)
            | Cmd::ToggleFold
            | Cmd::FoldCursor(_)
            | Cmd::FoldBranch(_)
            | Cmd::FoldLevel(_)
                if self.selected_link(false).is_some() =>
            {
                self.enabled(&Cmd::GoToLine)
            }
            Cmd::FoldAll(_)
            | Cmd::ToggleFold
            | Cmd::FoldCursor(_)
            | Cmd::FoldBranch(_)
            | Cmd::FoldLevel(_) => {
                self.graph.is_none()
                    && !self.special_view()
                    && self.empty_index().is_none()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.popout.is_none() && !t.opening)
                    && (!self.preview()
                        || (matches!(c, Cmd::FoldAll(_) | Cmd::FoldLevel(_))
                            && self.page.iter().any(|r| {
                                r.layout.fold_end.is_some()
                                    || r.callout.as_ref().is_some_and(|c| c.fold.is_some())
                            })))
            }
            Cmd::Rename | Cmd::MoveCurrent if self.selected_link(false).is_some() => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self
                        .visible_note()
                        .is_some_and(|t| !t.opening && t.conflict.is_none())
            }
            Cmd::MoveCurrent => {
                self.graph.is_none()
                    && !self.special_view()
                    && self.empty_index().is_none()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.popout.is_none())
            }
            Cmd::GoToLine | Cmd::GoToHeading | Cmd::GoToBlock
                if self.selected_link(false).is_none() && self.preview() =>
            {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self
                        .visible_note()
                        .is_some_and(|t| t.reading && t.popout.is_none() && !t.opening)
            }
            Cmd::CursorTag(_)
            | Cmd::GoToLine
            | Cmd::GoToHeading
            | Cmd::GoToBlock
            | Cmd::CycleCursor(_) => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self.visible_note().is_some_and(|t| !t.opening)
                    && self
                        .selected_link(false)
                        .map_or_else(|| !self.preview(), |l| l.editor().is_some())
            }
            Cmd::Pdf(key) => self.pdf_command_enabled(key),
            Cmd::FindInNote(false) if self.pdf.active.is_some() => self.pdf_command_enabled("find"),
            Cmd::FindInNote(false) if self.active_web_find_page().is_some() => {
                self.review.is_none() && self.move_progress.is_none()
            }
            Cmd::FindInNote(false) if self.selected_link(false).is_some() => {
                self.review.is_none()
                    && self.move_progress.is_none()
                    && self.selected_link(false).is_some_and(|link| {
                        link.editor().is_some()
                            && self
                                .link_source(link.source)
                                .is_some_and(|t| !t.opening && t.conflict.is_none())
                    })
            }
            Cmd::FindInNote(replace) => {
                (!replace || !self.preview())
                    && !self.special_view()
                    && self.review.is_none()
                    && self.move_progress.is_none()
                    && self
                        .visible_note()
                        .is_some_and(|t| !t.opening && t.conflict.is_none())
            }
            Cmd::OpenExternal => self.visible_note().is_some(),
            Cmd::CopyUri | Cmd::CopyObsidianUri | Cmd::CopyVaultPath | Cmd::CopyNoteLink => {
                self.reference_path().is_some()
            }
            Cmd::ExportNote => {
                self.graph.is_none()
                    && !self.special_view()
                    && self.review.is_none()
                    && self.tabs.get(self.active).is_some_and(|t| !t.opening)
            }
            Cmd::SwitchTheme => true,
            Cmd::ThemeMode(mode) => settings::Scheme::current(&self.appearance) != *mode,
            Cmd::InterfaceZoom(step) => {
                self.main_caption.is_some()
                    && self.appearance.zoom_step(*step) != self.appearance.interface_zoom()
            }
            Cmd::FontLarger => self.appearance.note_font() < 32,
            Cmd::FontSmaller => self.appearance.note_font() > 10,
            Cmd::FontReset => self.appearance.manual_font().is_some(),
            Cmd::ToggleTitle
            | Cmd::ToggleHeader
            | Cmd::ToggleWidth
            | Cmd::ToggleSpellcheck
            | Cmd::ToggleDefaultView => self.v.name().is_some(),
            Cmd::DefaultEditorMode => self
                .visible_note()
                .is_some_and(|t| !t.opening && t.conflict.is_none() && t.live_override.is_some()),
            Cmd::ToggleSourceMode => self
                .visible_note()
                .is_some_and(|t| !t.opening && t.conflict.is_none()),
            Cmd::LinkedBacklinks if self.selected_link(false).is_some() => {
                self.visible_note().is_some_and(|t| !t.opening)
            }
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
            Cmd::BalanceGroups | Cmd::RotateGroups => self.split.is_some() && !self.group_zoomed(),
            Cmd::ToggleGroupZoom | Cmd::NextGroup | Cmd::PreviousGroup => self.split.is_some(),
            Cmd::FocusGroup(direction) => self.adjacent_group(*direction).is_some(),
            Cmd::Spread(_) => self.active_file_path().is_some() && self.split.is_none(),
            Cmd::LocalLinkHistory(undo) => {
                !self.preview()
                    && self.graph.is_none()
                    && self.review.is_none()
                    && self.visible_note().is_some_and(|t| {
                        t.popout.is_none()
                            && !t.opening
                            && t.conflict.is_none()
                            && self.wiki.pairs.get(&t.e.entity_id()).is_some_and(|pairs| {
                                pairs.iter().any(|(key, pair)| {
                                    key.strong_count() > 0 && pair.applied() == *undo
                                })
                            })
                    })
            }
            Cmd::VisitFootnote
            | Cmd::InsertCallout
            | Cmd::InsertToken(_)
            | Cmd::Callout(_)
            | Cmd::ToggleComment
            | Cmd::ToggleFence
            | Cmd::InsertMath(_)
            | Cmd::InsertToc
            | Cmd::InsertMermaid
            | Cmd::InsertQuery
            | Cmd::InsertBaseBlock
            | Cmd::CopyBlockLink(_)
            | Cmd::CopyFragmentUri(..)
            | Cmd::CursorLink(_)
            | Cmd::PasteClipboard
            | Cmd::PastePicture
            | Cmd::AttachFile
            | Cmd::PasteText(_)
            | Cmd::PasteHtml
            | Cmd::ResizeImage(_)
            | Cmd::ToggleEmbed
            | Cmd::EditCaption
            | Cmd::RemoveAlias
            | Cmd::SelectLink
            | Cmd::InlineJump(_)
            | Cmd::EditLink
            | Cmd::RemoveLink
            | Cmd::Occurrence(_)
            | Cmd::CursorVertical(_)
            | Cmd::SelectionHistory(_)
            | Cmd::ReorderLines(_)
            | Cmd::ChangeCase(_)
            | Cmd::IndentLines(_)
            | Cmd::Tasks(_)
            | Cmd::FindSelection
            | Cmd::FindBody
            | Cmd::SelectionClipboard(_)
            | Cmd::LineClipboard(_)
            | Cmd::PasteLines
            | Cmd::ListEdit(_)
            | Cmd::Section(_)
            | Cmd::Surround(_)
            | Cmd::CodeLanguage
            | Cmd::CopySection
            | Cmd::CopySectionBody
            | Cmd::CopyCodeBlock
            | Cmd::SelectCodeBlock
            | Cmd::InsertFootnote(_)
            | Cmd::ConvertFootnote(_)
            | Cmd::RenameHeading(_)
            | Cmd::DefineFootnote
            | Cmd::FootnoteLabels
            | Cmd::RenameFootnote(_)
            | Cmd::Format(_)
            | Cmd::Lines(_)
            | Cmd::Table(_)
            | Cmd::Cells(_) => !self.tabs.is_empty() && !self.preview() && self.graph.is_none(),
            Cmd::RenameHeadingAcrossNotes => {
                self.workspace.composer
                    && !self.tabs.is_empty()
                    && !self.preview()
                    && self.graph.is_none()
                    && !self.special_view()
            }
            Cmd::Compose(extract) => {
                self.workspace.composer
                    && !self.tabs.is_empty()
                    && self.graph.is_none()
                    && (!extract || !self.preview())
            }
            Cmd::Pair => self.workspace.pairing && self.v.name().is_some(),
            Cmd::Extension(id, command) => self.extension_action(id, command).is_some(),
            Cmd::ReviewProposal => {
                !self.tabs.is_empty()
                    && !self.preview()
                    && self.graph.is_none()
                    && self.proposal.is_none()
            }
            Cmd::ImportClip => self.v.name().is_some(),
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
            Cmd::PauseRecording(pause) => self.audio.can_pause_recording(*pause),
            Cmd::StopRecording | Cmd::CancelRecording => self.audio.busy() && !self.audio.saving,
            Cmd::CopyAudioTime => self.audio.can_copy_time(),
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
            Cmd::Bookmarks
            | Cmd::NewMarkGroup
            | Cmd::ManageMark(_)
            | Cmd::MarkFile(_)
            | Cmd::ToggleMark(_)
            | Cmd::VisitMark(_) => self.workspace.bookmarks_enabled,
            Cmd::MarkSearch => self.workspace.bookmarks_enabled && !self.term.trim().is_empty(),
            Cmd::Bookmark => self.can_mark_tab(),
            Cmd::SelectTreeFiles => {
                self.left
                    && !self.bookmarks
                    && !self.search_open
                    && self.workspace.files_enabled
                    && self.term.is_empty()
                    && self.paths.iter().any(|p| !p.ends_with('/'))
            }
            Cmd::CopyTreeLinks => {
                !self.selection.files.is_empty()
                    && self
                        .selection
                        .files
                        .iter()
                        .all(|p| self.v.visible_file(p, &self.collapsed))
            }
            Cmd::MoveTreeFiles => {
                self.can_move_tree()
                    && !self.selection.files.is_empty()
                    && self
                        .selection
                        .files
                        .iter()
                        .all(|p| self.v.contains_note(p) || self.v.movable_entry(p))
            }
            Cmd::CopyTreePaths | Cmd::ClearSelection => !self.selection.files.is_empty(),
            Cmd::MarkSelection => {
                self.workspace.bookmarks_enabled
                    && !self.selection.files.is_empty()
                    && !self.selection.files.iter().any(|p| self.v.is_other_file(p))
            }
            Cmd::MarkTabs => self.can_mark_group(None),
            Cmd::MarkCursor(_) => self.can_mark_cursor(),
            _ => true,
        }
    }
    pub(super) fn journal_path(
        &mut self,
        cmd: &Cmd,
        current: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<String> {
        if self.v.name().is_none() {
            return Err("Сначала откройте папку".into());
        }
        let j = &self.workspace.journal;
        match cmd {
            Cmd::RandomNote => return self.v.random_note(j),
            Cmd::New | Cmd::Today | Cmd::UniqueNote => {}
            _ => return Err("Неизвестная команда заметки".into()),
        }
        if !self.sync(w, cx) {
            return Err(self.status.clone());
        }
        let v = Arc::make_mut(&mut self.v);
        let path = if matches!(cmd, Cmd::New) {
            v.untitled_localized(
                &self.workspace.new_note_folder,
                current,
                self.appearance.language,
            )?
        } else if matches!(cmd, Cmd::UniqueNote) {
            v.unique_note(&self.workspace.journal)?
        } else {
            v.today(&self.workspace.journal)?
        };
        self.refresh(cx);
        Ok(path)
    }

    // Called once after restoring panes and checking both recovery journals.
    // Avoid the interactive command's sync step: startup must not save other tabs.
    pub(super) fn open_startup_daily(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.layout_error.is_some()
            || self.move_log.is_some()
            || self
                .split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, p)| p))
                .any(|p| p.mirror.read(cx).is_composing())
            || self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|t| t.e.read(cx).is_composing() || t.e.read(cx).value().as_str() != t.n.text)
        {
            return;
        }
        let journal = &self.workspace.journal;
        if !journal.daily || !journal.autorun {
            return;
        }
        match Arc::make_mut(&mut self.v).today(journal) {
            Ok(path) => {
                self.refresh(cx);
                self.navigate(path, w, cx);
            }
            Err(error) => {
                let message = self.appearance.language.text(
                    "Не удалось открыть сегодняшнюю заметку",
                    "Could not open today's note",
                );
                self.status = format!("{message} · {error}");
            }
        }
        cx.notify();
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
        if matches!(
            c,
            Cmd::RandomNote | Cmd::UniqueNote | Cmd::Today | Cmd::Nearby(_)
        ) {
            let origin = if let Some(link) = self.selected_link(false) {
                Some(link.path(self).to_owned())
            } else if self.special_view() || self.graph.is_some() || self.empty_index().is_some() {
                None
            } else {
                self.tabs.get(self.active).map(|t| t.n.path.clone())
            };
            if let Cmd::Nearby(next) = c {
                self.nearby_command(origin, next, w, cx);
                return Ok(());
            }
            let path = self.journal_path(&c, origin.as_deref(), w, cx)?;
            if matches!(c, Cmd::RandomNote) {
                self.navigate(path, w, cx);
            } else {
                self.edit_note(path, w, cx);
            }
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
            let list = self.template_list(t.e.entity_id(), None, w, cx)?;
            self.start_picker(picker::Mode::Templates { list }, w, cx);
            return Ok(());
        }
        if let Cmd::Clock(time) = c {
            return self.insert_clock(t.e.entity_id(), time, w, cx);
        }
        match c {
            Cmd::InsertTemplate(path, target, revision) => {
                let Some(picker::Mode::Templates { list }) = self.picker.as_ref().map(|p| &p.mode)
                else {
                    return Err("Откройте список шаблонов снова".into());
                };
                if list.target != target || list.revision != revision {
                    return Err("Заметка изменилась. Откройте список шаблонов снова".into());
                }
                self.pick_main_template(&path, false, w, cx)
            }
            _ => Ok(()),
        }
    }
    pub(super) fn insert_clock(
        &mut self,
        id: EntityId,
        time: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.journal.templates
            || self.move_progress.is_some()
            || self.review.is_some()
        {
            return Err("Вставка даты или времени сейчас недоступна".into());
        }
        let t = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id && !t.opening)
            .ok_or("Откройте заметку")?;
        if t.popout
            .is_some_and(|h| h.window_id() != w.window_handle().window_id())
        {
            return Err("Редактор перемещён в другое окно".into());
        }
        if t.conflict.is_some() || self.pending_save.as_ref().is_some_and(|p| p.contains(id)) {
            return Err("Заметка изменилась. Проверьте её перед вставкой".into());
        }
        let editor = t.e.read(cx);
        if editor.is_composing() || !editor.is_editable() {
            return Err("Завершите ввод в доступной для правки заметке".into());
        }
        let src = editor.value();
        let edit = self
            .workspace
            .journal
            .plan_clock(time, &src, &editor.selections())?;
        let target = t.e.clone();
        {
            let verify = self.v.guard_journal_edit(&t.n, None)?;
            apply_insertion(t, &src, &edit, &verify, w, cx)?;
        }
        self.preview_draft(&target, cx);
        self.status = crate::hotkeys::display_chord(
            self.appearance
                .language
                .text("Вставлено · Ctrl+Z для отмены", "Inserted · Ctrl+Z to undo"),
        );
        self.checkpoint(cx);
        Ok(())
    }
}

impl Desk {
    pub(crate) fn pick_main_template(
        &mut self,
        path: &str,
        preview: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let p = self
            .picker
            .as_ref()
            .ok_or("Откройте список шаблонов снова")?;
        let picker::Mode::Templates { list } = &p.mode else {
            return Err("Откройте список шаблонов снова".into());
        };
        if p.template.is_some()
            || p.input.read(cx).is_composing()
            || p.tab_input_pending(cx)
            || !p.rows.iter().any(
                |(_, cmd)| matches!(cmd, Cmd::InsertTemplate(candidate,..) if candidate == path),
            )
        {
            return Err("Выберите шаблон снова".into());
        }
        let review = self.prepare_template(list, path, w, cx)?;
        if preview || review.plan.preview.is_some() {
            self.check_template_source(&review.plan, cx)?;
            let p = self
                .picker
                .as_mut()
                .ok_or("Откройте список шаблонов снова")?;
            p.template = Some(review);
            p.rows.clear();
            p.error.clear();
            p.index = 0;
            cx.notify();
            return Ok(());
        }
        self.insert_reviewed_template(&review, w, cx)
    }

    pub(super) fn confirm_template(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.picker.as_ref().and_then(|p| p.template.clone()) else {
            return;
        };
        if let Err(message) = self.insert_reviewed_template(&review, w, cx)
            && let Some(p) = &mut self.picker
        {
            p.error = message;
            cx.notify();
        }
    }

    pub(crate) fn template_list(
        &mut self,
        editor: EntityId,
        window: Option<AnyWindowHandle>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<Arc<TemplateList>> {
        let t = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == editor && t.popout == window)
            .ok_or("Редактор перемещён в другое окно")?;
        let e = t.e.read(cx);
        if !self.workspace.journal.templates
            || self.review.is_some()
            || self.move_progress.is_some()
            || t.opening
            || t.conflict.is_some()
            || !e.is_editable()
            || e.is_composing()
        {
            return Err("Завершите ввод в доступной для правки заметке".into());
        }
        let selections = e.selections();
        let text = e.value();
        let target = t.n.path.clone();
        let mut paths = self.v.templates(&self.workspace.journal)?;
        paths.retain(|p| p != &target);
        if paths.is_empty() {
            return Err("Нет других шаблонов в выбранной папке".into());
        }
        if !self.sync(main, cx) {
            return Err(self.status.clone());
        }
        let t = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == editor && t.n.path == target && t.popout == window)
            .ok_or("Редактор перемещён в другое окно")?;
        if t.n.text != text.as_ref() || self.v.changed(&target, &t.n.rev) {
            return Err("Заметка изменилась. Откройте список шаблонов снова".into());
        }
        Ok(Arc::new(TemplateList {
            paths,
            target,
            editor,
            window,
            selections,
            revision: t.n.rev.clone(),
            settings: self.workspace.journal.clone(),
            session: Arc::downgrade(&self.vault_session),
        }))
    }

    fn template_target(&self, list: &TemplateList, w: &Window, cx: &App) -> vault::Result<&Tab> {
        let t = match list.window {
            Some(h)
                if h == w.window_handle()
                    && self.has_window(h)
                    && !self.window_slides.contains_key(&h.window_id())
                    && !self
                        .window_blanks
                        .get(&h.window_id())
                        .is_some_and(|b| b.contains(&true)) =>
            {
                self.window_tab(h)
            }
            None if !self.preview() && !self.special_view() && self.graph.is_none() => {
                self.tabs.get(self.active)
            }
            _ => None,
        }
        .ok_or("Вернитесь в исходную вкладку и выберите шаблон снова")?;
        let e = t.e.read(cx);
        if !list.session.ptr_eq(&Arc::downgrade(&self.vault_session))
            || self.workspace.journal != list.settings
            || !self.workspace.journal.templates
            || self.review.is_some()
            || self.move_progress.is_some()
            || t.e.entity_id() != list.editor
            || t.popout != list.window
            || t.n.path != list.target
            || t.n.rev != list.revision
            || t.opening
            || t.conflict.is_some()
            || !e.is_editable()
            || e.is_composing()
            || self
                .pending_save
                .as_ref()
                .is_some_and(|p| p.contains(list.editor))
            || t.committed_dirty(cx)
            || e.selections() != list.selections
        {
            return Err(
                "Заметка, выделение или настройки изменились. Выберите шаблон снова".into(),
            );
        }
        Ok(t)
    }

    pub(crate) fn check_template_source(
        &self,
        plan: &vault::TemplateInsertion,
        cx: &App,
    ) -> vault::Result<()> {
        plan.ensure_current()?;
        if self.v.changed(&plan.path, &plan.revision) {
            return Err("Шаблон изменился. Проверьте его и откройте список снова".into());
        }
        self.check_template_editor(&plan.path, &plan.revision, cx)
    }

    pub(crate) fn check_template_editor(
        &self,
        path: &str,
        revision: &str,
        cx: &App,
    ) -> vault::Result<()> {
        if self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .any(|tab| {
                tab.n.path == path
                    && (tab.opening
                        || tab.n.rev != revision
                        || tab.conflict.is_some()
                        || tab.e.read(cx).is_composing()
                        || tab.e.read(cx).value().as_ref() != tab.n.text
                        || self
                            .pending_save
                            .as_ref()
                            .is_some_and(|p| p.contains(tab.e.entity_id())))
            })
        {
            return Err(format!(
                "Завершите правку шаблона и повторите предпросмотр · {path}"
            ));
        }
        Ok(())
    }

    pub(crate) fn prepare_template(
        &self,
        list: &Arc<TemplateList>,
        path: &str,
        w: &Window,
        cx: &App,
    ) -> vault::Result<std::rc::Rc<TemplateReview>> {
        let t = self.template_target(list, w, cx)?;
        if !list.paths.iter().any(|p| p == path) || !self.v.contains_note(path) {
            return Err("Шаблон больше не доступен".into());
        }
        if self.v.changed(&t.n.path, &t.n.rev) {
            return Err("Заметка изменилась. Откройте список шаблонов снова".into());
        }
        let plan = self.v.plan_template_many(
            &list.settings,
            path,
            &list.target,
            &t.n.text,
            &list.selections,
        )?;
        Ok(std::rc::Rc::new(TemplateReview {
            scroll: ScrollHandle::new(),
            plan,
            list: list.clone(),
        }))
    }

    pub(crate) fn insert_reviewed_template(
        &mut self,
        review: &TemplateReview,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let t = self.template_target(&review.list, w, cx)?;
        let plan = &review.plan;
        self.check_template_editor(&plan.path, &plan.revision, cx)?;
        let editor = t.e.clone();
        {
            let verify = self.v.guard_journal_edit(&t.n, Some(plan))?;
            apply_insertion(t, &t.n.text, &plan.edit, &verify, w, cx)?;
        }
        if review.list.window.is_none() {
            self.dismiss_picker(w, cx);
        }
        self.preview_draft(&editor, cx);
        self.status = crate::hotkeys::display_chord(self.appearance.language.text(
            "Шаблон вставлен · Ctrl+Z для отмены",
            "Template inserted · Ctrl+Z to undo",
        ));
        self.checkpoint(cx);
        cx.notify();
        Ok(())
    }
}

fn apply_insertion(
    t: &Tab,
    src: &str,
    edit: &vault::FormatEdit,
    verify: &impl Fn() -> vault::Result<()>,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<()> {
    let mut candidate = src.to_owned();
    candidate.replace_range(edit.range.clone(), &edit.text);
    t.n.encoded(&candidate)?;
    t.e.update(cx, |field, cx| {
        if field.value().as_ref() != src || !field.can_replace_exact_range(&edit.range) {
            return Err("Редактор или текст заметки изменился".into());
        }
        verify()?;
        field.focus(w, cx);
        if candidate == src {
            field.set_selections(edit.selections.clone(), cx);
        } else if !field.replace_exact_selection_edit(
            edit.range.clone(),
            edit.text.clone(),
            edit.selections.clone(),
            w,
            cx,
        ) {
            return Err("Редактор отклонил вставку".into());
        }
        Ok(())
    })
}
