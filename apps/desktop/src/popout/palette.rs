use super::*;

pub(super) enum Source {
    Palette,
    Status,
    Key(bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Editor(EntityId),
    Blank(usize),
}

impl Target {
    pub(super) fn navigation_editor(
        self,
        d: &Desk,
        h: AnyWindowHandle,
        cx: &App,
    ) -> Option<Entity<EditorState>> {
        match self {
            Self::Editor(id) => d
                .window_tab(h)
                .filter(|t| t.e.entity_id() == id && !t.opening)
                .map(|t| t.e.clone()),
            Self::Blank(i) => d
                .linked_input(d.linked_tab(h, i)?.as_ref(), cx)
                .ok()
                .map(|(_, e)| e),
        }
    }
    pub(super) fn current(d: &Desk, h: AnyWindowHandle) -> Option<Self> {
        if let Some(i) = d
            .window_blanks
            .get(&h.window_id())
            .and_then(|b| b.iter().position(|v| *v))
        {
            return Some(Self::Blank(i));
        }
        d.window_tab(h).map(|t| Self::Editor(t.e.entity_id()))
    }

    pub(super) fn note(self, d: &Desk, h: AnyWindowHandle) -> Option<(&Tab, Option<u64>)> {
        match self {
            Self::Editor(id) => d
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == id && t.in_window(h))
                .map(|t| (t, None)),
            Self::Blank(i) => {
                let link = d.linked_tab(h, i)?;
                Some((d.link_source(link.source)?, Some(link.visit_id)))
            }
        }
    }

    fn command_view(
        self,
        d: &Desk,
        h: AnyWindowHandle,
        reading: bool,
        navigation: bool,
    ) -> hotkeys::CommandView {
        let view = match self {
            Self::Blank(i) => d
                .linked_tab(h, i)
                .map(|l| hotkeys::CommandView::linked(l.pinned.get())),
            Self::Editor(_) => self
                .note(d, h)
                .map(|(t, _)| hotkeys::CommandView::note(t.pinned, reading)),
        };
        let stacked = d
            .window_rows
            .get(&h.window_id())
            .is_some_and(|row| row.stacked);
        view.unwrap_or_default()
            .window(stacked, d.workspace.sync_scroll)
            .sidebars(
                navigation,
                d.window_mentions
                    .get(&h.window_id())
                    .is_some_and(|r| r.visible),
            )
    }

    fn accepts(self, d: &Desk, h: AnyWindowHandle, cmd: &Cmd, cx: &App, count: usize) -> bool {
        if !d.module_available(cmd) || d.move_progress.is_some() {
            return false;
        }
        match cmd {
            Cmd::Extension(id, command) => {
                let Some(action) = d.package_builtin(id, command) else {
                    return false;
                };
                if d.mcp_dialog_except_picker() || d.picker.is_some() || d.review.is_some() {
                    return false;
                }
                match action {
                    Cmd::PackageView(..) => false,
                    Cmd::Open(_) => self.note(d, h).is_some() && !d.jump_busy(cx),
                    Cmd::VisitMark(vault::Bookmark::Search { .. }) => d.workspace.search_enabled,
                    _ => self.accepts(d, h, &action, cx, count),
                }
            }
            Cmd::Menu => true,
            Cmd::ExportNote => {
                !d.mcp_dialog_open()
                    && !d.jump_busy(cx)
                    && d.review.is_none()
                    && !d.recovery_in_progress()
                    && !d.window_slides.contains_key(&h.window_id())
                    && self
                        .note(d, h)
                        .is_some_and(|(t, _)| !t.opening && !t.e.read(cx).is_composing())
            }
            Cmd::DailyDate => {
                d.workspace.journal.daily
                    && d.v.name().is_some()
                    && !d.mcp_dialog_open()
                    && !d.jump_busy(cx)
                    && !d.recovery_in_progress()
                    && !d.window_slides.contains_key(&h.window_id())
                    && self
                        .note(d, h)
                        .is_none_or(|(t, _)| !t.opening && !t.e.read(cx).is_composing())
            }
            Cmd::FindTabs | Cmd::RecentTabs => {
                d.picker.is_none() && d.manager.is_none() && d.enabled(cmd)
            }
            Cmd::PanStack(right) => {
                d.review.is_none()
                    && d.window_rows
                        .get(&h.window_id())
                        .is_some_and(|row| row.stacked && row.stack_step(*right).is_some())
            }
            Cmd::CenterStack => {
                d.review.is_none()
                    && d.window_rows
                        .get(&h.window_id())
                        .is_some_and(|row| row.stacked && row.stack_anchor.get().is_some())
            }
            Cmd::Stack => d.window_rows.contains_key(&h.window_id()) && d.review.is_none(),
            Cmd::SyncScroll => d.can_sync_scroll() && d.review.is_none(),
            Cmd::Layouts | Cmd::LoadLayout(_) => {
                d.manager.is_none()
                    && d.picker.is_none()
                    && d.file_host.is_none()
                    && d.review.is_none()
                    && d.deleting.is_none()
                    && d.rename.is_none()
                    && d.mark_edit.is_none()
                    && d.proposal.is_none()
                    && d.pairing.is_none()
                    && d.publish.is_none()
                    && d.clip.is_none()
                    && d.slides.is_none()
                    && match cmd {
                        Cmd::LoadLayout(name) => d.can_switch_layout(name),
                        _ => d.v.name().is_some(),
                    }
            }
            Cmd::Tags => d.review.is_none(),
            Cmd::ToggleLeft | Cmd::CycleLeft(_) => {
                !d.window_left_keys().is_empty() && d.review.is_none()
            }
            Cmd::ToggleRight => d.has_rail() && d.review.is_none(),
            Cmd::CycleRight(_) => d.can_cycle_rail(h) && d.review.is_none(),
            Cmd::Backlinks
            | Cmd::Unlinked
            | Cmd::History
            | Cmd::LinkedBacklinks
            | Cmd::Outgoing
            | Cmd::Properties
            | Cmd::AllProperties
            | Cmd::Footnotes
            | Cmd::Outline => {
                d.review.is_none()
                    && self
                        .note(d, h)
                        .is_some_and(|(t, _)| !t.opening && !t.e.read(cx).is_composing())
            }
            Cmd::LinkedTab => {
                d.review.is_none()
                    && self
                        .note(d, h)
                        .is_some_and(|(t, _)| !t.opening && !t.e.read(cx).is_composing())
            }
            Cmd::FontLarger
            | Cmd::FontSmaller
            | Cmd::FontReset
            | Cmd::RefreshIndex
            | Cmd::SearchRebuild(_)
            | Cmd::InterfaceZoom(_)
            | Cmd::ToggleSpellcheck
            | Cmd::ToggleDefaultView
            | Cmd::SwitchTheme
            | Cmd::ThemeMode(_) => {
                d.enabled(cmd)
                    && d.review.is_none()
                    && d.picker.is_none()
                    && d.rename.is_none()
                    && d.deleting.is_none()
                    && d.file_host.is_none()
            }
            Cmd::Settings | Cmd::Graph(false) => {
                d.review.is_none()
                    && d.picker.is_none()
                    && d.rename.is_none()
                    && d.deleting.is_none()
                    && d.file_host.is_none()
            }
            _ if note_path::NotePath::handles(cmd) => {
                d.review.is_none()
                    && d.rename.is_none()
                    && d.picker.is_none()
                    && d.deleting.is_none()
                    && d.file_host.is_none()
                    && self.note(d, h).is_some_and(|(t, _)| {
                        !t.opening
                            && !t.e.read(cx).is_composing()
                            && (!matches!(cmd, Cmd::DefaultEditorMode) || t.live_override.is_some())
                            && (!matches!(
                                cmd,
                                Cmd::Rename
                                    | Cmd::MoveCurrent
                                    | Cmd::ToggleSourceMode
                                    | Cmd::DefaultEditorMode
                            ) || t.conflict.is_none())
                    })
            }
            Cmd::CopyAudioTime => d.audio.can_copy_time(),
            Cmd::PausePlayback | Cmd::StopPlayback => d.audio.playing(),
            Cmd::PauseRecording(pause) => d.audio.can_pause_recording(*pause),
            Cmd::StopRecording | Cmd::CancelRecording => d.audio.busy() && !d.audio.saving,
            Cmd::RecoverRecording => {
                d.workspace.recorder && !d.audio.busy() && d.v.name().is_some()
            }
            Cmd::NewTab | Cmd::Close | Cmd::CloseWindow | Cmd::Reopen => true,
            Cmd::FilesPane => d.workspace.files_enabled && d.review.is_none(),
            Cmd::Search => true,
            Cmd::Bookmarks => d.workspace.bookmarks_enabled,
            Cmd::Bookmark => {
                d.workspace.bookmarks_enabled
                    && d.mark_edit.is_none()
                    && self.note(d, h).is_some_and(|(t, _)| !t.opening)
            }
            Cmd::MarkCursor(_) => {
                d.workspace.bookmarks_enabled
                    && d.mark_edit.is_none()
                    && self
                        .note(d, h)
                        .is_some_and(|(t, _)| !t.opening && t.conflict.is_none())
                    && self
                        .navigation_editor(d, h, cx)
                        .is_some_and(|e| !e.read(cx).is_composing())
            }
            Cmd::MarkTabs => d.can_mark_group(Some(h)),
            Cmd::New | Cmd::RandomNote | Cmd::Today | Cmd::Nearby(_) | Cmd::UniqueNote => {
                let j = &d.workspace.journal;
                let enabled = match cmd {
                    Cmd::New => true,
                    Cmd::RandomNote => j.random,
                    Cmd::UniqueNote => j.unique,
                    _ => j.daily,
                };
                enabled
                    && d.v.name().is_some()
                    && d.picker.is_none()
                    && d.review.is_none()
                    && d.rename.is_none()
                    && d.deleting.is_none()
                    && d.manager.is_none()
                    && self
                        .note(d, h)
                        .is_none_or(|(t, _)| !t.opening && !t.e.read(cx).is_composing())
            }
            Cmd::Quick => d.workspace.quick_switcher,
            Cmd::QuickMenu => {
                d.workspace.quick_switcher
                    && d.picker.is_none()
                    && self
                        .note(d, h)
                        .is_some_and(|(t, _)| !t.opening && !t.e.read(cx).is_composing())
            }
            _ if matches!(self, Self::Blank(_)) && editor_menu::linked_action(cmd) => {
                matches!(self, Self::Blank(i) if d.linked_tab(h, i).is_some_and(|link|
                    link.editor().is_some_and(|e| !e.read(cx).is_composing())
                    && d.link_source(link.source).is_some_and(|t|
                        !t.picture_paste.pending() && !t.opening
                        && t.conflict.is_none() && !t.e.read(cx).is_composing())))
                    && !d.mcp_dialog_open()
            }
            Cmd::CursorTag(_)
            | Cmd::GoToLine
            | Cmd::GoToHeading
            | Cmd::GoToBlock
            | Cmd::FoldAll(_)
            | Cmd::ToggleFold
            | Cmd::FoldCursor(_)
            | Cmd::FoldBranch(_)
            | Cmd::FoldLevel(_)
            | Cmd::FindInNote(false)
            | Cmd::CursorLink(_)
            | Cmd::GoBack
            | Cmd::GoForward
                if matches!(self, Self::Blank(_)) =>
            {
                matches!(self,Self::Blank(i) if d.linked_tab(h,i).is_some_and(|l| d.linked_input(&l,cx).is_ok()))
                    && d.review.is_none()
            }
            Cmd::Read | Cmd::Pin | Cmd::LinkedPopout if matches!(self, Self::Blank(_)) => {
                matches!(self,Self::Blank(i) if d.linked_tab(h,i).is_some()) && d.review.is_none()
            }
            Cmd::CloseOthers => {
                count > 1
                    && d.review.is_none()
                    && closed::group::available(d, h, self, tab_search::Side::Others)
            }
            Cmd::CloseSide(right) => {
                count > 1
                    && d.review.is_none()
                    && closed::group::available(d, h, self, tab_search::Side::direction(*right))
            }
            Cmd::Cycle(_) => count > 1,
            Cmd::TabNumber(n) => *n == 9 || *n <= count,
            _ => {
                let Self::Editor(id) = self else { return false };
                let Some(t) = d
                    .tabs
                    .iter()
                    .find(|t| t.e.entity_id() == id && t.in_window(h))
                else {
                    return false;
                };
                if t.opening || t.e.read(cx).is_composing() {
                    return false;
                }
                match cmd {
                    Cmd::CursorTag(_)
                    | Cmd::GoToLine
                    | Cmd::GoToHeading
                    | Cmd::GoToBlock
                    | Cmd::FoldAll(_)
                    | Cmd::ToggleFold
                    | Cmd::FoldCursor(_)
                    | Cmd::FoldBranch(_)
                    | Cmd::FoldLevel(_) => d.review.is_none(),
                    Cmd::FindInNote(replace) => {
                        d.review.is_none()
                            && t.conflict.is_none()
                            && (!replace || t.e.read(cx).is_replaceable())
                    }
                    Cmd::NoteProperties => d.workspace.properties && d.review.is_none(),
                    Cmd::AddProperty => {
                        d.workspace.properties
                            && d.review.is_none()
                            && t.conflict.is_none()
                            && t.e.read(cx).is_editable()
                    }
                    Cmd::GoBack | Cmd::GoForward | Cmd::RefreshReading => d.review.is_none(),
                    Cmd::Read | Cmd::Pin | Cmd::LinkedPopout | Cmd::CursorLink(_) => true,
                    Cmd::StartRecording => {
                        d.workspace.recorder
                            && !d.audio.busy()
                            && t.conflict.is_none()
                            && t.e.read(cx).is_editable()
                            && d.review.is_none()
                    }
                    Cmd::Slides => {
                        d.workspace.slides
                            && !d.audio.busy()
                            && t.conflict.is_none()
                            && d.review.is_none()
                    }
                    Cmd::Save => t.conflict.is_none(),
                    Cmd::Templates | Cmd::Clock(_) => {
                        d.workspace.journal.templates
                            && t.conflict.is_none()
                            && d.review.is_none()
                            && !t.e.read(cx).is_composing()
                            && t.e.read(cx).is_editable()
                    }
                    Cmd::RenameHeadingAcrossNotes => {
                        d.workspace.composer
                            && t.conflict.is_none()
                            && t.e.read(cx).is_editable()
                            && d.picker.is_none()
                            && d.review.is_none()
                    }
                    Cmd::Compose(extract) => {
                        t.conflict.is_none()
                            && d.picker.is_none()
                            && d.review.is_none()
                            && d.rename.is_none()
                            && d.deleting.is_none()
                            && d.file_host.is_none()
                            && (!extract
                                || (t.e.read(cx).selections().len() == 1
                                    && !t.e.read(cx).selected_range().is_empty()))
                    }
                    Cmd::LocalLinkHistory(undo) => {
                        t.conflict.is_none()
                            && d.review.is_none()
                            && d.paired_step(t, *undo, cx).is_some()
                    }
                    _ => formatting(cmd) && t.conflict.is_none(),
                }
            }
        }
    }
}

pub(super) fn note_menu(
    mut menu: gpui_component::menu::PopupMenu,
    weak: &WeakEntity<Popout>,
    h: AnyWindowHandle,
    target: Target,
    expected: Option<u64>,
    cx: &App,
) -> gpui_component::menu::PopupMenu {
    let Ok(Ok(Some((path, items, lang)))) = weak.read_with(cx, |p, cx| {
        p.desk.read_with(cx, |d, cx| {
            let (tab, visit) = target.note(d, h)?;
            if visit != expected {
                return None;
            }
            let path = note_path::NotePath::detached(d, p.desk.clone(), p.owner, h, tab, visit);
            let count = tab_count(d, h);
            let lang = d.appearance.language;
            let items = [
                (
                    lang.text("Начать презентацию", "Start presentation"),
                    Cmd::Slides,
                ),
                (lang.text("Переименовать…", "Rename…"), Cmd::Rename),
                (
                    lang.text("Переместить в папку…", "Move to folder…"),
                    Cmd::MoveCurrent,
                ),
                (
                    lang.text(
                        "Экспорт в PDF, HTML и печать…",
                        "Export to PDF or HTML and print…",
                    ),
                    Cmd::ExportNote,
                ),
                (lang.text("Локальный граф", "Local graph"), Cmd::Graph(true)),
                (
                    lang.text("Локальный граф в новом окне", "Local graph in new window"),
                    Cmd::LocalGraphWindow,
                ),
                (
                    lang.text("Показать в дереве файлов", "Reveal in file explorer"),
                    Cmd::RevealTree,
                ),
                (
                    lang.text("Открыть во внешней программе", "Open in default app"),
                    Cmd::OpenExternal,
                ),
                (crate::hotkeys::reveal_title(lang), Cmd::Reveal),
                (
                    lang.text("Скопировать ссылку на заметку", "Copy note link"),
                    Cmd::CopyNoteLink,
                ),
                (
                    lang.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"),
                    Cmd::CopyUri,
                ),
                (
                    lang.text("Скопировать URI Obsidian", "Copy Obsidian URI"),
                    Cmd::CopyObsidianUri,
                ),
                (
                    lang.text(
                        "Скопировать путь от корня хранилища",
                        "Copy vault-relative path",
                    ),
                    Cmd::CopyVaultPath,
                ),
                (
                    lang.text("Скопировать полный путь", "Copy absolute path"),
                    Cmd::CopyPath,
                ),
            ]
            .into_iter()
            .filter(|(_, cmd)| target.accepts(d, h, cmd, cx, count))
            .collect::<Vec<_>>();
            Some((path, items, lang))
        })
    }) else {
        return menu;
    };
    for (label, cmd) in items {
        if let (Cmd::Slides, Target::Editor(id)) = (&cmd, target) {
            let weak = weak.clone();
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                let _ = weak.update(cx, |p, cx| {
                    if w.window_handle() != h
                        || !p.presentation_ready(cx)
                        || !p
                            .desk
                            .read_with(cx, |d, cx| {
                                !d.window_slides.contains_key(&h.window_id())
                                    && target.accepts(d, h, &Cmd::Slides, cx, tab_count(d, h))
                            })
                            .unwrap_or(false)
                    {
                        return;
                    }
                    if p.id != Some(id) || p.blank.active.is_some() {
                        p.select(id, w, cx);
                    }
                    if p.id == Some(id)
                        && p.desk
                            .read_with(cx, |d, _| Target::current(d, h) == Some(target))
                            .unwrap_or(false)
                    {
                        p.window_command(Cmd::Slides, Source::Key(false), w, cx);
                    }
                });
            }));
            continue;
        }
        if matches!(cmd, Cmd::CopyNoteLink) {
            for (markdown, title) in [
                (false, lang.text("Копировать вики-ссылку", "Copy wikilink")),
                (
                    true,
                    lang.text("Копировать ссылку Markdown", "Copy Markdown link"),
                ),
            ] {
                let target = path.clone();
                menu = menu.item(
                    PopupMenuItem::new(title)
                        .on_click(move |_, w, cx| target.copy_link_as(markdown, w, cx)),
                );
            }
        }
        let path = path.clone();
        menu = menu
            .item(PopupMenuItem::new(label).on_click(move |_, w, cx| path.command(&cmd, w, cx)));
    }
    menu
}

fn reader_command(cmd: &Cmd) -> bool {
    note_path::NotePath::handles(cmd)
        || matches!(
            cmd,
            Cmd::Menu
                | Cmd::Slides
                | Cmd::Extension(..)
                | Cmd::NoteProperties
                | Cmd::AddProperty
                | Cmd::GoToLine
                | Cmd::GoToHeading
                | Cmd::GoToBlock
                | Cmd::FoldAll(_)
                | Cmd::FoldLevel(_)
                | Cmd::FindInNote(false)
                | Cmd::Layouts
                | Cmd::FindTabs
                | Cmd::RecentTabs
                | Cmd::Stack
                | Cmd::CenterStack
                | Cmd::PanStack(_)
                | Cmd::SyncScroll
                | Cmd::LoadLayout(_)
                | Cmd::LinkedTab
                | Cmd::Settings
                | Cmd::FontLarger
                | Cmd::FontSmaller
                | Cmd::FontReset
                | Cmd::RefreshIndex
                | Cmd::SearchRebuild(_)
                | Cmd::InterfaceZoom(_)
                | Cmd::ToggleSpellcheck
                | Cmd::ToggleDefaultView
                | Cmd::SwitchTheme
                | Cmd::ThemeMode(_)
                | Cmd::FilesPane
                | Cmd::Search
                | Cmd::Bookmarks
                | Cmd::Bookmark
                | Cmd::MarkTabs
                | Cmd::New
                | Cmd::RandomNote
                | Cmd::Today
                | Cmd::DailyDate
                | Cmd::Nearby(_)
                | Cmd::UniqueNote
                | Cmd::Graph(false)
                | Cmd::CloseOthers
                | Cmd::CloseSide(_)
                | Cmd::Reopen
                | Cmd::LinkedPopout
                | Cmd::Pin
                | Cmd::GoBack
                | Cmd::GoForward
                | Cmd::Read
                | Cmd::RefreshReading
                | Cmd::Save
                | Cmd::Cycle(_)
                | Cmd::TabNumber(_)
                | Cmd::Quick
                | Cmd::QuickMenu
                | Cmd::NewTab
                | Cmd::Close
                | Cmd::CloseWindow
                | Cmd::LinkedBacklinks
                | Cmd::Backlinks
                | Cmd::Unlinked
                | Cmd::History
                | Cmd::Outgoing
                | Cmd::Tags
                | Cmd::Properties
                | Cmd::AllProperties
                | Cmd::Footnotes
                | Cmd::Outline
                | Cmd::ToggleLeft
                | Cmd::CycleLeft(_)
                | Cmd::ToggleRight
                | Cmd::CycleRight(_)
                | Cmd::PauseRecording(_)
                | Cmd::StopRecording
                | Cmd::CancelRecording
                | Cmd::PausePlayback
                | Cmd::StopPlayback
                | Cmd::CopyAudioTime
        )
}
fn formatting(cmd: &Cmd) -> bool {
    matches!(
        cmd,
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
            | Cmd::CycleCursor(_)
            | Cmd::ReorderLines(_)
            | Cmd::ChangeCase(_)
            | Cmd::IndentLines(_)
            | Cmd::Tasks(_)
            | Cmd::FindSelection
            | Cmd::FindBody
            | Cmd::SelectionClipboard(_)
            | Cmd::LineClipboard(_)
            | Cmd::PasteLines
            | Cmd::LocalLinkHistory(_)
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
            | Cmd::RenameHeadingAcrossNotes
            | Cmd::RenameHeading(_)
            | Cmd::DefineFootnote
            | Cmd::FootnoteLabels
            | Cmd::RenameFootnote(_)
            | Cmd::Format(_)
            | Cmd::Lines(_)
            | Cmd::Table(_)
            | Cmd::Cells(_)
    )
}

pub(super) struct Palette {
    filter_focus: gpui::FocusHandle,
    input: Entity<InputState>,
    target: Target,
    linked: Option<u64>,
    reading: bool,
    tab_menu: bool,
    jump: Option<crate::go_to::Target>,
    templates: Option<Arc<crate::journal::TemplateList>>,
    review: Option<std::rc::Rc<crate::journal::TemplateReview>>,
    history: (bool, bool),
    reopen: bool,
    index: usize,
    scroll: ScrollHandle,
    _change: Subscription,
    slash: Option<slash::Target>,
    error: String,
}

fn history_available(cmd: &Cmd, reopen: bool, history: (bool, bool)) -> bool {
    match cmd {
        Cmd::Reopen => reopen,
        Cmd::GoBack => history.0,
        Cmd::GoForward => history.1,
        Cmd::Extension(_, command) => match &command.action {
            vault::extensions::Action::ReopenTab {} => reopen,
            vault::extensions::Action::GoBack {} => history.0,
            vault::extensions::Action::GoForward {} => history.1,
            _ => true,
        },
        _ => true,
    }
}

fn tab_count(d: &Desk, h: AnyWindowHandle) -> usize {
    d.window_tabs(h).len() + d.window_blanks.get(&h.window_id()).map_or(0, Vec::len)
}

impl Palette {
    pub(super) fn dialog_kind(&self) -> &'static str {
        if self.review.is_some() {
            "templateReview"
        } else if self.templates.is_some() {
            "templates"
        } else if self.jump.is_some() {
            "goTo"
        } else if self.slash.is_some() {
            "slash"
        } else if self.tab_menu {
            "tabMenu"
        } else {
            "palette"
        }
    }

    fn rows(&self, d: &Desk, h: AnyWindowHandle, navigation: bool, cx: &App) -> Vec<(String, Cmd)> {
        if let Some(jump) = &self.jump {
            return jump.rows(&self.input.read(cx).value(), d.appearance.language);
        }
        if let Some(list) = &self.templates {
            if self.review.is_some() {
                return vec![];
            }
            return list.rows(self.input.read(cx).value().as_ref());
        }
        let count = tab_count(d, h);
        let include_layouts = !self.tab_menu && self.slash.is_none();
        hotkeys::palette_rows(
            &d.workspace,
            d.appearance.language,
            &d.layouts,
            include_layouts,
            self.target.command_view(d, h, self.reading, navigation),
            self.input.read(cx).value().as_ref(),
            |cmd| {
                if self.tab_menu
                    && !note_path::NotePath::handles(cmd)
                    && !matches!(
                        cmd,
                        Cmd::Read
                            | Cmd::RefreshReading
                            | Cmd::Pin
                            | Cmd::LinkedTab
                            | Cmd::LinkedPopout
                            | Cmd::LinkedBacklinks
                            | Cmd::Backlinks
                            | Cmd::Unlinked
                            | Cmd::History
                            | Cmd::Outgoing
                            | Cmd::Tags
                            | Cmd::Footnotes
                            | Cmd::Outline
                            | Cmd::ToggleLeft
                            | Cmd::ToggleRight
                            | Cmd::SyncScroll
                            | Cmd::Stack
                            | Cmd::CenterStack
                            | Cmd::PanStack(_)
                            | Cmd::GoBack
                            | Cmd::GoForward
                            | Cmd::Properties
                            | Cmd::AllProperties
                            | Cmd::AddProperty
                            | Cmd::NoteProperties
                            | Cmd::GoToLine
                            | Cmd::GoToHeading
                            | Cmd::GoToBlock
                            | Cmd::FoldAll(_)
                            | Cmd::FoldLevel(_)
                            | Cmd::ToggleFold
                            | Cmd::FoldCursor(_)
                            | Cmd::FoldBranch(_)
                            | Cmd::FindInNote(_)
                            | Cmd::Compose(_)
                            | Cmd::Save
                            | Cmd::Close
                            | Cmd::CloseOthers
                            | Cmd::Bookmark
                            | Cmd::MarkCursor(_)
                            | Cmd::MarkTabs
                            | Cmd::CloseSide(_)
                            | Cmd::Reopen
                            | Cmd::NewTab
                            | Cmd::Quick
                    )
                {
                    return false;
                }
                let available = match cmd {
                    Cmd::RefreshReading => self.reading,
                    _ => history_available(cmd, self.reopen, self.history),
                };
                available
                    && (!self.reading || reader_command(cmd))
                    && self.target.accepts(d, h, cmd, cx, count)
            },
        )
    }
    pub(super) fn valid(&self, d: &Desk, h: AnyWindowHandle) -> bool {
        let enabled = if self.jump.is_some() {
            true
        } else if self.templates.is_some() {
            d.workspace.journal.templates
        } else if self.slash.is_some() {
            d.workspace.slash
        } else {
            self.tab_menu || d.workspace.palette
        };
        enabled
            && Target::current(d, h) == Some(self.target)
            && self.linked
                == match self.target {
                    Target::Blank(i) => d.linked_tab(h, i).map(|l| l.visit_id),
                    _ => None,
                }
    }
}

impl Popout {
    pub(super) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let Ok(Some(target)) = self.desk.read_with(cx, |d, cx| {
            if !d.workspace.palette
                || d.move_progress.is_some()
                || self.blank.input.read(cx).is_composing()
                || d.window_tab(h).is_some_and(|t| t.e.read(cx).is_composing())
            {
                return None;
            }
            Target::current(d, h)
        }) else {
            return;
        };
        self.start_commands(target, None, false, None, w, cx)
    }

    pub(super) fn open_slash(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let h = w.window_handle();
        let Ok(Some((id, slash))) = self.desk.read_with(cx, |d, cx| {
            if !d.workspace.slash || d.move_progress.is_some() {
                return None;
            }
            let t = d.window_tab(h)?;
            Some((t.e.entity_id(), slash::Target::capture(t, w, cx)?))
        }) else {
            return false;
        };
        self.show_slash(id, slash, w, cx);
        true
    }

    pub(crate) fn show_slash(
        &mut self,
        id: EntityId,
        slash: slash::Target,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_commands(Target::Editor(id), Some(slash), false, None, w, cx);
    }

    fn start_commands(
        &mut self,
        target: Target,
        slash: Option<slash::Target>,
        tab_menu: bool,
        templates: Option<Arc<crate::journal::TemplateList>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_commands(target, slash, tab_menu, templates, None, w, cx)
    }
    pub(super) fn open_block_choice(
        &mut self,
        target: Target,
        editor: &Entity<EditorState>,
        query: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reading = matches!(target, Target::Editor(id) if self.readers.contains_key(&id));
        let jump = crate::go_to::Target::indexed(editor, reading, true, cx, |_, cx| cx.notify());
        self.open_commands(target, None, false, None, Some(jump), w, cx);
        if let Some(p) = &self.palette {
            p.input
                .update(cx, |field, cx| field.set_value(query, w, cx));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_commands(
        &mut self,
        target: Target,
        slash: Option<slash::Target>,
        tab_menu: bool,
        templates: Option<Arc<crate::journal::TemplateList>>,
        jump: Option<crate::go_to::Target>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_preview(w, cx);
        let lang = self
            .desk
            .read_with(cx, |d, _| d.appearance.language)
            .unwrap_or_default();
        let hint = if let Some(target) = &jump {
            target.placeholder(lang)
        } else if templates.is_some() {
            lang.text(
                "Найти шаблон по названию или пути",
                "Find a template by name or path",
            )
        } else if tab_menu {
            lang.text("Найти действие с вкладкой", "Find a tab action")
        } else if slash.is_some() {
            lang.text("Введите команду", "Type a command")
        } else {
            lang.text(
                "Найти команду или сочетание клавиш",
                "Find a command or hotkey",
            )
        };
        let input = cx.new(|cx| InputState::new(w, cx).placeholder(hint));
        let change = cx.subscribe(
            &input,
            |s, _, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && let Some(p) = &mut s.palette
                {
                    p.index = 0;
                    p.scroll = ScrollHandle::new();
                    cx.notify();
                }
            },
        );
        input.update(cx, |q, cx| q.focus(w, cx));
        self.palette = Some(Palette {
            filter_focus: cx.focus_handle(),
            templates,
            jump,
            review: None,
            tab_menu,
            linked: match target {
                Target::Blank(i) => self
                    .desk
                    .read_with(cx, |d, _| {
                        d.linked_tab(w.window_handle(), i).map(|l| l.visit_id)
                    })
                    .ok()
                    .flatten(),
                _ => None,
            },
            reopen: self.closed.available(),
            history: (self.trail.available(true), self.trail.available(false)),
            reading: matches!(target,Target::Editor(id) if self.readers.contains_key(&id)),
            input,
            target,
            index: 0,
            scroll: ScrollHandle::new(),
            _change: change,
            slash,
            error: String::new(),
        });
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.link_focus = None;
        if self.blank.active.is_none()
            && let Some(reader) = self.id.and_then(|id| self.readers.get(&id))
        {
            reader.focus_page(w, cx);
            cx.notify();
            return;
        }
        let h = w.window_handle();
        self.desk
            .read_with(cx, |d, _| match Target::current(d, h) {
                Some(Target::Editor(_)) => d.window_tab(h).map(|t| t.e.clone()),
                Some(Target::Blank(i)) => d.linked_tab(h, i).and_then(|l| l.editor()),
                _ => None,
            })
            .ok()
            .flatten()
            .map(|e| e.update(cx, |e, cx| e.focus(w, cx)))
            .unwrap_or_else(|| self.blank.input.update(cx, |q, cx| q.focus(w, cx)));
        cx.notify();
    }

    fn checked_slash(&mut self, w: &Window, cx: &mut Context<Self>) -> Option<Entity<EditorState>> {
        let p = self.palette.as_ref()?;
        let slash = p.slash.as_ref()?;
        let h = w.window_handle();
        let editor = self
            .desk
            .read_with(cx, |d, cx| {
                let t = d.window_tab(h)?;
                (p.valid(d, h) && slash.valid(d, t, cx)).then(|| t.e.clone())
            })
            .ok()
            .flatten();
        if editor.is_none()
            && let Some(p) = &mut self.palette
        {
            p.error = slash::stale_message(
                self.desk
                    .read_with(cx, |d, _| d.appearance.language)
                    .unwrap_or_default(),
            );
            cx.notify();
        }
        editor
    }

    fn slash_literal(&mut self, suffix: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.checked_slash(w, cx) else {
            return;
        };
        let Some(p) = &self.palette else { return };
        let text = format!("/{}{suffix}", p.input.read(cx).value());
        self.close_palette(w, cx);
        editor.update(cx, |e, cx| e.replace(&text, w, cx));
        let _ = self.desk.update(cx, |d, cx| {
            d.preview_draft(&editor, cx);
            d.checkpoint(cx);
            cx.notify();
        });
    }

    pub(super) fn palette_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let navigation = self.left_key().is_some();
        let Some(p) = &mut self.palette else { return };
        if p.input.read(cx).is_composing() {
            return;
        }
        let key = e.keystroke.key.as_str();
        if key == "enter" && p.filter_focus.contains_focused(w, cx) {
            return;
        }
        if let Some(review) = &p.review {
            w.prevent_default();
            cx.stop_propagation();
            review.scroll_key(key);
            cx.notify();
            if !e.is_held {
                match key {
                    "backspace" => self.back_to_templates(w, cx),
                    "enter" => self.choose_template(None, false, w, cx),
                    "escape" => self.close_palette(w, cx),
                    _ => {}
                }
            }
            return;
        }
        if p.slash.is_some() {
            let no_matches = key == "enter"
                && self
                    .desk
                    .read_with(cx, |d, cx| {
                        p.rows(d, w.window_handle(), navigation, cx).is_empty()
                    })
                    .unwrap_or(false);
            if let Some(action) = slash::special(
                &e.keystroke,
                p.input.read(cx).value().is_empty(),
                no_matches,
            ) {
                w.prevent_default();
                cx.stop_propagation();
                match action {
                    slash::Special::Dismiss => self.close_palette(w, cx),
                    slash::Special::Literal(suffix) => self.slash_literal(suffix, w, cx),
                }
                return;
            }
        }
        if !matches!(
            key,
            "up" | "down" | "enter" | "escape" | "pageup" | "pagedown"
        ) {
            return;
        }
        w.prevent_default();
        cx.stop_propagation();
        if key == "escape" {
            self.close_palette(w, cx);
            return;
        }
        let Ok(rows) = self
            .desk
            .read_with(cx, |d, cx| p.rows(d, w.window_handle(), navigation, cx))
        else {
            return;
        };
        let n = rows.len();
        if n == 0 {
            return;
        }
        p.index = p.index.min(n - 1);
        if key == "enter"
            && e.keystroke.modifiers.shift
            && let Cmd::InsertTemplate(path, ..) = &rows[p.index].1
        {
            if !e.is_held {
                self.choose_template(Some(path), true, w, cx);
            }
            return;
        }
        if matches!(key, "pageup" | "pagedown")
            && crate::hotkeys::primary(e.keystroke.modifiers)
            && let Some(jump) = &p.jump
        {
            if !e.is_held && let Some((_, cmd)) = rows.iter().find(|(_,cmd)|
                matches!(cmd, Cmd::Page(to) if (*to > jump.offset()) == (key == "pagedown")))
            {
                self.window_command(cmd.clone(), Source::Palette, w, cx);
            }
            return;
        }
        if !p.tab_menu
            && p.templates.is_none()
            && p.jump.is_none()
            && hotkeys::pin_key(&e.keystroke)
        {
            if e.is_held {
                return;
            }
            let index = p.index;
            let cmd = &rows[index].1;
            if let Ok(Some(state)) = self.desk.read_with(cx, |d, _| d.command_pin_state(cmd)) {
                let _ = self.set_palette_pin(index, cmd, !state, w, cx);
            }
            return;
        }
        match key {
            "enter" => {
                if !e.is_held {
                    let cmd = rows[p.index].1.clone();
                    self.window_command(cmd, Source::Palette, w, cx);
                }
                return;
            }
            "up" => p.index = (p.index + n - 1) % n,
            "down" => p.index = (p.index + 1) % n,
            _ if !p.tab_menu => {
                p.index =
                    hotkeys::PickerViewport::new(&p.scroll, n, p.index).page(key == "pagedown");
            }
            "pageup" => p.index = p.index.saturating_sub(8),
            _ => p.index = (p.index + 8).min(n - 1),
        }
        p.scroll.scroll_to_item(p.index);
        cx.notify();
    }

    fn palette_hotkey(
        &mut self,
        index: usize,
        cmd: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let h = w.window_handle();
        let p = self.palette.as_ref().ok_or("Picker closed")?;
        if p.tab_menu
            || p.templates.is_some()
            || p.jump.is_some()
            || p.review.is_some()
            || p.input.read(cx).is_composing()
            || cx.has_active_drag()
        {
            return Err("Picker busy or changed");
        }
        let navigation = self.left_key().is_some();
        self.desk
            .update(cx, |d, cx| {
                if !p.valid(d, h)
                    || hotkeys::row_index(&p.rows(d, h, navigation, cx), cmd) != Some(index)
                    || p.slash
                        .as_ref()
                        .is_some_and(|s| !d.window_tab(h).is_some_and(|t| s.valid(d, t, cx)))
                {
                    return Err("Command changed");
                }
                d.palette_hotkey(cmd, w, cx)
            })
            .map_err(|_| "Workspace closed")??;
        self.close_palette(w, cx);
        Ok(())
    }

    fn set_palette_pin(
        &mut self,
        index: usize,
        cmd: &Cmd,
        desired: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let navigation = self.left_key().is_some();
        let h = w.window_handle();
        let p = self.palette.as_mut().ok_or("Picker closed")?;
        if p.tab_menu
            || p.templates.is_some()
            || p.jump.is_some()
            || p.review.is_some()
            || p.input.read(cx).is_composing()
            || cx.has_active_drag()
        {
            return Err("Cannot pin in this picker");
        }
        let result = self
            .desk
            .update(cx, |d, cx| {
                if !p.valid(d, h)
                    || d.recovery_in_progress()
                    || d.move_progress.is_some()
                    || d.command_pin_state(cmd) != Some(!desired)
                    || hotkeys::row_index(&p.rows(d, h, navigation, cx), cmd) != Some(index)
                {
                    return Err("Picker changed or command unavailable");
                }
                d.toggle_palette_pin(cmd, cx).map_err(|error| {
                    p.error = error;
                    "Could not save palette pin"
                })?;
                p.error.clear();
                let updated = p.rows(d, h, navigation, cx);
                p.index = hotkeys::row_index(&updated, cmd)
                    .unwrap_or_else(|| index.min(updated.len().saturating_sub(1)));
                if !updated.is_empty() {
                    p.scroll.scroll_to_item(p.index);
                }
                Ok(())
            })
            .map_err(|_| "Workspace closed")?;
        cx.notify();
        result
    }

    pub(super) fn palette_view(
        &self,
        d: &Desk,
        h: AnyWindowHandle,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let lang = d.appearance.language;
        let p = self.palette.as_ref()?;
        let rows = p.rows(d, h, self.left_key().is_some(), cx);
        let no_matches = rows.is_empty();
        let commands = !p.tab_menu && p.jump.is_none() && p.templates.is_none();
        let total = rows.len();
        let active = p.index.min(rows.len().saturating_sub(1));
        let hover = d.selected();
        let title = p
            .target
            .note(d, h)
            .map_or(lang.text(stack::EMPTY_TITLE, "New tab"), |(t, _)| {
                t.n.path.as_str()
            });
        let mut list = div()
            .id("window-command-list")
            .min_h_0()
            .max_h(px(if commands { 350. } else { 320. }))
            .overflow_y_scroll()
            .track_scroll(&p.scroll);
        if rows.is_empty()
            && let Some(jump) = &p.jump
        {
            list = list.child(
                div()
                    .p_3()
                    .child(jump.hint(&p.input.read(cx).value(), lang)),
            );
        } else if rows.is_empty() {
            list = list.child(div().p_3().child(if p.templates.is_some() {
                lang.text("Нет подходящих шаблонов", "No matching templates")
            } else {
                lang.text("Нет подходящих команд", "No matching commands")
            }))
        }
        let input_id = p.input.entity_id();
        let displayed = p.input.read(cx).value();
        let jump_offset = p.jump.as_ref().map(|jump| jump.offset());
        let conflicts = if p.templates.is_none() && p.jump.is_none() {
            hotkeys::conflicts(&d.workspace, &d.layouts)
        } else {
            Default::default()
        };
        for (i, (label, cmd)) in rows.into_iter().enumerate() {
            let query = displayed.clone();
            let mut command_hint = None;
            let content = if let Cmd::InsertTemplate(path, ..) = &cmd {
                let shown = path.clone();
                let filter = query.clone();
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(picker::templates::label(path, &displayed, d).flex_1())
                    .child(
                        picker::templates::preview_button(d, i).on_click(cx.listener(
                            move |s, _, w, cx| {
                                cx.stop_propagation();
                                if s.palette.as_ref().is_some_and(|p| {
                                    p.input.entity_id() == input_id
                                        && p.review.is_none()
                                        && p.input.read(cx).value() == filter
                                }) {
                                    s.choose_template(Some(&shown), true, w, cx);
                                }
                            },
                        )),
                    )
                    .into_any_element()
            } else if let Some((title, detail)) = p.jump.as_ref().and_then(|j| j.result_parts(i, d))
            {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(title))
                    .child(div().text_xs().text_color(d.accent()).child(detail))
                    .into_any_element()
            } else if p.templates.is_none() && p.jump.is_none() {
                let (title, keys, hint) = hotkeys::command_parts(
                    d,
                    &cmd,
                    &label,
                    !p.tab_menu,
                    &displayed,
                    p.target
                        .command_view(d, h, p.reading, self.left_key().is_some()),
                    &conflicts,
                );
                command_hint = Some(hint);
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().min_w_0().flex_1().truncate().child(title))
                    .child(div().max_w(relative(0.52)).overflow_hidden().child(keys))
                    .when_some(
                        (!p.tab_menu).then(|| d.command_pin_state(&cmd)).flatten(),
                        |row, state| {
                            let shown = cmd.clone();
                            let filter = query.clone();
                            let target = shown.clone();
                            let expected = filter.clone();
                            row.child(d.palette_hotkey_button(i).on_click(cx.listener(
                                move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    if s.palette.as_ref().is_some_and(|p| {
                                        p.input.entity_id() == input_id
                                            && p.input.read(cx).value() == expected
                                    }) && s.palette_hotkey(i, &target, w, cx).is_err()
                                        && let Some(p) = s.palette.as_mut()
                                    {
                                        p.error = lang
                                            .text(
                                                "Настройки заняты или команда изменилась",
                                                "Settings busy or command changed",
                                            )
                                            .into();
                                        cx.notify();
                                    }
                                },
                            )))
                            .child(
                                d.palette_pin_button(i, state).on_click(cx.listener(
                                    move |s, _, w, cx| {
                                        cx.stop_propagation();
                                        if s.palette.as_ref().is_some_and(|p| {
                                            p.input.entity_id() == input_id
                                                && p.input.read(cx).value() == filter
                                        }) {
                                            let _ = s.set_palette_pin(i, &shown, !state, w, cx);
                                        }
                                    },
                                )),
                            )
                        },
                    )
                    .into_any_element()
            } else {
                label.clone().into_any_element()
            };
            list = list.child(
                div()
                    .id(("window-command", i))
                    .when_some(
                        match &cmd {
                            Cmd::InsertTemplate(path, ..) => Some(path.clone()),
                            _ => None,
                        },
                        |row, hint| {
                            row.tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                            })
                        },
                    )
                    .when_some(
                        command_hint.or_else(|| p.jump.is_some().then(|| label.clone())),
                        |row, hint| {
                            row.tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                            })
                        },
                    )
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == active, |r| r.bg(hover))
                    .hover(move |r| r.bg(hover))
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        w.prevent_default();
                        cx.stop_propagation()
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.palette.as_ref().is_some_and(|active| {
                            active.input.entity_id() == input_id
                                && active.input.read(cx).value() == query
                                && active.jump.as_ref().map(|jump| jump.offset()) == jump_offset
                                && (!commands
                                    || s.desk
                                        .read_with(cx, |d, cx| {
                                            active
                                                .rows(
                                                    d,
                                                    w.window_handle(),
                                                    s.left_key().is_some(),
                                                    cx,
                                                )
                                                .get(i)
                                                .is_some_and(|(text, current)| {
                                                    text == &label
                                                        && hotkeys::same_row(current, &cmd)
                                                })
                                        })
                                        .unwrap_or(false))
                        }) {
                            if let Some(p) = &mut s.palette
                                && p.jump.is_some()
                            {
                                p.index = i;
                            }
                            s.window_command(cmd.clone(), Source::Palette, w, cx);
                        }
                    }))
                    .child(content),
            );
        }
        if let Some(review) = &p.review {
            list = d
                .template_preview(review)
                .track_focus(&p.input.read(cx).focus_handle(cx));
        }
        if let Some(target) = &p.slash {
            let backdrop = div().absolute().inset_0().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.close_palette(w, cx)
                }),
            );
            return Some(d.slash_popup(target, &p.input, &p.error, list, backdrop, no_matches));
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .flex()
                .flex_col()
                .items_center()
                .p_3()
                .pt_8()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        cx.stop_propagation();
                        s.close_palette(w, cx)
                    }),
                )
                .child(
                    div()
                        .w_full()
                        .max_w(px(if commands { 620. } else { 580. }))
                        .when(commands, |d| d.border_1().border_color(hover))
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .bg(d.panel())
                        .rounded_lg()
                        .shadow_lg()
                        .p_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div().flex().items_center().gap_2().child(div()
                                .flex_1().min_w_0().truncate()
                                .text_xs()
                                .text_color(d.accent())
                                .child(format!(
                                    "{}   ·   {title}",
                                    if let Some(target) = &p.jump {
                                        target.title(lang)
                                    } else if p.review.is_some() {
                                        lang.text("ПРОСМОТР ШАБЛОНА", "TEMPLATE PREVIEW")
                                    } else if p.templates.is_some() {
                                        lang.text("ВСТАВИТЬ ШАБЛОН", "INSERT TEMPLATE")
                                    } else if p.tab_menu {
                                        lang.text("МЕНЮ ВКЛАДКИ", "TAB MENU")
                                    } else {
                                        lang.text("ПАЛИТРА КОМАНД", "COMMAND PALETTE")
                                    }
                                ))).when(commands || p.templates.is_some() && p.review.is_none(), |row| row.child(hotkeys::palette_position(d,active,total)))
                                .when_some(p.jump.as_ref().filter(|j|j.is_indexed() && total>0), |row,j|row.child(j.position(d,active))),
                        )
                        .when(p.review.is_none(), |body| body.child(Input::new(&p.input)))
                        .when(!p.tab_menu && p.jump.is_none() && p.templates.is_none() && p.slash.is_none(), |body| {
                            let owner = cx.weak_entity();
                            let shown = displayed.clone();
                            body.child(hotkeys::filter_bar(d, &displayed, &p.filter_focus, move |query, w, cx| {
                                let _ = owner.update(cx, |s, cx| {
                                    let Some(p) = s.palette.as_mut() else { return };
                                    if p.input.entity_id() != input_id || p.input.read(cx).is_composing()
                                        || p.input.read(cx).value() != shown { return; }
                                    p.index = 0;
                                    p.scroll = ScrollHandle::new();
                                    p.error.clear();
                                    p.input.update(cx, |field, cx| {
                                        field.set_value(query, w, cx);
                                        field.focus(w, cx);
                                    });
                                    cx.notify();
                                });
                            }))
                        })
                        .when(!p.error.is_empty(), |body| {
                            body.child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0xdf647b))
                                    .child(p.error.clone()),
                            )
                        })
                        .child(list)
                        .when_some(p.review.clone(), |body, review| {
                            let back = review.clone();
                            body.child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("window-template-apply")
                                            .cursor_pointer()
                                            .rounded_md()
                                            .p_2()
                                            .bg(hover)
                                            .child(lang.text("Вставить шаблон", "Insert template"))
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                if s.palette
                                                    .as_ref()
                                                    .and_then(|p| p.review.as_ref())
                                                    .is_some_and(|r| std::rc::Rc::ptr_eq(r, &review))
                                                {
                                                    s.choose_template(None, false, w, cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("window-template-back")
                                            .cursor_pointer()
                                            .p_2()
                                            .child(lang.text("К списку", "Back to list"))
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                if let Some(p) = s.palette.as_mut()
                                                    && p.review
                                                        .as_ref()
                                                        .is_some_and(|r| std::rc::Rc::ptr_eq(r, &back))
                                                {
                                                    s.back_to_templates(w,cx);
                                                }
                                            })),
                                    ),
                            )
                        })
                        .child(div().text_xs().child(hotkeys::display_chord(if let Some(target) = &p.jump {
                            target.footer(lang)
                        } else if p.review.is_some() {
                            lang.text("Enter  Вставить    Backspace  К списку    Esc  Отмена", "Enter  Insert    Backspace  Back to list    Esc  Cancel")
                        } else if p.templates.is_some() {
                            lang.text("↑ ↓  Выбор    Shift+Enter  Просмотр    Enter  Вставить    Esc  Отмена", "↑ ↓  Select    Shift+Enter  Preview    Enter  Insert    Esc  Cancel")
                        } else if !p.tab_menu {
                            lang.text("Enter  Выполнить    Ctrl+Enter  Закрепить / открепить    Esc  Закрыть", "Enter  Run    Ctrl+Enter  Pin or unpin    Esc  Close")
                        } else {
                            lang.text("↑ ↓  Выбор      Enter  Выполнить      Esc  Закрыть", "↑ ↓  Select      Enter  Run      Esc  Close")
                        }))),
                ),
        )
    }
}
impl Popout {
    pub(super) fn window_command(
        &mut self,
        cmd: Cmd,
        source: Source,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let h = w.window_handle();
        let from_palette = matches!(source, Source::Palette);
        if let Cmd::Page(offset) = &cmd {
            if from_palette
                && let Some(p) = self.palette.as_mut()
                && !p.input.read(cx).is_composing()
                && p.jump.as_ref().is_some_and(|jump| jump.turn(*offset))
            {
                p.index = 0;
                p.scroll = ScrollHandle::new();
                cx.notify();
                return true;
            }
            return false;
        }
        if let Cmd::InsertTemplate(path, _, _) = &cmd {
            if from_palette {
                self.choose_template(Some(path), false, w, cx);
            }
            return from_palette;
        }
        if matches!(cmd, Cmd::RefreshReading)
            && (self.blank.active.is_some()
                || !self.id.is_some_and(|id| self.readers.contains_key(&id)))
        {
            return false;
        }
        if self.blank.active.is_none()
            && self.id.is_some_and(|id| self.readers.contains_key(&id))
            && !reader_command(&cmd)
        {
            return false;
        }
        if from_palette
            && self.palette.as_ref().is_some_and(|p| p.slash.is_some())
            && self.checked_slash(w, cx).is_none()
        {
            return false;
        }
        let Ok(Some(target)) = self.desk.read_with(cx, |d, cx| {
            let target = Target::current(d, h)?;
            if from_palette
                && !self
                    .palette
                    .as_ref()
                    .is_some_and(|p| p.valid(d, h) && !p.input.read(cx).is_composing())
            {
                return None;
            }
            if matches!(source, Source::Key(_))
                && (formatting(&cmd) || matches!(cmd, Cmd::CursorLink(_) | Cmd::CursorTag(_)))
                && !match target {
                    Target::Editor(_) => d
                        .window_tab(h)
                        .is_some_and(|t| t.e.read(cx).focus_handle(cx).is_focused(w)),
                    Target::Blank(i) => d
                        .linked_tab(h, i)
                        .and_then(|l| l.editor())
                        .is_some_and(|e| e.read(cx).focus_handle(cx).is_focused(w)),
                }
            {
                return None;
            }
            target
                .accepts(d, h, &cmd, cx, tab_count(d, h))
                .then_some(target)
        }) else {
            return false;
        };
        if matches!(source, Source::Key(true)) && !matches!(cmd, Cmd::Cycle(_) | Cmd::TabNumber(_))
        {
            return true;
        }
        if let Cmd::Extension(id, command) = &cmd {
            let Ok(Some(action)) = self
                .desk
                .read_with(cx, |d, _| d.package_builtin(id, command))
            else {
                return false;
            };
            if self.search.input.read(cx).is_composing()
                || cx.has_active_drag()
                || !history_available(
                    &action,
                    self.closed.available(),
                    (self.trail.available(true), self.trail.available(false)),
                )
            {
                return false;
            }
            if from_palette {
                self.close_palette(w, cx);
            }
            let accepted = match action {
                Cmd::VisitMark(vault::Bookmark::Search {
                    term,
                    case_sensitive,
                }) => {
                    self.saved_search(term, case_sensitive, w, cx);
                    true
                }
                Cmd::Open(_) => {
                    let Ok(Some(request)) = self
                        .desk
                        .read_with(cx, |d, _| ShortcutOpen::capture(d, h, target, &cmd))
                    else {
                        return false;
                    };
                    let owner = self.owner;
                    let desk = self.desk.clone();
                    // Opening may activate a linked tab and re-enter this window.
                    let pop = cx.weak_entity();
                    cx.defer(move |cx| {
                        let result = owner.update(cx, |_, main, cx| {
                            desk.update(cx, |d, cx| request.finish(d, main, cx))
                        });
                        if let Ok(Ok(Err(error))) = result {
                            let _ = pop.update(cx, |p, cx| {
                                p.format_error = Some(error.into());
                                cx.notify();
                            });
                        }
                    });
                    return true;
                }
                builtin => self.window_command(builtin, Source::Key(false), w, cx),
            };
            if accepted {
                let _ = self.desk.update(cx, |d, _| d.remember_command(&cmd));
            }
            return accepted;
        }
        if matches!(cmd, Cmd::FoldAll(_) | Cmd::FoldLevel(_))
            && let Target::Editor(id) = target
            && self.readers.contains_key(&id)
        {
            if from_palette {
                self.close_palette(w, cx);
                let _ = self.desk.update(cx, |d, _| d.remember_command(&cmd));
            }
            if let Some(reader) = self.readers.get_mut(&id) {
                crate::reading::lists::apply_command(&mut reader.rows, &cmd);
                reader.scroll.remember_folds(&reader.rows);
                if let Some(find) = self.reader_find.as_ref().filter(|f| f.owner == id) {
                    find.invalidate_layout();
                }
                w.refresh();
                cx.notify();
            }
            return true;
        }
        if matches!(
            cmd,
            Cmd::FoldAll(_)
                | Cmd::ToggleFold
                | Cmd::FoldCursor(_)
                | Cmd::FoldBranch(_)
                | Cmd::FoldLevel(_)
        ) {
            let Ok(Some(editor)) = self
                .desk
                .read_with(cx, |d, cx| target.navigation_editor(d, h, cx))
            else {
                return false;
            };
            if from_palette {
                self.close_palette(w, cx);
                let _ = self.desk.update(cx, |d, _| d.remember_command(&cmd));
            }
            let yaml_end = self
                .desk
                .read_with(cx, |d, cx| d.yaml_fold_end(&editor, cx))
                .ok()
                .flatten();
            let sections = self
                .desk
                .read_with(cx, |d, cx| d.editor_sections(&editor, cx))
                .ok()
                .flatten();
            self.format_error = (!crate::folding::apply(
                &editor,
                cmd,
                yaml_end,
                sections.as_deref().map(Vec::as_slice),
                Some(w),
                cx,
            ))
            .then(|| "Нет блока для сворачивания".into());
            cx.notify();
            return true;
        }
        if let Cmd::CursorTag(toggle) = cmd {
            let Ok(Some(editor)) = self
                .desk
                .read_with(cx, |d, cx| target.navigation_editor(d, h, cx))
            else {
                return false;
            };
            let e = editor.read(cx);
            let result = vault::cursor_tag(&e.value(), &e.selections());
            if from_palette {
                self.close_palette(w, cx);
                let _ = self.desk.update(cx, |d, _| d.remember_command(&cmd));
            }
            match result {
                Ok((_, name)) => self.search_tag(&name, toggle, w, cx),
                Err(message) => self.format_error = Some(message),
            }
            cx.notify();
            return true;
        }
        if matches!(cmd, Cmd::GoToLine | Cmd::GoToHeading | Cmd::GoToBlock) {
            let Ok(Some(editor)) = self
                .desk
                .read_with(cx, |d, cx| target.navigation_editor(d, h, cx))
            else {
                return false;
            };
            let id = editor.entity_id();
            let reader = self
                .readers
                .get(&id)
                .filter(|_| matches!(target, Target::Editor(_)));
            if from_palette
                && let Some(p) = self.palette.as_ref()
                && let Some(jump) = &p.jump
            {
                if jump.reading != reader.is_some() {
                    return false;
                }
                let lang = self
                    .desk
                    .read_with(cx, |d, _| d.appearance.language)
                    .unwrap_or_default();
                match jump.prepare(&editor, &p.input.read(cx).value(), p.index, lang, cx) {
                    Ok(at) if jump.reading => {
                        let Some(reader) = reader else { return false };
                        let current = self
                            .desk
                            .read_with(cx, |d, cx| {
                                d.window_tab(h).is_some_and(|t| reader.current_for(t, cx))
                            })
                            .unwrap_or(false);
                        let Some(index) = at.reading_index(&reader.rows).filter(|_| current) else {
                            let lang = self
                                .desk
                                .read_with(cx, |d, _| d.appearance.language)
                                .unwrap_or_default();
                            if let Some(p) = &mut self.palette {
                                p.error = lang
                                    .text(
                                        "Строка недоступна в режиме чтения",
                                        "Line unavailable in reading view",
                                    )
                                    .into();
                            }
                            cx.notify();
                            return true;
                        };
                        if reader.scroll.at_body_row() != Some(index) {
                            self.remember_current(w, cx);
                        }
                        self.close_palette(w, cx);
                        if let Some(reader) = self.readers.get_mut(&id) {
                            reader.jump_heading(index, editor.read(cx).selected_range().start);
                        }
                        cx.notify();
                    }
                    Ok(at) => {
                        if at.moves(&editor, cx) {
                            self.remember_current(w, cx);
                        }
                        self.close_palette(w, cx);
                        at.apply(&editor, w, cx);
                    }
                    Err(message) => {
                        if let Some(p) = &mut self.palette {
                            p.error = message;
                        }
                        cx.notify();
                    }
                }
            } else {
                let reading = reader.is_some();
                let offset =
                    reader.map(|r| r.scroll.capture(editor.read(cx).text()).map_or(0, |p| p.0));
                if from_palette {
                    self.close_palette(w, cx);
                    let _ = self.desk.update(cx, |d, _| d.remember_command(&cmd));
                }
                self.open_commands(
                    target,
                    None,
                    false,
                    None,
                    Some(if matches!(cmd, Cmd::GoToHeading | Cmd::GoToBlock) {
                        crate::go_to::Target::indexed(
                            &editor,
                            reading,
                            matches!(cmd, Cmd::GoToBlock),
                            cx,
                            |_, cx| cx.notify(),
                        )
                    } else {
                        crate::go_to::Target::line_target(&editor, offset, cx)
                    }),
                    w,
                    cx,
                );
            }
            return true;
        }
        if from_palette {
            self.close_palette(w, cx);
            let _ = self.desk.update(cx, |d, _| d.remember_command(&cmd));
        }
        match cmd {
            Cmd::Menu => {
                if !self.blank.input.read(cx).is_composing() {
                    self.start_commands(target, None, true, None, w, cx);
                }
            }
            _ if matches!(target, Target::Blank(_)) && editor_menu::linked_action(&cmd) => {
                let Target::Blank(i) = target else {
                    return false;
                };
                let result = self.desk.clone().update(cx, |d, cx| {
                    if Target::current(d, h) != Some(target) {
                        return Err("Вкладка изменилась".to_string());
                    }
                    let link = d.linked_tab(h, i).ok_or("Связанная вкладка закрыта")?;
                    self.run_linked_command(d, editor_menu::heading_jump(&cmd), w, cx, |w, cx| {
                        d.linked_editor_action(&link, &cmd, w, cx)
                    })
                });
                self.format_error = result.ok().and_then(Result::err);
            }
            Cmd::FindInNote(false) if matches!(target, Target::Blank(_)) => {
                let Target::Blank(i) = target else {
                    return false;
                };
                let _ = self.desk.update(cx, |d, cx| {
                    if Target::current(d, h) == Some(target)
                        && let Some(link) = d.linked_tab(h, i)
                    {
                        d.find_linked_note(&link, w, cx);
                    }
                });
            }
            Cmd::PanStack(right) => {
                let _ = self.desk.update(cx, |d, cx| {
                    if let Some(row) = d.window_rows.get(&h.window_id()).filter(|row| row.stacked)
                        && let Some(next) = row.stack_step(right)
                    {
                        row.pan_stack(next);
                        cx.notify();
                    }
                });
                cx.notify();
            }
            Cmd::CenterStack => {
                let _ = self.desk.update(cx, |d, cx| {
                    if let Some(row) = d.window_rows.get(&h.window_id()).filter(|row| row.stacked) {
                        row.center_stack();
                        cx.notify();
                    }
                });
                cx.notify();
            }
            Cmd::Stack => {
                let _ = self.desk.update(cx, |d, cx| {
                    if let Some(row) = d.window_rows.get_mut(&h.window_id()) {
                        row.stacked = !row.stacked;
                        cx.notify();
                    }
                });
                cx.notify();
            }
            Cmd::SyncScroll => {
                let _ = self.desk.update(cx, |d, cx| d.toggle_sync_scroll(cx));
            }
            Cmd::LinkedTab => {
                let _ = self.desk.update(cx, |d, cx| {
                    let Some((tab, _)) = target.note(d, h) else {
                        return;
                    };
                    let source = tab.e.entity_id();
                    let from = match target {
                        Target::Blank(i) => d.linked_tab(h, i),
                        _ => None,
                    };
                    d.duplicate_in_window(h, source, from.as_deref(), cx);
                });
            }
            Cmd::Layouts | Cmd::LoadLayout(_) => {
                // Restoring a layout can close the initiating window. Release its
                // view before asking the main desk to check every editor.
                let owner = self.owner;
                let desk = self.desk.clone();
                let Ok((epoch, visit, saved)) = desk.read_with(cx, |d, _| {
                    let saved = match &cmd {
                        Cmd::LoadLayout(name) => d.layouts.named.get(name).cloned(),
                        _ => None,
                    };
                    (
                        d.window_epoch.clone(),
                        target.note(d, h).map(|(_, visit)| visit),
                        saved,
                    )
                }) else {
                    return false;
                };
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |_, main, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            if !std::sync::Arc::ptr_eq(&epoch, &d.window_epoch)
                                || Target::current(d, h) != Some(target)
                                || target.note(d, h).map(|(_, visit)| visit) != visit
                                || matches!(&cmd, Cmd::LoadLayout(name)
                                    if saved.as_ref() != d.layouts.named.get(name))
                                || !target.accepts(d, h, &cmd, cx, tab_count(d, h))
                            {
                                return;
                            }
                            main.activate_window();
                            d.action(cmd, main, cx);
                        });
                    });
                });
            }
            Cmd::FontLarger
            | Cmd::FontSmaller
            | Cmd::FontReset
            | Cmd::RefreshIndex
            | Cmd::SearchRebuild(_)
            | Cmd::InterfaceZoom(_)
            | Cmd::ToggleSpellcheck
            | Cmd::ToggleDefaultView
            | Cmd::SwitchTheme
            | Cmd::ThemeMode(_)
            | Cmd::DailyDate
            | Cmd::Settings
            | Cmd::Graph(false)
            | Cmd::FindTabs
            | Cmd::RecentTabs => {
                let _ = self.owner.update(cx, |_, main, cx| {
                    let _ = self.desk.update(cx, |d, cx| {
                        if Target::current(d, h) != Some(target)
                            || d.q.read(cx).is_composing()
                            || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
                        {
                            return;
                        }
                        if matches!(cmd, Cmd::DailyDate) {
                            let origin = DailyOrigin::capture(d, h, target);
                            if origin.current(d) && !d.mcp_dialog_open() {
                                main.activate_window();
                                d.start_daily_in(Some(origin), main, cx);
                            }
                            return;
                        }
                        if matches!(cmd, Cmd::FindTabs | Cmd::RecentTabs) {
                            d.show_window_tabs(cmd, h, main, cx);
                            return;
                        }
                        if matches!(cmd, Cmd::Graph(false)) {
                            main.activate_window();
                        }
                        d.action(cmd, main, cx);
                    });
                });
            }
            _ if note_path::NotePath::handles(&cmd) => {
                if let Ok(Some(path)) = self.desk.read_with(cx, |d, _| {
                    let (t, visit) = target.note(d, h)?;
                    Some(note_path::NotePath::detached(
                        d,
                        self.desk.clone(),
                        self.owner,
                        h,
                        t,
                        visit,
                    ))
                }) {
                    path.command(&cmd, w, cx);
                }
            }
            Cmd::GoBack | Cmd::GoForward => self.travel(matches!(cmd, Cmd::GoBack), 0, w, cx),
            Cmd::Cycle(_) | Cmd::TabNumber(_) => {
                let Ok(Some(next)) = self.desk.read_with(cx, |d, _| {
                    let ids = d.window_tabs(h);
                    let n = tab_count(d, h);
                    let slots = d
                        .window_rows
                        .get(&h.window_id())
                        .map(|r| r.slots.clone())
                        .unwrap_or_default();
                    let i = slots.visual(
                        match target {
                            Target::Editor(id) => ids.iter().position(|t| t.e.entity_id() == id)?,
                            Target::Blank(i) => ids.len() + i,
                        },
                        ids.len(),
                        0,
                    );
                    let next = match cmd {
                        Cmd::Cycle(true) => (i + 1) % n,
                        Cmd::Cycle(false) => (i + n - 1) % n,
                        Cmd::TabNumber(9) => n - 1,
                        Cmd::TabNumber(k) => k.saturating_sub(1),
                        _ => return None,
                    };
                    let pos = slots.logical(next, ids.len(), 0);
                    if let Some(t) = ids.get(pos) {
                        Some(Target::Editor(t.e.entity_id()))
                    } else if pos < n {
                        Some(Target::Blank(pos - ids.len()))
                    } else {
                        None
                    }
                }) else {
                    return false;
                };
                match next {
                    Target::Editor(id) => self.select(id, w, cx),
                    Target::Blank(i) => self.pick_blank(Some(i), w, cx),
                }
            }
            Cmd::StartRecording
            | Cmd::PauseRecording(_)
            | Cmd::StopRecording
            | Cmd::CancelRecording
            | Cmd::RecoverRecording => self.record_command(cmd, w, cx),
            Cmd::PausePlayback | Cmd::StopPlayback | Cmd::CopyAudioTime => {
                let copy = matches!(cmd, Cmd::CopyAudioTime);
                let result = self.owner.update(cx, |_, main, cx| {
                    self.desk.update(cx, |desk, cx| {
                        let result = desk.record_in(cmd, None, main, cx);
                        cx.notify();
                        result
                    })
                });
                self.format_error = match result {
                    Ok(Ok(Ok(()))) if copy => self
                        .desk
                        .read_with(cx, |d, _| {
                            d.appearance
                                .language
                                .text(
                                    "Ссылка на текущий момент скопирована",
                                    "Timestamp link copied",
                                )
                                .into()
                        })
                        .ok(),
                    Ok(Ok(Ok(()))) => None,
                    Ok(Ok(Err(e))) => Some(e),
                    _ => Some("Главное окно недоступно".into()),
                };
                cx.notify();
            }
            Cmd::LinkedPopout => self.duplicate_window(target, w, cx),
            Cmd::CursorLink(mode) if matches!(target, Target::Blank(_)) => {
                self.follow_mirror(mode, None, w, cx);
            }
            Cmd::Read if matches!(target, Target::Blank(_)) => {
                if let Target::Blank(i) = target {
                    self.edit_linked(i, w, cx);
                }
            }
            Cmd::Slides => self.start_show(w, cx),
            Cmd::New if matches!(target, Target::Blank(_)) => self.open_from_blank(None, w, cx),
            Cmd::Quick if matches!(target, Target::Blank(i) if self.desk.read_with(cx,|d,_|d.linked_tab(h,i).is_none()).unwrap_or(false)) => {
                self.blank.input.update(cx, |q, cx| q.focus(w, cx))
            }
            Cmd::Backlinks
            | Cmd::Unlinked
            | Cmd::History
            | Cmd::Outgoing
            | Cmd::Tags
            | Cmd::Properties
            | Cmd::AllProperties
            | Cmd::Footnotes
            | Cmd::Outline
            | Cmd::CycleRight(_)
            | Cmd::ToggleRight => {
                let _ = self.desk.update(cx, |d, cx| d.rail_command(cmd, w, cx));
            }
            Cmd::LinkedBacklinks if matches!(target, Target::Blank(_)) => {
                let _ = self.desk.update(cx, |d, cx| d.rail_command(cmd, w, cx));
            }
            Cmd::ToggleLeft | Cmd::CycleLeft(_) => self.left_command(cmd, w, cx),
            Cmd::FilesPane => self.show_files(w, cx),
            Cmd::Search => self.open_search(w, cx),
            Cmd::Bookmarks => self.toggle_marks(w, cx),
            Cmd::Bookmark => {
                let _ = self.desk.update(cx, |d, cx| {
                    if let Some((t, _)) = target.note(d, h) {
                        d.place_marks(vec![vault::MarkItem::File(t.n.path.clone())], w, cx);
                    }
                });
            }
            Cmd::MarkCursor(block) => {
                let result = self.desk.update(cx, |d, cx| {
                    let unavailable = d
                        .appearance
                        .language
                        .text("Редактор недоступен", "Editor unavailable");
                    let (t, _) = target.note(d, h).ok_or(unavailable)?;
                    let editor = target.navigation_editor(d, h, cx).ok_or(unavailable)?;
                    d.mark_editor_cursor(t.e.entity_id(), editor, block, w, cx)
                });
                self.format_error = result.ok().and_then(Result::err);
            }
            Cmd::MarkTabs => {
                let _ = self
                    .desk
                    .update(cx, |d, cx| d.mark_window_tabs(Some(h), w, cx));
            }
            Cmd::New | Cmd::RandomNote | Cmd::Today | Cmd::Nearby(_) | Cmd::UniqueNote => {
                self.window_note_command(target, cmd, w, cx)
            }
            Cmd::Quick => self.show_quick(w, cx),
            Cmd::QuickMenu => {
                let _ = self.owner.update(cx, |_, main, cx| {
                    let _ = self.desk.update(cx, |d, cx| {
                        if let Some((t, _)) = target.note(d, h) {
                            let path = t.n.path.clone();
                            d.window_file_menu(&path, Some(h), main, cx);
                        }
                    });
                });
            }
            Cmd::NewTab => self.pick_blank(None, w, cx),
            Cmd::Close if matches!(target, Target::Blank(_)) => self.close_blank(false, w, cx),
            Cmd::CloseWindow => self.finish(true, w, cx),
            Cmd::Close => {
                if let Target::Editor(id) = target {
                    self.close_note_tab(id, w, cx)
                }
            }
            Cmd::Pin => match target {
                Target::Editor(id) => self.pin_tab(id, w, cx),
                Target::Blank(i) => self.pin_link(i, None, w, cx),
            },
            Cmd::CloseOthers => self.close_neighbors(target, tab_search::Side::Others, w, cx),
            Cmd::CloseSide(right) => {
                self.close_neighbors(target, tab_search::Side::direction(right), w, cx)
            }
            Cmd::Reopen => self.reopen_local(w, cx),
            Cmd::Save => {
                self.commit(false, w, cx);
            }
            _ => {
                let Target::Editor(id) = target else {
                    return false;
                };
                match cmd {
                    Cmd::FindInNote(false) if self.readers.contains_key(&id) => {
                        self.start_reader_find(id, w, cx)
                    }
                    Cmd::FindInNote(replace) => {
                        let _ = self.desk.update(cx, |d, cx| {
                            if let Some(t) = d.window_tab(h).filter(|t| t.e.entity_id() == id) {
                                t.find_in_editor(replace, w, cx);
                            }
                        });
                    }
                    Cmd::AddProperty => self.open_fields(id, true, w, cx),
                    Cmd::NoteProperties => self.open_fields(id, false, w, cx),
                    Cmd::Templates => self.open_templates(id, w, cx),
                    Cmd::Clock(time) => {
                        let _ = self.desk.update(cx, |d, cx| {
                            self.format_error = d.insert_clock(id, time, w, cx).err();
                            cx.notify();
                        });
                    }
                    Cmd::Compose(extract) => self.compose(id, extract, w, cx),
                    Cmd::Read => self.toggle_reader(w, cx),
                    Cmd::RefreshReading => self.refresh_reader(w, cx),
                    Cmd::LinkedBacklinks => self.show_window_links(id, cx),
                    Cmd::CursorLink(mode) => {
                        let Ok(Some(result)) = self.desk.read_with(cx, |d, cx| {
                            Some(d.cursor_command(d.window_tab(h)?, mode, cx))
                        }) else {
                            return false;
                        };
                        match result {
                            Err(message) => self.format_error = Some(message),
                            Ok(command) => self.route_link(command, w, cx),
                        }
                    }
                    _ if formatting(&cmd) => {
                        let _ = self.desk.update(cx, |d, cx| {
                            self.format_error = d.format_note(id, &cmd, w, cx).err();
                            cx.notify();
                        });
                    }
                    _ => return false,
                }
            }
        }
        cx.notify();
        true
    }
}

impl Popout {
    fn window_note_command(
        &mut self,
        target: Target,
        cmd: Cmd,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank.input.read(cx).is_composing() || self.search.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let owner = self.owner;
        let desk = self.desk.clone();
        let this = cx.weak_entity();
        let Ok((epoch, origin)) = desk.read_with(cx, |d, _| {
            (
                Arc::downgrade(&d.window_epoch),
                target
                    .note(d, h)
                    .map(|(t, serial)| (t.e.entity_id(), serial, t.n.path.clone())),
            )
        }) else {
            return;
        };
        // Release the initiating window before selecting an existing editor or
        // installing a new one in that same window.
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if !epoch.ptr_eq(&Arc::downgrade(&d.window_epoch))
                        || !d.has_window(h)
                        || Target::current(d, h) != Some(target)
                        || d.jump_busy(cx)
                        || !target.accepts(d, h, &cmd, cx, tab_count(d, h))
                        || target
                            .note(d, h)
                            .map(|(t, serial)| (t.e.entity_id(), serial, t.n.path.clone()))
                            != origin
                        || !h
                            .update(cx, |_, win, _| win.is_window_active())
                            .unwrap_or(false)
                    {
                        return;
                    }
                    let current = origin.as_ref().map(|(_, _, path)| path.as_str());
                    if let Cmd::Nearby(next) = cmd {
                        let source = DailyOrigin::capture(d, h, target);
                        let anchor = crate::journal::DailyAnchor::Document(
                            h.window_id(),
                            current.unwrap_or_default().into(),
                        );
                        d.lookup_daily(anchor, next, main, cx, move |d, result, main, cx| {
                            if !source.current(d)
                                || d.jump_busy(cx)
                                || d.mcp_dialog_open()
                                || !target.accepts(d, h, &Cmd::Nearby(next), cx, tab_count(d, h))
                                || !h
                                    .update(cx, |_, win, _| win.is_window_active())
                                    .unwrap_or(false)
                                || !this
                                    .read_with(cx, |p, cx| {
                                        p.palette.is_none()
                                            && !p.blank.input.read(cx).is_composing()
                                            && !p.search.input.read(cx).is_composing()
                                    })
                                    .unwrap_or(false)
                            {
                                return;
                            }
                            let result = result
                                .unwrap_or_else(|| {
                                    Err(d
                                        .appearance
                                        .language
                                        .text(
                                            "Дневник изменился. Повторите переход",
                                            "Journal changed. Try again",
                                        )
                                        .into())
                                })
                                .and_then(|path| source.open(d, path, main, cx));
                            let _ = this.update(cx, |p, cx| {
                                p.format_error = result.err();
                                cx.notify();
                            });
                        });
                        return;
                    }
                    let result = d.journal_path(&cmd, current, main, cx).and_then(|path| {
                        if current == Some(path.as_str()) {
                            d.visit_document(&path);
                            return Ok(());
                        }
                        if !d.v.contains_note(&path) {
                            return Err("Заметка больше не доступна".into());
                        }
                        search::open_result(d, h, path, None, None, false, false, main, cx)
                    });
                    let _ = this.update(cx, |p, cx| {
                        p.format_error = result.err();
                        cx.notify();
                    });
                    cx.notify();
                });
            });
        });
    }
}

impl Popout {
    pub(crate) fn preview_cli_template(
        &mut self,
        id: EntityId,
        source: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        w.activate_window();
        if self.palette.is_some()
            || self.picture.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.blank.quick.is_some()
            || self.readers.contains_key(&id)
            || cx.has_active_drag()
        {
            self.format_error =
                Some("Завершите действие и вернитесь к редактированию заметки".into());
            cx.notify();
            return;
        }
        self.open_templates(id, w, cx);
        if self.palette.is_some() {
            self.choose_template(Some(source), true, w, cx);
        }
    }

    fn open_templates(&mut self, id: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        if self.readers.contains_key(&id) {
            return;
        }
        let h = w.window_handle();
        let desk = self.desk.clone();
        let result = self.owner.update(cx, |_, main, cx| {
            desk.update(cx, |d, cx| {
                if Target::current(d, h) != Some(Target::Editor(id)) || d.picker.is_some() {
                    return Err("Завершите действие в главном окне".to_owned());
                }
                d.template_list(id, Some(h), main, cx)
            })
        });
        match result {
            Ok(Ok(Ok(list))) => {
                self.format_error = None;
                self.start_commands(Target::Editor(id), None, false, Some(list), w, cx);
            }
            Ok(Ok(Err(e))) => self.format_error = Some(e),
            _ => self.format_error = Some("Главное окно недоступно".into()),
        }
        cx.notify();
    }

    fn back_to_templates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.palette.as_mut() else {
            return;
        };
        let Some(review) = p.review.take() else {
            return;
        };
        let query = p.input.read(cx).value();
        if let Some(i) = review.list.rows(&query).iter().position(
            |(_, cmd)| matches!(cmd,Cmd::InsertTemplate(path,..) if path == &review.plan.path),
        ) {
            p.index = i;
            p.scroll.scroll_to_item(i);
        }
        p.error.clear();
        p.input.update(cx, |q, cx| q.focus(w, cx));
        cx.notify();
    }

    fn choose_template(
        &mut self,
        path: Option<&str>,
        preview: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.palette.as_mut() else {
            return;
        };
        let Some(list) = p.templates.clone() else {
            return;
        };
        if p.input.read(cx).is_composing()
            || p.review.is_some() != path.is_none()
            || !matches!(p.target, Target::Editor(id) if !self.readers.contains_key(&id))
        {
            return;
        }
        let result = self.desk.update(cx, |d, cx| -> vault::Result<_> {
            if !p.valid(d, w.window_handle())
                || d.rename.is_some()
                || d.deleting.is_some()
                || d.picker.is_some()
                || d.manager.is_some()
            {
                return Err("Завершите текущее действие и выберите шаблон снова".into());
            }
            let review = match path {
                Some(path) => {
                    let review = d.prepare_template(&list, path, w, cx)?;
                    if preview || review.plan.preview.is_some() {
                        d.check_template_source(&review.plan, cx)?;
                        return Ok(Some(review));
                    }
                    review
                }
                None => p.review.clone().ok_or("Выберите шаблон снова")?,
            };
            d.insert_reviewed_template(&review, w, cx)?;
            Ok(None)
        });
        match result {
            Ok(Ok(Some(review))) => {
                p.review = Some(review);
                p.error.clear();
            }
            Ok(Ok(None)) => self.close_palette(w, cx),
            Ok(Err(message)) => p.error = message,
            Err(_) => p.error = "Главное окно недоступно".into(),
        }
        cx.notify();
    }
}

impl Popout {
    fn window_hover(
        &mut self,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.palette.is_some()
            || self.picture.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.blank.quick.is_some()
        {
            return Err("Finish window input first");
        }
        let owner = self.owner;
        let reply = self
            .desk
            .update(cx, |d, cx| d.mcp_hover(Some(owner), name, args, w, cx))
            .map_err(|_| "Workspace closed")??;
        if name == "desktop_hover_control" {
            cx.notify();
        }
        Ok(reply)
    }

    pub(crate) fn mcp_blank_panel(
        &mut self,
        read_match: &mut Option<crate::search_navigation::MatchRead>,
        slot: usize,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.blank.active != Some(slot) {
            return Err("Select the window tab first");
        }
        match name {
            "desktop_bookmarks" | "desktop_bookmark_control" => {
                self.mcp_visit_bookmark(Target::Blank(slot), name, args, w, cx)
            }
            "desktop_closed_tabs" | "desktop_reopen" | "desktop_forget_closed" => {
                self.mcp_closed(Target::Blank(slot), name, args, w, cx)
            }
            "desktop_hover" | "desktop_hover_control" => self.window_hover(name, args, w, cx),
            "desktop_search" | "desktop_search_control" => {
                self.mcp_window_search(read_match, Target::Blank(slot), name, args, w, cx)
            }
            _ => Err("This operation needs an editor"),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn mcp_command(
        &mut self,
        read_match: &mut Option<crate::search_navigation::MatchRead>,
        files: &mut Option<bases::FileRequest>,
        shortcut_open: &mut Option<ShortcutOpen>,
        id: EntityId,
        slot: Option<usize>,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let handle = w.window_handle();
        let target = slot.map(Target::Blank).unwrap_or(Target::Editor(id));
        if matches!(name, "desktop_slides" | "desktop_slide_control") {
            if self.id != Some(id) || self.blank.active.is_some() || slot.is_some() {
                return Err("Focus the presentation source first");
            }
            use slides::mcp::Dispatch;
            let (reply, action) = self
                .desk
                .read_with(cx, |d, cx| {
                    let show = d.window_slides.get(&handle.window_id());
                    if show.is_some_and(|s| s.source != id || !d.workspace.slides)
                        || d.window_tab(handle).is_none_or(|t| t.e.entity_id() != id)
                    {
                        return Err("Presentation source changed");
                    }
                    let source = d.window_tab(handle).filter(|_| {
                        show.is_none()
                            && Target::current(d, handle) == Some(target)
                            && self.presentation_ready(cx)
                            && target.accepts(d, handle, &Cmd::Slides, cx, tab_count(d, handle))
                    });
                    slides::mcp::request(d, show, source, name, args, w, cx)
                })
                .map_err(|_| "Workspace closed")??;
            match action {
                Some(Dispatch::Start) => {
                    self.start_show(w, cx);
                    if !self
                        .desk
                        .read_with(cx, |d, _| {
                            d.window_slides
                                .get(&handle.window_id())
                                .is_some_and(|s| s.source == id)
                        })
                        .unwrap_or(false)
                    {
                        return Err("Failed to open presentation");
                    }
                }
                Some(Dispatch::Step(action)) => self.step_show(action, w, cx),
                None => {}
            }
            return Ok(reply);
        }
        if matches!(name, "desktop_bookmarks" | "desktop_bookmark_control") {
            return self.mcp_visit_bookmark(target, name, args, w, cx);
        }
        if matches!(
            name,
            "desktop_closed_tabs" | "desktop_reopen" | "desktop_forget_closed"
        ) {
            return self.mcp_closed(target, name, args, w, cx);
        }
        if matches!(name, "desktop_navigation" | "desktop_travel") {
            return self.mcp_navigation(target, name, args, w, cx);
        }
        if matches!(name, "desktop_hover" | "desktop_hover_control") {
            if self.blank.active != slot || (slot.is_none() && self.id != Some(id)) {
                return Err("Focus the window tab first");
            }
            return self.window_hover(name, args, w, cx);
        }
        if matches!(name, "desktop_search" | "desktop_search_control") {
            return self.mcp_window_search(read_match, target, name, args, w, cx);
        }
        if matches!(name, "desktop_tags" | "desktop_tags_control") {
            return self.mcp_window_tags(target, id, name, args, w, cx);
        }
        if let Some(i) = slot {
            if self.blank.active != Some(i)
                || self.blank.input.read(cx).is_composing()
                || self.blank.quick.is_some()
            {
                return Err("Focus the linked tab and finish input first");
            }
            if matches!(name, "desktop_find" | "desktop_find_control") {
                if self.palette.is_some()
                    || self.picture.is_some()
                    || self.field_sheet.is_some()
                    || self.link_choice.is_some()
                    || self.search.input.read(cx).is_composing()
                {
                    return Err("Close window dialogs first");
                }
                return self
                    .desk
                    .update(cx, |d, cx| {
                        if Target::current(d, handle) != Some(target)
                            || d.window_slides.contains_key(&handle.window_id())
                        {
                            return Err("Window target unavailable");
                        }
                        let link = d
                            .linked_tab(handle, i)
                            .filter(|l| l.source == id)
                            .ok_or("Linked tab changed")?;
                        d.link_find(&link, name, args, w, cx)
                    })
                    .map_err(|_| "Workspace closed")?;
            }
        }
        if matches!(name, "desktop_find" | "desktop_find_control") {
            return self.mcp_window_find(id, name, args, w, cx);
        }
        if matches!(
            name,
            "desktop_note_cards"
                | "desktop_card_control"
                | "desktop_note_markers"
                | "desktop_marker_control"
                | "desktop_note_links"
                | "desktop_preview_link"
                | "desktop_follow_link"
                | "desktop_query_blocks"
                | "desktop_query_control"
                | "desktop_base_embeds"
                | "desktop_base_embed_control"
        ) {
            if self.id != Some(id)
                || self.blank.active.is_some()
                || self.field_sheet.is_some()
                || self.palette.is_some()
                || self.picture.is_some()
                || self.link_choice.is_some()
                || self.search.input.read(cx).is_composing()
            {
                return Err("Focus the note and finish editing first");
            }
            let (reply, route) = self
                .desk
                .update(cx, |d, cx| {
                    let t = d
                        .window_tab(handle)
                        .filter(|t| t.e.entity_id() == id)
                        .ok_or("Note changed")?;
                    let reader = match self.readers.get(&id) {
                        Some(r) if r.current_for(t, cx) => Some((r.rows.as_slice(), &r.sources)),
                        Some(_) => return Err("Wait for reader refresh"),
                        None => None,
                    };
                    if matches!(
                        name,
                        "desktop_note_links"
                            | "desktop_preview_link"
                            | "desktop_follow_link"
                            | "desktop_note_cards"
                            | "desktop_card_control"
                            | "desktop_note_markers"
                            | "desktop_marker_control"
                    ) {
                        use crate::preview::NoteAction;
                        let (reply, action) = d.mcp_note_links(
                            Some((id, reader)),
                            self.readers
                                .get(&id)
                                .map(|r| &r.history)
                                .or_else(|| self.card_trail(t, cx)),
                            name,
                            args,
                            w,
                            cx,
                        )?;
                        if let Some(
                            action @ (NoteAction::EditorJump(..) | NoteAction::EditorTask(_)),
                        ) = action
                        {
                            d.apply_editor_marker(action, id, w, cx)?;
                            return Ok((reply, None));
                        }
                        let origin = reader.map(|(_, sources)| {
                            links::Origin::Reading(id, Arc::downgrade(sources))
                        });
                        return Ok((reply, action.map(|act| (act, origin))));
                    }
                    d.mcp_note_blocks(
                        read_match,
                        bases::Host::Window(id),
                        reader,
                        None,
                        files,
                        name,
                        args,
                        w,
                        cx,
                    )
                    .map(|reply| (reply, None))
                })
                .map_err(|_| "Owner closed")??;
            if let Some((action, origin)) = route {
                use crate::preview::NoteAction;
                match action {
                    NoteAction::CardMarker(page, marker, toggle) => {
                        self.card_marker(id, page, marker, toggle, w, cx)
                    }
                    NoteAction::CardTaskHistory(page, task, redo) => {
                        if !self.card_task(id, task, Some(page), Some(redo), w, cx) {
                            return Err("Task history changed. Refresh desktop_note_cards");
                        }
                    }
                    NoteAction::CardTask(page, task) => {
                        if !self.card_task(id, task, Some(page), None, w, cx) {
                            return Err("Card task not applied. Refresh desktop_note_cards");
                        }
                    }
                    NoteAction::CardPicture(_, path) => self.enlarge_picture(path, w, cx),
                    NoteAction::CardLink(page, cmd) => {
                        self.route_embedded_link(cmd, Some(page), w, cx)
                    }
                    NoteAction::Command(Cmd::SearchTag(tag, toggle)) => {
                        self.search_tag(&tag, toggle, w, cx)
                    }
                    NoteAction::ReaderTaskHistory(task, redo) => {
                        if !self.reader_task(id, task, Some(redo), w, cx) {
                            return Err("Task history changed. Refresh desktop_note_markers");
                        }
                    }
                    NoteAction::Command(Cmd::ToggleTask(task)) => {
                        if !self.reader_task(id, task, None, w, cx) {
                            return Err("Task not applied. Check the source and refresh markers");
                        }
                    }
                    NoteAction::Command(cmd) => self.route_from(cmd, origin, None, w, cx),
                    NoteAction::ReaderSource(target, action) => {
                        let run = self.reader_source_runner(id, Some(target), cx);
                        run(action, w, cx);
                    }
                    NoteAction::ReaderJump(row) => self.follow_reader_marker(id, row, w, cx),
                    _ => return Err("Editor marker unavailable"),
                }
            }
            if matches!(name, "desktop_base_embed_control" | "desktop_query_control") {
                if args["operation"] == "reveal"
                    && let Some(reader) = self.readers.get_mut(&id)
                {
                    let row = args["row"].as_u64().ok_or("Missing row")? as usize;
                    Desk::reveal_reading_row(&mut reader.rows, row);
                    reader.scroll.remember_folds(&reader.rows);
                    reader.scroll.scroll_to_top_of_item(row);
                }
                cx.notify();
            }
            return Ok(reply);
        }
        if matches!(name, "desktop_media_embeds" | "desktop_open_embed") {
            return self.mcp_embeds(id, name, args, w, cx);
        }
        if matches!(name, "desktop_picture" | "desktop_picture_control") {
            let owner = if let Some(i) = slot {
                self.desk
                    .read_with(cx, |d, _| {
                        let link = d.linked_tab(handle, i)?;
                        (link.source == id && self.blank.active == Some(i))
                            .then_some(link.editor()?.entity_id())
                    })
                    .ok()
                    .flatten()
            } else {
                self.id
                    .filter(|owner| *owner == id && self.blank.active.is_none())
            };
            let picture = self
                .picture
                .as_ref()
                .filter(|p| Some(p.id) == owner && args["path"] == p.path)
                .ok_or("Picture not open in requested note")?;
            if args["detached"] == true {
                return Err("Use either view or detached");
            }
            if args["operation"] == "detach" {
                if args.get("x").is_some()
                    || args.get("y").is_some()
                    || !self.detach_note_picture(w, cx)
                {
                    return Err(
                        "Cannot detach this image. Check the source tab and existing windows",
                    );
                }
                return Ok(serde_json::json!({"pending":true}));
            }
            if args["operation"] == "close" {
                self.close_picture(cx);
                return Ok(serde_json::json!({"closed":true}));
            }
            let state = self
                .desk
                .read_with(cx, |d, _| {
                    picture.viewport.mcp(name, args, &d.pictures, &picture.path)
                })
                .map_err(|_| "Owner closed")??;
            if name == "desktop_picture_control" {
                cx.notify();
            }
            return Ok(state);
        }
        if !matches!(
            name,
            "desktop_commands"
                | "desktop_execute"
                | "desktop_palette"
                | "desktop_follow_shortcut"
                | "desktop_extensions"
        ) {
            return self.mcp_picker(target, name, args, w, cx);
        }
        if (slot.is_none() && self.id != Some(id))
            || self.blank.active != slot
            || self.field_sheet.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.search.input.read(cx).is_composing()
        {
            return Err("Focus the requested note and close popout dialogs first");
        }
        let reading = slot.is_none() && self.readers.contains_key(&id);
        let (page, action) = self
            .desk
            .read_with(cx, |desk, cx| {
                if desk.mcp_dialog_open()
                    || Target::current(desk, handle) != Some(target)
                    || desk.window_slides.contains_key(&handle.window_id())
                {
                    return Err("Window target unavailable");
                }
                let (tab, _) = target.note(desk, handle).ok_or("Note closed")?;
                if tab.e.entity_id() != id || tab.opening || tab.e.read(cx).is_composing() {
                    return Err("Editor busy");
                }
                let count = tab_count(desk, handle);
                let available = |cmd: &Cmd| {
                    let allowed = match cmd {
                        Cmd::Folder | Cmd::Extension(..) | Cmd::LocalLinkHistory(_) => false,
                        Cmd::RefreshReading => reading,
                        Cmd::Reopen => self.closed.available(),
                        Cmd::GoBack => self.trail.available(true),
                        Cmd::GoForward => self.trail.available(false),
                        _ => true,
                    };
                    allowed
                        && (!reading || reader_command(cmd))
                        && target.accepts(desk, handle, cmd, cx, count)
                };
                if matches!(
                    name,
                    "desktop_palette" | "desktop_follow_shortcut" | "desktop_extensions"
                ) {
                    let context = shortcut_context(desk, handle, target)
                        .ok_or("Window target unavailable")?;
                    let allowed = |cmd: &Cmd| match cmd {
                        Cmd::Extension(..) => {
                            history_available(
                                cmd,
                                self.closed.available(),
                                (self.trail.available(true), self.trail.available(false)),
                            ) && target.accepts(desk, handle, cmd, cx, count)
                        }
                        _ => available(cmd),
                    };
                    if name == "desktop_extensions" {
                        let page = crate::mcp_session::extension_command_page(
                            desk, args, "window", &context, allowed,
                        )?;
                        return Ok((Some(page), None));
                    }
                    if name == "desktop_palette" {
                        return Ok((Some(desk.palette_page(args, &context, allowed)?), None));
                    }
                    let cmd = desk.checked_shortcut(args, &context)?;
                    if !allowed(&cmd) || cx.has_active_drag() {
                        return Err("Window shortcut unavailable");
                    }
                    if let Some(request) = ShortcutOpen::capture(desk, handle, target, &cmd) {
                        *shortcut_open = Some(request);
                        return Ok((Some(serde_json::Value::Null), None));
                    }
                    return Ok((None, Some((cmd, None))));
                }
                let view = target.command_view(desk, handle, reading, self.left_key().is_some());
                if name == "desktop_commands" {
                    return Ok((
                        Some(crate::mcp_session::command_page(
                            desk, args, view, available,
                        )),
                        None,
                    ));
                }
                let cmd = crate::mcp_session::resolve_command(desk, args, view, available)?;
                let focus = if !reading
                    && (formatting(&cmd) || matches!(cmd, Cmd::CursorLink(_) | Cmd::CursorTag(_)))
                {
                    Some(
                        target
                            .navigation_editor(desk, handle, cx)
                            .ok_or("Wait for the requested editor")?,
                    )
                } else {
                    None
                };
                Ok((None, Some((cmd, focus))))
            })
            .map_err(|_| "Workspace closed")??;
        if let Some(page) = page {
            return Ok(page);
        }
        let (cmd, editor) = action.ok_or("Missing action")?;
        if matches!(cmd, Cmd::LocalGraphWindow) {
            let key = self
                .owner
                .update(cx, |_, main, cx| {
                    self.desk
                        .update(cx, |d, cx| {
                            let tab = d
                                .graph_editor_note(Some(handle))
                                .filter(|t| {
                                    t.e.entity_id() == id
                                        && Target::current(d, handle) == Some(target)
                                })
                                .ok_or("Window target changed")?;
                            let key = d.local_graph_window_at(
                                Some(handle),
                                tab.n.path.clone(),
                                true,
                                main,
                                cx,
                            )?;
                            d.remember_command(&cmd);
                            cx.notify();
                            Ok::<_, &'static str>(key)
                        })
                        .map_err(|_| "Workspace closed")?
                })
                .map_err(|_| "Main window closed")??;
            return Ok(serde_json::json!({"dispatched":true,"window":key}));
        }
        if let Some(editor) = editor {
            editor.update(cx, |e, cx| e.focus(w, cx));
        }
        let shortcut = if let Cmd::Extension(package, command) = &cmd {
            Some(
                serde_json::json!({"dispatched":true,"id":crate::extensions::command_id(package,command),"builtin":command.action}),
            )
        } else {
            None
        };
        if !self.window_command(cmd, Source::Key(false), w, cx) {
            return Err("Window declined command");
        }
        if let Some(reply) = shortcut {
            cx.notify();
            return Ok(reply);
        }
        cx.notify();
        Ok(serde_json::json!({"dispatched":true}))
    }
}

impl Popout {
    fn mcp_picker(
        &mut self,
        target: Target,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let h = w.window_handle();
        let extended = name == "desktop_picker"
            && ["section", "token", "itemOffset"]
                .iter()
                .any(|k| args.get(*k).is_some());
        if self.link_choice.is_some() {
            return self.mcp_link_choice(target, name, args, w, cx);
        }
        let p = self.palette.as_ref().ok_or("No popout picker open")?;
        if p.target != target
            || self
                .blank
                .active
                .map(Target::Blank)
                .or_else(|| self.id.map(Target::Editor))
                != Some(target)
        {
            return Err("Focus the requested note first");
        }
        let command_picker =
            !p.tab_menu && p.jump.is_none() && p.templates.is_none() && p.review.is_none();
        if extended && p.jump.is_none() && p.templates.is_none() && !command_picker {
            return Err("Sections require a command picker");
        }
        let (rows, stale) = self
            .desk
            .read_with(cx, |d, cx| {
                (p.valid(d, h) && !d.mcp_dialog_open()).then(|| {
                    let stale = p
                        .slash
                        .as_ref()
                        .is_some_and(|s| !d.window_tab(h).is_some_and(|t| s.valid(d, t, cx)));
                    (p.rows(d, h, self.left_key().is_some(), cx), stale)
                })
            })
            .map_err(|_| "Workspace closed")?
            .ok_or("Picker target changed")?;
        let input = p.input.read(cx);
        let query = input.value().to_string();
        let busy = input.is_composing() || p.jump.as_ref().is_some_and(|jump| jump.pending());
        let (token, template) = crate::mcp_session::picker_snapshot(
            p.input.entity_id(),
            &query,
            &rows,
            p.review.as_deref(),
        );
        let token = if command_picker {
            self.desk
                .read_with(cx, |d, _| {
                    crate::mcp_session::command_picker_token(d, &token)
                })
                .map_err(|_| "Workspace closed")?
        } else {
            token
        };
        let jump_stale = p.jump.as_ref().is_some_and(|jump| {
            !self
                .desk
                .read_with(cx, |d, cx| {
                    target.navigation_editor(d, h, cx).is_some_and(|editor| {
                        jump.matches_editor(&editor, cx)
                            && jump.reading
                                == (matches!(target, Target::Editor(_))
                                    && self.readers.contains_key(&editor.entity_id()))
                    })
                })
                .unwrap_or(false)
        });
        let token = if let Some(jump) = &p.jump {
            jump.page_token(&token, p.index, jump_stale)
        } else {
            token
        };
        let blocked = |cmd: &Cmd| matches!(cmd, Cmd::Folder | Cmd::Extension(..));
        if name == "desktop_picker" {
            if p.templates.is_some() {
                return picker::templates::TemplatePage {
                    query: &query,
                    token: &token,
                    busy,
                    error: &p.error,
                    rows: &rows,
                    viewport: hotkeys::PickerViewport::new(&p.scroll, rows.len(), p.index),
                    review: template,
                    review_scroll: p.review.as_ref().map(|r| r.scroll_info()),
                }
                .read(args);
            }
            if let Some(jump) = &p.jump {
                return crate::go_to::JumpPage {
                    target: jump,
                    token: &token,
                    query: &query,
                    rows: &rows,
                    busy,
                    stale: jump_stale,
                    error: &p.error,
                    language: self
                        .desk
                        .read_with(cx, |d, _| d.appearance.language)
                        .unwrap_or_default(),
                    viewport: hotkeys::PickerViewport::new(&p.scroll, rows.len(), p.index),
                }
                .read(args);
            }
            if command_picker {
                return self
                    .desk
                    .read_with(cx, |d, _| {
                        hotkeys::PalettePage {
                            viewport: hotkeys::PickerViewport::new(&p.scroll, rows.len(), p.index),
                            query: &query,
                            rows: &rows,
                            selected: p.index.min(rows.len().saturating_sub(1)),
                            busy,
                            stale,
                            error: &p.error,
                            token: &token,
                            slash: p.slash.is_some(),
                            view: p
                                .target
                                .command_view(d, h, p.reading, self.left_key().is_some()),
                        }
                        .read(d, args)
                    })
                    .map_err(|_| "Workspace closed")?;
            }
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let limit = args["limit"].as_u64().unwrap_or(25) as usize;
            let entries = self
                .desk
                .read_with(cx, |d, _| {
                    rows.iter().enumerate().skip(offset).take(limit).map(|(index,(label,cmd))| {
                    let pinned = if !busy && !blocked(cmd) && !p.tab_menu && p.jump.is_none()
                        && p.templates.is_none() && p.review.is_none() {
                        d.command_pin_state(cmd)
                    } else {None};
                    json!({"index":index,"label":label.chars().take(512).collect::<String>(),
                        "available":!blocked(cmd)&&!busy,"pinned":pinned})
                }).collect::<Vec<_>>()
                })
                .map_err(|_| "Workspace closed")?;
            return Ok(
                json!({"selected":(p.index<rows.len()).then_some(p.index),"query":query,"token":token,"template":template,"pending":busy,"error":p.error,"canCreate":false,
                "rows":entries,"total":rows.len(),"nextOffset":(offset+limit<rows.len()).then_some(offset+limit)}),
            );
        }
        if busy || args["token"] != token {
            return Err("Picker busy or changed. Inspect desktop_picker again.");
        }
        if jump_stale && name != "desktop_dismiss" {
            return Err("Jump source changed. Dismiss and reopen.");
        }
        if stale && name != "desktop_dismiss" {
            return Err("Slash origin changed. Dismiss and reopen.");
        }
        match name {
            "desktop_slash_literal" if command_picker && p.slash.is_some() => {
                let suffix = slash::literal_suffix(args, rows.is_empty())?;
                self.slash_literal(suffix, w, cx);
                if self.palette.is_some() {
                    return Err("Slash insertion unavailable");
                }
            }
            "desktop_picker_button" if command_picker && p.slash.is_none() => {
                let index = args["index"].as_u64().ok_or("Missing button index")? as usize;
                let next = self
                    .desk
                    .read_with(cx, |d, _| {
                        hotkeys::CommandQuery::parse(&query).button(d.appearance.language, index)
                    })
                    .map_err(|_| "Workspace closed")??;
                let p = self.palette.as_mut().ok_or("Picker closed")?;
                p.index = 0;
                p.scroll = ScrollHandle::new();
                p.error.clear();
                p.input.update(cx, |field, cx| {
                    field.set_value(next, w, cx);
                    field.focus(w, cx);
                });
            }
            "desktop_dismiss" => self.close_palette(w, cx),
            "desktop_preview_template" | "desktop_choose"
                if p.templates.is_some() && p.review.is_none() =>
            {
                let index = args["index"].as_u64().ok_or("Missing template index")? as usize;
                let Some((_, Cmd::InsertTemplate(path, ..))) = rows.get(index) else {
                    return Err("Unknown template");
                };
                self.choose_template(Some(path), name == "desktop_preview_template", w, cx);
                return picker::templates::result(
                    self.palette.is_none(),
                    self.palette.as_ref().is_some_and(|p| p.review.is_some()),
                );
            }
            "desktop_template_back" if p.review.is_some() => self.back_to_templates(w, cx),
            "desktop_confirm_template" if p.review.is_some() => {
                self.choose_template(None, false, w, cx);
                return picker::templates::result(self.palette.is_none(), false);
            }
            "desktop_filter" if p.review.is_none() => {
                let value = args["query"].as_str().ok_or("Missing query")?;
                if value.chars().any(char::is_control) {
                    return Err("Use a single line");
                }
                p.input
                    .clone()
                    .update(cx, |input, cx| input.set_value(value.to_owned(), w, cx));
                if let Some(p) = &mut self.palette {
                    p.index = 0;
                    p.scroll.scroll_to_item(0);
                }
            }
            "desktop_picker_hotkey" if command_picker => {
                let index = args["index"].as_u64().ok_or("Missing index")? as usize;
                let (_, cmd) = rows.get(index).ok_or("Unknown row")?;
                self.palette_hotkey(index, cmd, w, cx)?;
            }
            "desktop_picker_pin" if p.review.is_none() => {
                let index = args["index"].as_u64().ok_or("Missing index")? as usize;
                let desired = args["pinned"].as_bool().ok_or("Missing pinned")?;
                let (_, cmd) = rows.get(index).ok_or("Unknown row")?;
                if blocked(cmd) && !matches!(cmd, Cmd::Extension(..)) {
                    return Err("Unavailable row");
                }
                self.set_palette_pin(index, cmd, desired, w, cx)?;
            }
            "desktop_picker_scroll" if p.review.is_some() && !cx.has_active_drag() => {
                let reply = p
                    .review
                    .as_ref()
                    .ok_or("Review closed")?
                    .scroll_request(args);
                cx.notify();
                return reply;
            }
            "desktop_picker_scroll"
                if command_picker
                    || p.jump.is_some()
                    || p.templates.is_some() && p.review.is_none() =>
            {
                if cx.has_active_drag() {
                    return Err("Finish dragging before scrolling");
                }
                let y = hotkeys::PickerViewport::new(&p.scroll, rows.len(), p.index)
                    .scroll_to(&args["scrollY"])?;
                cx.notify();
                return Ok(json!({"dispatched":true,"scrollY":y}));
            }
            "desktop_picker_select" if p.review.is_none() => {
                let index = hotkeys::PickerViewport::new(&p.scroll, rows.len(), p.index).select(
                    args,
                    command_picker || p.jump.is_some() || p.templates.is_some(),
                )?;
                let p = self.palette.as_mut().ok_or("Picker closed")?;
                p.index = index;
                p.scroll.scroll_to_item(index);
            }
            "desktop_choose" if p.review.is_none() => {
                let index = args["index"].as_u64().ok_or("Missing index")? as usize;
                let (_, cmd) = rows.get(index).ok_or("Unknown row")?;
                if let Some(p) = &mut self.palette
                    && p.jump.is_some()
                {
                    p.index = index;
                }
                if blocked(cmd) || !self.window_command(cmd.clone(), Source::Palette, w, cx) {
                    return Err("Unavailable row");
                }
            }
            _ => return Err("Action unavailable in this picker"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}

fn shortcut_context(d: &Desk, h: AnyWindowHandle, target: Target) -> Option<String> {
    let (tab, visit) = target.note(d, h)?;
    Some(crate::mcp_session::digest_hex(
        &serde_json::json!([
            "popout",
            format!("{:?}", h.window_id()),
            format!("{:?}", tab.e.entity_id()),
            tab.n.path,
            visit,
            match target {
                Target::Blank(i) => Some(i),
                _ => None,
            },
        ])
        .to_string(),
    ))
}

#[derive(Clone)]
pub(crate) struct DailyOrigin {
    handle: AnyWindowHandle,
    target: Target,
    context: Option<String>,
    blank: Option<crate::tabs::QuickTab>,
    epoch: std::sync::Weak<()>,
}

impl DailyOrigin {
    fn capture(d: &mut Desk, handle: AnyWindowHandle, target: Target) -> Self {
        let blank = match target {
            Target::Blank(i) if d.linked_tab(handle, i).is_none() => Some(
                d.window_rows
                    .entry(handle.window_id())
                    .or_default()
                    .quick_tabs
                    .entry(i)
                    .or_default()
                    .clone(),
            ),
            _ => None,
        };
        Self {
            handle,
            target,
            blank,
            context: shortcut_context(d, handle, target),
            epoch: Arc::downgrade(&d.window_epoch),
        }
    }

    pub(crate) fn current(&self, d: &Desk) -> bool {
        self.epoch.ptr_eq(&Arc::downgrade(&d.window_epoch))
            && d.has_window(self.handle)
            && !d.window_slides.contains_key(&self.handle.window_id())
            && Target::current(d, self.handle) == Some(self.target)
            && shortcut_context(d, self.handle, self.target) == self.context
            && match (&self.blank, self.target) {
                (Some(slot), Target::Blank(i)) => {
                    d.linked_tab(self.handle, i).is_none()
                        && d.window_rows
                            .get(&self.handle.window_id())
                            .and_then(|row| row.quick_tabs.get(&i))
                            .is_some_and(|active| std::rc::Rc::ptr_eq(active, slot))
                }
                _ => self.context.is_some(),
            }
            && self
                .target
                .note(d, self.handle)
                .is_none_or(|(t, _)| !t.opening)
    }

    pub(crate) fn open(
        &self,
        d: &mut Desk,
        path: String,
        main: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        if !self.current(d) || !d.v.contains_note(&path) || d.jump_busy(cx) {
            return Err(d
                .appearance
                .language
                .text(
                    "Проверьте исходную вкладку и заметку",
                    "Check the original tab and note",
                )
                .into());
        }
        search::open_result(d, self.handle, path, None, None, false, false, main, cx)?;
        let _ = self.handle.update(cx, |_, win, _| win.activate_window());
        Ok(())
    }

    pub(crate) fn restore_focus(&self, d: &Desk, cx: &mut Context<Desk>) {
        if self.current(d) {
            let _ = self.handle.update(cx, |_, win, _| win.activate_window());
        }
    }
}

pub(crate) struct ShortcutOpen {
    handle: AnyWindowHandle,
    target: Target,
    context: String,
    command: Cmd,
    session: std::sync::Weak<()>,
}

impl ShortcutOpen {
    fn capture(d: &Desk, handle: AnyWindowHandle, target: Target, cmd: &Cmd) -> Option<Self> {
        let Cmd::Extension(id, command) = cmd else {
            return None;
        };
        let Cmd::Open(_) = d.package_builtin(id, command)? else {
            return None;
        };
        Some(Self {
            handle,
            target,
            context: shortcut_context(d, handle, target)?,
            command: cmd.clone(),
            session: std::sync::Arc::downgrade(&d.vault_session),
        })
    }

    pub(crate) fn finish(
        self,
        d: &mut Desk,
        main: &mut Window,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        let h = self.handle;
        if !self
            .session
            .ptr_eq(&std::sync::Arc::downgrade(&d.vault_session))
            || Target::current(d, h) != Some(self.target)
            || shortcut_context(d, h, self.target).as_ref() != Some(&self.context)
            || d.window_slides.contains_key(&h.window_id())
            || !self
                .target
                .accepts(d, h, &self.command, cx, tab_count(d, h))
        {
            return Err("Window shortcut changed. Refresh desktop_palette");
        }
        let Cmd::Extension(id, command) = &self.command else {
            return Err("Invalid shortcut");
        };
        let Some(Cmd::Open(path)) = d.package_builtin(id, command) else {
            return Err("Note unavailable");
        };
        search::open_result(d, h, path, None, None, false, false, main, cx)
            .map_err(|_| "Could not open the shortcut note")?;
        d.remember_command(&self.command);
        cx.notify();
        Ok(
            serde_json::json!({"dispatched":true,"id":crate::extensions::command_id(id,command),"builtin":command.action}),
        )
    }
}
