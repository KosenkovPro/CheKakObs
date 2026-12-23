#![windows_subsystem = "windows"]
use gpui::{prelude::*, *};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::{
    Root, Theme, ThemeMode,
    input::{Editor, EditorState, Input, InputState},
};
use std::sync::Arc;
use vault::{Draft, Note, Snapshot, Vault};
mod autosave;
mod backlinks;
mod bases;
mod board;
mod bookmarks;
mod composer;
mod conflict;
mod empty_tabs;
mod figures;
mod footnotes;
mod formatting;
mod graph;
mod grid;
mod linked_backlinks;
mod note_header;
use grid::PaneTarget;
mod groups;
mod hotkeys;
mod icons;
mod mark_edit;
mod sidebar;
use vault::RightTab;
mod journal;
mod layout;
mod live;
mod live_cards;
mod live_media;
mod live_table;
mod navigation;
mod outline;
mod pairing;
mod paste_picture;
mod pdf;
mod picker;
mod pictures;
mod placement;
mod popout;
mod preview;
mod projection;
mod properties;
mod publish;
mod query_blocks;
mod reading;
mod recorder;
mod reload;
use icons::Icon;
mod drag_scroll;
mod file_tabs;
mod file_window;
mod pane_file;
mod rename;
mod reopen;
mod search_navigation;
mod search_panel;
mod settings;
mod slash;
mod slides;
mod stack;
mod tabs;
mod tags;
mod tree_selection;
mod web;
mod wiki;
mod words;
mod workspace;
struct Tab {
    footer: Option<backlinks::Panel>,
    show_footer: bool,
    popout: Option<AnyWindowHandle>,
    popout_selected: bool,
    popout_order: usize,
    opening: bool,
    reading: bool,
    outline: outline::Tree,
    reading_scroll: reading::Viewport,
    live: live::Index,
    counts: Option<words::Counter>,
    pinned: bool,
    draft: Option<Draft>,
    conflict: Option<String>,
    n: Note,
    e: Entity<EditorState>,
}
struct Desk {
    file_host: Option<file_window::Host>,
    files_out: file_window::Windows,
    autosave: autosave::Schedule,
    pending_save: Option<autosave::Pending>,
    review: Option<conflict::Review>,
    hover: Option<preview::Hover>,
    footnote_panel: bool,
    footnote_list: std::cell::RefCell<footnotes::List>,
    stacked: bool,
    labels: stack::Labels,
    strips: [tabs::Strip; 2],
    split: Option<groups::Pane>,
    grid: grid::Grid,
    outline_panel: Option<Entity<InputState>>,
    tags: Option<tags::Panel>,
    layouts: vault::Layouts,
    manager: Option<layout::Manager>,
    layout_error: Option<String>,
    widths: [u16; 2],
    resize: Option<(usize, Pixels, u16)>,
    view_focus: FocusHandle,
    appearance: vault::Appearance,
    workspace: vault::Workspace,
    preferences_window: Option<AnyWindowHandle>,
    tab_menu: bool,
    bookmarks: bool,
    mark_edit: Option<mark_edit::Edit>,
    graph: Option<graph::Graph>,
    graph_tab: Option<graph::Graph>,
    move_log: Option<Vec<String>>,
    rename: Option<rename::Rename>,
    move_progress: Option<String>,
    v: std::sync::Arc<Vault>,
    tabs: Vec<Tab>,
    closed: Vec<reopen::Closed>,
    recent_documents: Vec<String>,
    quick_index: vault::quick::Index,
    active: usize,
    q: Entity<InputState>,
    term: String,
    empty_tabs: Vec<bool>,
    popouts: Vec<AnyWindowHandle>,
    window_epoch: Arc<()>,
    window_rows: std::collections::HashMap<WindowId, tabs::WindowRow>,
    window_blanks: std::collections::HashMap<WindowId, Vec<bool>>,
    file_slots: Vec<(String, usize)>,
    empty_slots: vault::EmptySlots,
    parked_query: Option<String>,
    search_open: bool,
    offset: usize,
    paths: std::rc::Rc<Vec<String>>,
    tree_cache: Option<tree_selection::Snapshot>,
    selection: tree_selection::Selection,
    tree_scroll: UniformListScrollHandle,
    tree_motion: drag_scroll::Motion,
    status: String,

    page: Vec<vault::ReadingLine>,
    embeds: reading::Embeds,
    pictures: pictures::Cache,
    figures: figures::Cache,
    bases: Vec<vault::BaseState>,
    base: Option<bases::View>,
    boards: Vec<vault::BoardState>,
    board: Option<board::View>,
    audio: recorder::Audio,
    publish: Option<publish::Panel>,
    pairing: Option<pairing::Panel>,
    web: web::Tabs,
    slides: Option<slides::Show>,
    pdf: pdf::Pdf,
    zoom: Option<String>,
    live_task_origin: Option<(EntityId, gpui_component::input::Rope)>,
    undo_task: Option<vault::Task>,
    redo_task: Option<vault::Task>,
    results: Option<vault::Results>,
    partial_results: Option<vault::Results>,
    search_index: vault::SearchIndex,
    search_panel: search_panel::Panel,
    case_sensitive: bool,
    cancel_search: Arc<std::sync::atomic::AtomicBool>,
    sidebar: sidebar::State,
    backlinks: Option<backlinks::Panel>,
    linked_backlinks: Vec<linked_backlinks::Linked>,
    left: bool,
    right: bool,
    deleting: Option<(String, String)>,
    trash: Option<Vec<vault::Deleted>>,
    drafts: Option<Vec<Snapshot>>,
    history: Option<Vec<Snapshot>>,
    picker: Option<picker::Picker>,
    wiki: wiki::Wiki,
    back: Vec<vault::Visit>,
    ahead: Vec<vault::Visit>,
    pending_hit: Option<Task<()>>,
    query_id: u64,
    collapsed: std::collections::BTreeSet<String>,
}
enum PreparedOpen {
    Note(Note),
    Canvas(Box<board::View>),
}
#[derive(Clone)]
enum Cmd {
    NewTab,
    SelectEmpty(usize),
    NewOtherTab,
    FilesPane,
    SearchPane,
    Split(bool),
    Spread(bool),
    RotateGroups,
    NextGroup,
    SwitchGroup,
    GroupTab(String),
    MergeGroups,
    Popout,
    ToWindow(AnyWindowHandle),
    Stack,
    Cycle(bool),
    TabNumber(usize),
    CloseOtherTab,
    OtherRead,
    Tags,
    Outline,
    Footnotes,
    Properties,
    AddProperty,
    AddInlineProperty,
    Property(String, vault::properties::Action, String, String),
    NewFolder,
    NewCanvas,
    NewBase,
    InsertBase,
    RandomNote,
    UniqueNote,
    Today,
    Nearby(bool),
    Templates,
    InsertCallout,
    Format(vault::Format),
    Lines(vault::LineStyle),
    Table(vault::TableAction),
    Cells(live_table::Cells),
    Clock(bool),
    InsertTemplate(String, String, String),
    Layouts,
    SaveLayout,
    LoadLayout(String),
    RemoveLayout(String),
    DismissLayouts,
    CloseWithoutLayout,
    DismissLayoutError,
    Settings,
    Menu,
    Bookmark,
    MarkTabs,
    MarkSelection,
    ClearSelection,
    NewMarkGroup,
    ManageMark(mark_edit::Action),
    MarkFile(String),
    MarkCursor(bool),
    MarkSearch,
    ToggleMark(vault::Bookmark),
    VisitMark(vault::Bookmark),
    Bookmarks,
    CopyPath,
    Reveal,
    RevealTree,
    Pin,
    CloseOthers,
    Reopen,
    CloseWindow,
    Graph(bool),
    ResumeGraph,
    GraphControl(graph::Control),
    MoveLog,
    Rename,
    RenameEntry(String),
    PlanMove,
    ApplyMove(vault::LinkPolicy),
    UndoMove,
    Compose(bool),
    Web,
    WebTab(usize),
    WebOp(web::Op),
    Pair,
    Publish,
    RecoverRecording,
    StartRecording,
    StopRecording,
    CancelRecording,
    StopPlayback,
    PausePlayback,
    SeekPlayback(u32),
    UndoComposition,
    Slides,
    AskLinks,
    ToggleTask(vault::Task),
    TaskHistory(bool),
    Case,
    SearchPanel(search_panel::Action),
    Clear,
    Duplicate,
    Delete,
    ConfirmDelete,
    Cancel,
    Trash,
    Drafts,
    RecoverDraft(Snapshot),
    Undelete(vault::Deleted),
    New,
    Close,
    History,
    Backlinks,
    Outgoing,
    Unlinked,
    PinLinks,
    PinPanel(RightTab),
    AddPanelProperty(EntityId),
    LinkPage(usize),
    Mention(backlinks::Op),
    DocumentBacklinks,
    LinkedBacklinks,
    SelectLinked(EntityId),
    CloseLinked(EntityId),
    DocumentMention(EntityId, backlinks::Op),
    Inspect(Snapshot),
    HistoryEdge(bool),
    ReloadHistory,
    HistoryPeriod,
    PreviewExpiry,
    RecoverExpiry(String),
    CancelExpiry,
    ApplyExpiry(Arc<vault::HistoryPlan>),
    KeepBoth,
    Review(conflict::Action),
    ToggleLeft,
    ToggleRight,
    Palette,
    Quick,
    ClearRecent,
    Search,
    GoBack,
    GoForward,
    Jump(u32),
    Store,
    Collapse(String),
    Folder,
    Open(String),
    Link(String, String),
    Follow(String, String),
    Read,
    Save,
    Page(usize),
}
impl Desk {
    fn focus_document(&self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.special_view()
            && !self.preview()
            && let Some(t) = self.tabs.get(self.active)
        {
            t.e.update(cx, |e, cx| e.focus(w, cx))
        } else {
            self.view_focus.focus(w, cx)
        }
    }
    fn preview(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| t.reading || t.popout.is_some())
    }
    fn open(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.open_prepared(path, None, w, cx)
    }
    fn open_prepared(
        &mut self,
        path: String,
        prepared: Option<Note>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_hit = None;
        // Resolve an unopened note before tearing down the current view.
        let existing = self.tabs.iter().position(|t| t.n.path == path);
        let incoming = if existing.is_none() {
            match prepared
                .filter(|n| n.path == path)
                .map_or_else(|| self.v.read(&path), Ok)
            {
                Ok(n) => Some(n),
                Err(e) => {
                    self.status = e;
                    return;
                }
            }
        } else {
            None
        };
        let blank = self.empty_index();
        let mut replace_at = None;
        let resume_history = self.history.is_some();
        self.zoom = None;
        self.leave_base();
        self.leave_board();
        self.leave_graph();
        self.rename = None;
        self.deleting = None;
        self.trash = None;
        self.drafts = None;
        let inherited = self.preview()
            && self
                .split
                .as_ref()
                .is_none_or(|p| !p.state.current.is_empty());
        self.active = if let Some(i) = existing {
            if let Some(k) = blank
                && self
                    .split
                    .as_ref()
                    .is_some_and(|p| !p.state.current.contains(&path))
            {
                self.empty_tabs.remove(k);
                replace_at = self.empty_slots.replace_with_note(k);
            }
            i
        } else {
            let n = incoming.expect("unopened note was read above");
            if let Some(i) = blank {
                self.empty_tabs.remove(i);
                replace_at = self.empty_slots.replace_with_note(i);
            }
            let at = replace_at
                .filter(|_| self.split.is_none())
                .unwrap_or(self.tabs.len())
                .min(self.tabs.len());
            self.tabs.insert(at, self.tab(n, w, cx));
            at
        };
        if let Some(p) = &mut self.split
            && !p.state.current.contains(&path)
        {
            self.tabs[self.active].reading = inherited;
            let at = replace_at
                .unwrap_or(p.state.current.len())
                .min(p.state.current.len());
            p.state.current.insert(at, path.clone());
        }
        self.focus_document(w, cx);
        self.history = None;

        self.visit_document(&path);
        self.status = path;
        self.live_task_origin = None;
        self.undo_task = None;
        self.redo_task = None;
        self.reload_page(cx);
        self.load_history(resume_history, cx);
    }
    fn checkpoint(&mut self, cx: &mut Context<Self>) -> bool {
        let ok = self.finish_periodic(cx);
        self.checkpoint_except(&[], cx) && ok
    }
    fn checkpoint_except(&mut self, skip: &[EntityId], cx: &mut Context<Self>) -> bool {
        if self.move_progress.is_some() {
            return false;
        }
        let mut ok = true;
        for t in &mut self.tabs {
            if skip.contains(&t.e.entity_id()) {
                continue;
            }
            let editor = t.e.read(cx);
            if editor.is_composing() {
                continue;
            }
            let text = editor.value();
            if text.as_ref() != t.n.text.as_str() {
                if let Err(e) =
                    t.n.encoded(&text)
                        .and_then(|raw| self.v.checkpoint(&t.n.path, &raw, &mut t.draft))
                {
                    ok = false;
                    t.conflict = Some(e.clone());
                    self.status = e;
                    cx.notify()
                }
            } else if let Some(d) = t.draft.take() {
                let _ = d.clear();
            }
        }
        ok
    }
    fn sync(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.finish_periodic(cx) {
            // A newer edit may have arrived after the rejected snapshot.
            self.checkpoint_except(&[], cx);
            return false;
        }
        self.sync_except(&[], w, cx)
    }
    fn sync_except(&mut self, skip: &[EntityId], w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.checkpoint_except(skip, cx) {
            return false;
        }
        let mut error = None;
        let mut changed = false;
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if skip.contains(&t.e.entity_id()) {
                continue;
            }
            if self
                .review
                .as_ref()
                .is_some_and(|r| r.id == t.e.entity_id())
            {
                continue;
            }
            if t.e.read(cx).is_composing() {
                return false;
            }
            let text = t.e.read(cx).value();
            let n = &mut t.n;
            if text.as_ref() != n.text.as_str() {
                if t.draft.is_none() {
                    return false;
                }
                match self.v.save(&n.path, &n.rev, &text) {
                    Ok(rev) => {
                        changed = true;
                        t.conflict = None;
                        if let Some(d) = t.draft.take() {
                            let _ = d.clear();
                        }
                        n.rev = rev;
                        n.text = text.to_string();
                        n.links = vault::links(&text);
                        if let Some(tags) = &mut self.tags {
                            tags.update_note(n);
                        }
                        self.status = format!("{} · сохранено", n.path);
                        cx.notify()
                    }
                    Err(e) => {
                        t.conflict = Some(e.clone());
                        error = Some(e)
                    }
                }
            } else {
                if i != self.active
                    && t.conflict.is_none()
                    && t.popout.is_none()
                    && !self
                        .split
                        .as_ref()
                        .is_some_and(|p| p.state.selected == n.path)
                    && !self
                        .grid
                        .branches
                        .iter()
                        .any(|(_, p)| p.state.selected == n.path)
                {
                    continue;
                }
                if !self.v.changed(&n.path, &n.rev) {
                    if t.conflict.take().is_some() {
                        cx.notify()
                    }
                    continue;
                }
                match self.v.read(&n.path) {
                    Ok(next) => {
                        t.conflict = None;
                        changed = true;
                        t.e.update(cx, |e, cx| reload::replace(e, &n.text, &next.text, w, cx));
                        *n = next;
                        if let Some(tags) = &mut self.tags {
                            tags.update_note(n);
                        }
                        self.status = format!("{} · обновлено извне", n.path);
                        cx.notify()
                    }
                    Err(e) => {
                        t.conflict = Some(e.clone());
                        error = Some(e)
                    }
                }
            }
        }
        if changed {
            self.after_notes_changed(cx);
        }
        if let Some(e) = error {
            self.status = e;
            cx.notify();
            return false;
        }
        self.review.is_none()
    }
    fn after_notes_changed(&mut self, cx: &mut Context<Self>) {
        self.build_graph(true, cx);
        self.reload_page(cx);
        if !self.term.is_empty() {
            self.refresh(cx)
        }
    }
    fn action(&mut self, c: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        self.dispatch(c, None, w, cx)
    }
    fn dispatch(
        &mut self,
        c: Cmd,
        prepared: Option<PreparedOpen>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.module_available(&c) {
            self.status = "Модуль выключен".into();
            cx.notify();
            return;
        }
        self.pending_hit = None;
        if let Some(host) = &self.file_host
            && !matches!(&c,Cmd::Open(path) if path==&host.path)
        {
            match c {
                Cmd::Close | Cmd::Popout => w.remove_window(),
                Cmd::Open(_) | Cmd::Follow(_, _) => host.route(c, cx),
                _ => {}
            }
            return;
        }
        if self.move_progress.is_some() {
            return;
        }
        if !self.workspace.bookmarks_enabled
            && matches!(
                c,
                Cmd::Bookmarks
                    | Cmd::Bookmark
                    | Cmd::MarkTabs
                    | Cmd::MarkSelection
                    | Cmd::NewMarkGroup
                    | Cmd::ManageMark(_)
                    | Cmd::MarkFile(_)
                    | Cmd::MarkCursor(_)
                    | Cmd::MarkSearch
                    | Cmd::ToggleMark(_)
                    | Cmd::VisitMark(_)
            )
        {
            return;
        }
        if let Cmd::Review(action) = c {
            return self.review_action(action, w, cx);
        }
        if self.review.is_some() {
            if matches!(c, Cmd::KeepBoth) {
                self.keep_both(w, cx);
                cx.notify()
            }
            return;
        }
        if !self.term.is_empty() && matches!(&c,Cmd::Open(path) if self.paths.contains(path)) {
            self.remember_search()
        }
        if matches!(c, Cmd::CloseWindow | Cmd::CloseWithoutLayout | Cmd::Folder)
            && !self.can_leave_recording(cx)
        {
            return;
        }
        self.dismiss_hover(cx);
        if matches!(
            c,
            Cmd::Outline
                | Cmd::Properties
                | Cmd::Tags
                | Cmd::Footnotes
                | Cmd::History
                | Cmd::Outgoing
                | Cmd::AddProperty
        ) {
            self.backlinks = None;
            self.trash = None;
            self.drafts = None;
        }
        if matches!(
            c,
            Cmd::Outline
                | Cmd::Tags
                | Cmd::Properties
                | Cmd::Backlinks
                | Cmd::Unlinked
                | Cmd::Outgoing
                | Cmd::History
                | Cmd::Trash
                | Cmd::Drafts
        ) {
            self.footnote_panel = false
        }
        if matches!(
            c,
            Cmd::Properties
                | Cmd::AddProperty
                | Cmd::Backlinks
                | Cmd::Unlinked
                | Cmd::Outgoing
                | Cmd::History
                | Cmd::Trash
                | Cmd::Drafts
        ) {
            self.tags = None;
            self.outline_panel = None;
        }
        if !matches!(c, Cmd::Menu | Cmd::Page(_)) {
            self.tab_menu = false
        }
        if !matches!(c, Cmd::ConfirmDelete) {
            self.deleting = None
        }
        if !matches!(c, Cmd::PlanMove | Cmd::ApplyMove(_) | Cmd::Page(_)) {
            self.rename = None
        }
        if !self.supports_view_command(&c) {
            self.status = "Команда доступна во вкладке заметки".into();
            cx.notify();
            return;
        }
        if self.graph.is_some()
            && matches!(
                c,
                Cmd::Rename
                    | Cmd::RenameEntry(_)
                    | Cmd::Delete
                    | Cmd::Duplicate
                    | Cmd::Read
                    | Cmd::History
                    | Cmd::Trash
                    | Cmd::Drafts
                    | Cmd::UndoMove
            )
        {
            self.leave_graph()
        }
        match c {
            Cmd::Tags => {
                self.outline_panel = None;
                self.toggle_tags(cx)
            }
            Cmd::Footnotes => self.toggle_footnotes(cx),
            Cmd::Outline => self.toggle_outline(w, cx),
            Cmd::Properties | Cmd::Outgoing => {
                self.sidebar.outgoing = matches!(c, Cmd::Outgoing);
                self.leave_graph();
                self.right = true;
                self.history = None;
                self.backlinks = None;
            }
            Cmd::AddProperty | Cmd::AddInlineProperty => {
                if let Err(e) = self.add_property(matches!(c, Cmd::AddInlineProperty), w, cx) {
                    self.status = e;
                }
            }
            Cmd::Property(key, i, path, rev) => {
                if let Err(e) = self.open_property(key, i, path, rev, w, cx) {
                    self.status = e;
                }
            }
            Cmd::Format(_) | Cmd::Lines(_) | Cmd::Table(_) | Cmd::Cells(_) => {
                if !self.preview()
                    && self.graph.is_none()
                    && !self.special_view()
                    && let Some(t) = self.tabs.get(self.active)
                    && let Err(error) = self.format_note(t.e.entity_id(), &c, w, cx)
                {
                    self.status = error;
                }
            }
            Cmd::NewBase | Cmd::InsertBase => {
                self.start_base_picker(matches!(c, Cmd::InsertBase), w, cx)
            }
            Cmd::NewCanvas => self.start_picker(picker::Mode::NewCanvas, w, cx),
            Cmd::NewFolder => self.start_picker(picker::Mode::NewFolder, w, cx),
            Cmd::RandomNote
            | Cmd::UniqueNote
            | Cmd::Today
            | Cmd::Nearby(_)
            | Cmd::Templates
            | Cmd::InsertCallout
            | Cmd::Clock(_)
            | Cmd::InsertTemplate(..) => {
                if let Err(e) = self.journal_action(c, w, cx) {
                    self.status = e
                }
            }
            Cmd::Layouts => self.show_manager(w, cx),
            Cmd::SaveLayout | Cmd::LoadLayout(_) | Cmd::RemoveLayout(_) | Cmd::DismissLayouts => {
                self.manage(c, w, cx)
            }
            Cmd::DismissLayoutError => self.layout_error = None,
            Cmd::CloseWithoutLayout => {
                if self.sync(w, cx) {
                    w.remove_window()
                }
            }
            Cmd::Settings => self.settings_window(w, cx),
            Cmd::ToWindow(h) if self.empty_index().is_some() => self.send_blank(h, w, cx),
            Cmd::ToWindow(h) => self.send_tab(h, w, cx),
            Cmd::Popout if self.empty_index().is_some() => {
                self.detach_group(vec![], None, Default::default(), w, cx)
            }
            Cmd::Popout if self.active_file_path().is_some() => {
                self.detach_file(self.active_file_path().unwrap(), None, w, cx)
            }
            Cmd::Popout => {
                if let Some(t) = self.tabs.get(self.active) {
                    self.detach_editor(t.e.entity_id(), None, w, cx);
                }
            }
            Cmd::Stack => {
                self.leave_graph();
                self.stacked = !self.stacked;
                self.focus_document(w, cx);
            }
            Cmd::Cycle(_) | Cmd::TabNumber(_) => self.select_tab(c, w, cx),
            Cmd::Menu => self.tab_menu = !self.tab_menu,
            Cmd::Split(down) => self.split_group(down, w, cx),
            Cmd::RotateGroups => {
                if let Some(p) = &mut self.split {
                    p.state.down = !p.state.down;
                    cx.notify();
                }
            }
            Cmd::NextGroup => self.next_group(w, cx),
            Cmd::Spread(down) => self.split_distinct(down, w, cx),
            Cmd::SwitchGroup => {
                if let Some(path) = self.other_file_path().map(str::to_owned) {
                    self.activate_file(path, true, w, cx)
                } else {
                    self.switch_group(None, w, cx)
                }
            }
            Cmd::NewOtherTab => self.activate_other_empty(None, w, cx),
            Cmd::CloseOtherTab => self.close_other_tab(w, cx),
            Cmd::OtherRead => self.toggle_reader(PaneTarget::Secondary, w, cx),
            Cmd::GroupTab(path) => self.switch_group(Some(path), w, cx),
            Cmd::MergeGroups => {
                self.merge_groups(cx);
                self.focus_document(w, cx);
            }
            Cmd::Pin => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.pinned = !t.pinned
                }
            }
            Cmd::Bookmark => self.mark_tab(w, cx),
            Cmd::MarkTabs => self.mark_tabs(w, cx),
            Cmd::MarkSelection => self.mark_selection(w, cx),
            Cmd::ClearSelection => {
                self.selection = Default::default();
                self.status.clear();
            }
            Cmd::NewMarkGroup => self.edit_mark(None, false, w, cx),
            Cmd::ManageMark(action) => self.change_mark(action, w, cx),
            Cmd::MarkFile(path) => self.place_marks(vec![vault::MarkItem::File(path)], w, cx),
            Cmd::MarkCursor(block) => self.mark_at_cursor(block, w, cx),
            Cmd::MarkSearch => self.mark_search(w, cx),
            Cmd::ToggleMark(mark) => self.place_marks(vec![vault::MarkItem::Target(mark)], w, cx),
            Cmd::VisitMark(mark) => self.visit_mark(mark, w, cx),
            Cmd::FilesPane => {
                if self.q.read(cx).is_composing() {
                    return;
                }
                let query = self.q.read(cx).value();
                if !query.is_empty() {
                    self.parked_query = Some(query.to_string());
                    self.remember_search();
                }
                self.mark_edit = None;
                self.bookmarks = false;
                self.left = true;
                self.search_open = false;
                self.term.clear();
                self.offset = 0;
                self.q.update(cx, |q, cx| q.set_value("", w, cx));
                self.focus_document(w, cx);
                self.refresh(cx);
            }
            Cmd::SearchPane => self.mode(c, w, cx),
            Cmd::Bookmarks => {
                self.left = true;
                self.mark_edit = None;
                self.bookmarks = !self.bookmarks
                    || (!self.workspace.files_enabled && !self.workspace.search_enabled)
            }
            Cmd::RevealTree => self.reveal_current(w, cx),
            Cmd::CopyPath | Cmd::Reveal => {
                if let Some(t) = self.tabs.get(self.active) {
                    match self.v.document_path(&t.n.path) {
                        Ok(path) => {
                            if matches!(c, Cmd::Reveal) {
                                cx.reveal_path(&path)
                            } else {
                                let text = path.to_string_lossy();
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
                                ));
                                self.status = "Путь скопирован".into()
                            }
                        }
                        Err(e) => self.status = e,
                    }
                }
            }
            Cmd::Reopen => self.reopen_tab(w, cx),
            Cmd::CloseOthers => {
                if self.sync(w, cx)
                    && let Some(t) = self.tabs.get(self.active)
                {
                    let keep = t.n.path.clone();
                    self.remember_others(cx);
                    self.empty_tabs.clear();
                    self.empty_slots = Default::default();
                    if let Some(p) = &mut self.split {
                        p.state.current.retain(|path| {
                            *path == keep || self.tabs.iter().any(|t| t.n.path == *path && t.pinned)
                        });
                    }
                    self.tabs.retain(|t| {
                        t.pinned
                            || self.grid.contains(&t.n.path)
                            || t.n.path == keep
                            || self
                                .split
                                .as_ref()
                                .is_some_and(|p| p.state.other.iter().any(|v| v.path == t.n.path))
                    });
                    self.active = self.tabs.iter().position(|t| t.n.path == keep).unwrap();
                    self.graph_tab = None;
                    self.close_group_files(cx);
                    self.web = Default::default();
                }
            }
            Cmd::CloseWindow => {
                if self.save_session(w, cx) {
                    w.remove_window()
                }
            }
            Cmd::Graph(local) => self.show_graph(local, w, cx),
            Cmd::ResumeGraph => self.resume_graph(w, cx),
            Cmd::GraphControl(action) => self.graph_control(action, cx),
            Cmd::MoveLog => match self.v.rename_report() {
                Ok(rows) => self.move_log = Some(rows),
                Err(e) => self.status = e,
            },
            Cmd::Rename => {
                self.move_log = None;
                self.begin_rename(w, cx)
            }
            Cmd::RenameEntry(path) => self.begin_entry(path, w, cx),
            Cmd::PlanMove => self.plan_move(w, cx),
            Cmd::ApplyMove(policy) => self.commit_move(policy, w, cx),
            Cmd::Compose(extract) => self.begin_composition(extract, w, cx),
            Cmd::Web => {
                if self.workspace.web {
                    self.start_picker(picker::Mode::Web, w, cx)
                }
            }
            Cmd::WebTab(i) => self.select_web(i, w, cx),
            Cmd::WebOp(op) => self.web_op(op, w, cx),
            Cmd::Pair => self.begin_pair(w, cx),
            Cmd::Publish => self.begin_publish(w, cx),
            Cmd::RecoverRecording
            | Cmd::StartRecording
            | Cmd::StopRecording
            | Cmd::CancelRecording
            | Cmd::PausePlayback
            | Cmd::SeekPlayback(_)
            | Cmd::StopPlayback => {
                if let Err(e) = self.record_action(c, w, cx) {
                    self.status = e
                }
            }
            Cmd::Slides => self.start_slides(w, cx),
            Cmd::UndoComposition => self.undo_composition(w, cx),
            Cmd::UndoMove => {
                self.move_log = None;
                self.undo_move(w, cx)
            }
            Cmd::AskLinks => {
                self.status = match self.v.ask_about_links() {
                    Ok(()) => "При переименовании будет показан выбор".into(),
                    Err(e) => e,
                }
            }
            Cmd::Cancel => {
                self.move_log = None;
                self.focus_document(w, cx);
                self.drafts = None;
                self.trash = None;
            }
            Cmd::Duplicate => {
                if self.sync(w, cx)
                    && let Some(t) = self.tabs.get(self.active)
                {
                    match Arc::make_mut(&mut self.v).duplicate(&t.n.path, &t.n.rev) {
                        Ok(p) => {
                            self.refresh(cx);
                            self.navigate(p, w, cx)
                        }
                        Err(e) => self.status = e,
                    }
                }
            }
            Cmd::Delete => {
                if self.sync(w, cx)
                    && let Some(t) = self.tabs.get(self.active)
                {
                    self.deleting = Some((t.n.path.clone(), t.n.rev.clone()));
                }
            }
            Cmd::ConfirmDelete => {
                if let Some((path, rev)) = self.deleting.take()
                    && self.sync(w, cx)
                {
                    if self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.n.path == path && t.n.rev == rev)
                    {
                        match Arc::make_mut(&mut self.v).trash(&path, &rev) {
                            Ok(()) => {
                                self.back.retain(|p| p.path() != path);
                                self.ahead.retain(|p| p.path() != path);
                                self.close_active(w, cx);
                                self.offset = 0;
                                self.refresh(cx);
                                self.status = format!("В корзине · {path}");
                            }
                            Err(e) => self.status = e,
                        }
                    } else {
                        self.status = "Удаление отменено · заметка изменилась".into()
                    }
                }
            }
            Cmd::Drafts => match self.v.drafts() {
                Ok(rows) => {
                    self.drafts = Some(rows);
                    self.trash = None;
                    self.history = None;
                    self.right = true;
                }
                Err(e) => self.status = e,
            },
            Cmd::RecoverDraft(item) => match Arc::make_mut(&mut self.v).recover_draft(&item) {
                Ok(p) => {
                    self.offset = 0;
                    self.refresh(cx);
                    self.navigate(p.clone(), w, cx);
                    self.status = format!("Черновик сохранён в копии · {p}");
                }
                Err(e) => self.status = e,
            },
            Cmd::Trash => match self.v.deleted() {
                Ok(rows) => {
                    self.drafts = None;
                    self.trash = Some(rows);
                    self.history = None;
                    self.right = true;
                }
                Err(e) => self.status = e,
            },
            Cmd::Undelete(item) => match Arc::make_mut(&mut self.v).undelete(&item) {
                Ok(p) => {
                    self.offset = 0;
                    self.refresh(cx);
                    self.navigate(p.clone(), w, cx);
                    self.status = format!("Восстановлено · {p}");
                }
                Err(e) => self.status = e,
            },
            Cmd::Open(p) if matches!(prepared, Some(PreparedOpen::Canvas(_))) => {
                if let Some(PreparedOpen::Canvas(view)) = prepared
                    && view.path == p
                    && self.v.is_board(&p)
                {
                    self.show_prepared_board(p, Some(*view), w, cx);
                }
            }
            Cmd::Open(p) if self.v.is_base(&p) => self.show_base(p, None, w, cx),
            Cmd::Open(p) if self.v.is_board(&p) => self.show_board(p, w, cx),
            Cmd::Open(p) if !self.v.contains_note(&p) => match self.v.local_media(&p) {
                Some(vault::LocalMedia::Pdf) => self.select_pdf(p, w, cx),
                Some(vault::LocalMedia::Picture) => self.show_picture(Some(p), w, cx),
                Some(vault::LocalMedia::Audio) => {
                    if let Err(e) = self.play_audio(Ok(p), cx) {
                        self.status = e
                    }
                }
                None => match self.v.search_attachment(&p) {
                    Ok(file) => {
                        cx.reveal_path(&file);
                        self.status = format!("Показано в проводнике · {p}")
                    }
                    Err(e) => self.status = e,
                },
            },
            Cmd::Open(p) => self.navigate_prepared(
                p,
                match prepared {
                    Some(PreparedOpen::Note(n)) => Some(n),
                    _ => None,
                },
                w,
                cx,
            ),
            Cmd::Link(_, l) if vault::web::address(&l).is_ok() => self.open_web(&l, w, cx),
            Cmd::Link(from, l) => {
                if let Some(target) = self.v.pdf_target(&from, &l) {
                    match target {
                        Ok(t) => self.open_pdf(t, w, cx),
                        Err(e) => self.status = e,
                    }
                    cx.notify();
                    return;
                }
                if let Some(path) = self.v.audio_target(&from, &l) {
                    if let Err(e) = self.play_audio(path, cx) {
                        self.status = e
                    }
                    cx.notify();
                    return;
                }
                if let Some(result) = self.v.base_target(&from, &l) {
                    match result {
                        Ok(path) => self.show_base_link(path, &l, w, cx),
                        Err(e) => self.status = e,
                    }
                    cx.notify();
                    return;
                }
                if let Some(result) = self.v.board_target(&from, &l) {
                    match result {
                        Ok(path) => self.show_board(path, w, cx),
                        Err(e) => self.status = e,
                    }
                    cx.notify();
                    return;
                }
                if let Some(result) = self.v.picture_target(&from, &l) {
                    match result {
                        Ok(p) => self.show_picture(Some(p), w, cx),
                        Err(e) => self.status = e,
                    }
                    cx.notify();
                    return;
                }
                let paths = self.v.link_targets(&from, &l);
                match paths.as_slice() {
                    [] => self.status = "Ссылка не найдена".into(),
                    [path] => self.action(Cmd::Follow(path.clone(), l), w, cx),
                    _ => self.start_picker(picker::Mode::Links { paths, link: l }, w, cx),
                }
            }
            Cmd::Follow(p, l) => self.follow_note(p, l, w, cx),
            Cmd::Read => {
                if self.sync(w, cx) {
                    if let Some(t) = self.tabs.get_mut(self.active) {
                        t.outline.clear_restore();
                        if t.popout.take().is_some() {
                            t.popout_selected = false;
                            t.reading = false;
                        } else {
                            t.reading = !t.reading;
                        }
                    }
                    self.focus_document(w, cx);
                    self.reload_page(cx);
                }
            }
            Cmd::ToggleTask(task) => self.change_task(task, None, w, cx),
            Cmd::TaskHistory(redo) => {
                if self.restore_section(redo, w, cx) {
                    return;
                }
                if let Some(task) = if redo {
                    self.redo_task.clone()
                } else {
                    self.undo_task.clone()
                } {
                    self.change_task(task, Some(redo), w, cx)
                }
            }
            Cmd::SearchPanel(a) => self.panel_action(a, w, cx),
            Cmd::Case => {
                self.case_sensitive = !self.case_sensitive;
                self.offset = 0;
                self.refresh(cx)
            }
            Cmd::Clear => {
                self.search_open = false;
                self.parked_query = None;
                self.remember_search();
                self.search_panel = Default::default();
                self.q.update(cx, |q, cx| {
                    q.set_value("", w, cx);
                    q.focus(w, cx)
                });
                self.term.clear();
                self.offset = 0;
                self.refresh(cx)
            }
            Cmd::Save => {
                self.sync(w, cx);
            }
            Cmd::Page(i) => {
                self.offset = i;
                self.refresh(cx)
            }
            Cmd::New => self.new_note(w, cx),
            Cmd::NewTab => self.show_empty(None, w, cx),
            Cmd::SelectEmpty(i) => self.show_empty(Some(i), w, cx),
            Cmd::Close => {
                if let Some(i) = self.empty_index() {
                    self.close_empty(i, w, cx);
                } else if self.pdf.active.is_some() {
                    self.close_pdf(w, cx)
                } else if self.web.active.is_some() {
                    self.web_op(web::Op::Close, w, cx)
                } else if self.base.is_some() {
                    self.close_base(w, cx)
                } else if self.board.is_some() {
                    self.close_board(w, cx)
                } else if let Some(g) = self.graph.take() {
                    self.remember_closed(reopen::Closed::Graph(Box::new(g.state(true, cx))));
                    if let Some(t) = self.tabs.get(self.active) {
                        self.open(t.n.path.clone(), w, cx)
                    }
                } else if !self.tabs.is_empty() && self.sync(w, cx) {
                    self.close_group_tab(w, cx);
                }
            }
            Cmd::KeepBoth => self.keep_both(w, cx),
            Cmd::Review(_) => unreachable!(),
            Cmd::Backlinks | Cmd::Unlinked => {
                let plain = matches!(c, Cmd::Unlinked);
                if self.backlinks.is_some() && self.sidebar.plain != plain {
                    self.leave_graph();
                    self.history = None;
                    self.drafts = None;
                    self.trash = None;
                    self.right = true;
                } else {
                    self.toggle_backlinks(w, cx)
                }
                self.sidebar.plain = plain;
            }
            Cmd::LinkPage(page) => self.sidebar.page = page,
            Cmd::PinLinks => self.toggle_panel_pin(RightTab::Backlinks),
            Cmd::PinPanel(kind) => self.toggle_panel_pin(kind),
            Cmd::AddPanelProperty(id) => {
                if self.focus_sidebar_note(RightTab::Properties, id, w, cx) {
                    self.action(Cmd::AddProperty, w, cx)
                }
            }
            Cmd::Mention(op) => self.mention_op(None, op, w, cx),
            Cmd::DocumentMention(owner, op) => self.mention_op(Some(owner), op, w, cx),
            Cmd::LinkedBacklinks => {
                if self.enabled(&Cmd::LinkedBacklinks) {
                    self.show_linked(self.tabs[self.active].e.entity_id(), w, cx);
                }
            }
            Cmd::SelectLinked(id) => self.show_linked(id, w, cx),
            Cmd::CloseLinked(id) => {
                self.linked_backlinks.retain(|l| l.note != id);
                self.focus_document(w, cx);
            }
            Cmd::DocumentBacklinks => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.show_footer = !t.show_footer;
                    if !t.show_footer {
                        t.footer = None;
                    }
                    self.focus_document(w, cx);
                    cx.notify()
                }
            }
            Cmd::History => {
                self.drafts = None;
                self.trash = None;
                self.right = true;
                self.sidebar.history_request = None;
                if self.history.take().is_none() {
                    self.load_history(true, cx);
                }
            }
            Cmd::HistoryEdge(oldest) => {
                if let Some(items) = &self.history
                    && !items.is_empty()
                {
                    let (i, strategy) = if oldest {
                        (items.len() - 1, ScrollStrategy::Bottom)
                    } else {
                        (0, ScrollStrategy::Top)
                    };
                    self.sidebar.history_scroll.scroll_to_item(i, strategy);
                }
            }
            Cmd::ReloadHistory => {
                if self.history.is_some() {
                    self.load_history(true, cx);
                }
            }
            Cmd::HistoryPeriod => {
                if let Err(e) = self.change_setting(settings::Setting::Retention, w, cx) {
                    self.status = e
                }
            }
            Cmd::PreviewExpiry => self.preview_expiry(cx),
            Cmd::RecoverExpiry(path) => self.recover_expiry(path, cx),
            Cmd::CancelExpiry => {
                self.sidebar.cleanup = None;
                self.sidebar.history_scroll = Default::default();
            }
            Cmd::ApplyExpiry(plan) => self.apply_expiry(plan, cx),
            Cmd::Inspect(snapshot) => self.inspect_snapshot(snapshot, false, w, cx),
            Cmd::ToggleLeft => self.left = !self.left,
            Cmd::ToggleRight => self.right = !self.right,
            Cmd::ClearRecent => self.forget_documents(None, cx),
            Cmd::Palette | Cmd::Quick | Cmd::Search => self.mode(c, w, cx),
            Cmd::GoBack | Cmd::GoForward if self.web.active.is_some() => self.web_op(
                if matches!(c, Cmd::GoBack) {
                    web::Op::Back
                } else {
                    web::Op::Forward
                },
                w,
                cx,
            ),
            Cmd::GoBack | Cmd::GoForward => self.travel(matches!(c, Cmd::GoBack), w, cx),
            Cmd::Jump(row) => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.reading = false;
                    t.e.update(cx, |e, cx| {
                        let position = gpui_component::input::Position::new(row, 0);
                        e.unfold_at(position, cx);
                        e.set_cursor_position(position, w, cx);
                        e.focus(w, cx)
                    })
                }
            }
            Cmd::Store => cx.open_url("https://chekak.store/"),
            Cmd::Collapse(p) => {
                if !self.collapsed.remove(&p) {
                    self.collapsed.insert(p);
                }
                self.refresh(cx)
            }
            Cmd::Folder => {
                if self.save_session(w, cx)
                    && let Some(p) = rfd::FileDialog::new().pick_folder()
                {
                    match Vault::open(&p) {
                        Ok(v) => self.enter_vault(v, w, cx),
                        Err(e) => self.status = e,
                    }
                }
            }
        }
        cx.notify()
    }
    fn enter_vault(&mut self, v: Vault, w: &mut Window, cx: &mut Context<Self>) {
        self.parked_query = None;
        self.search_open = false;
        self.workspace = v.workspace().unwrap_or_default();
        self.rename = None;
        self.mark_edit = None;
        self.bookmarks = false;
        if let Some(window) = self.preferences_window.take() {
            let _ = window.update(cx, |_, w, _| w.remove_window());
        }
        self.sidebar = Default::default();
        self.footnote_panel = false;
        self.footnote_list.take();
        self.dismiss_hover(cx);
        self.audio = Default::default();
        self.pdf = Default::default();
        self.zoom = None;
        self.slides = None;
        self.pictures.reset_vault(cx);
        self.v = v.into();
        self.tags = None;
        self.outline_panel = None;
        self.graph = None;
        self.graph_tab = None;
        self.bases.clear();
        self.base = None;
        self.boards.clear();
        self.file_slots.clear();
        self.web = Default::default();
        self.board = None;
        self.tabs.clear();
        self.linked_backlinks.clear();
        self.window_rows.clear();
        self.window_blanks.clear();
        self.clear_file_windows(cx);
        self.popouts.clear();
        self.window_epoch = Arc::new(());
        self.closed.clear();
        self.empty_tabs.clear();
        self.empty_slots = Default::default();
        self.recent_documents.clear();
        self.quick_index = Default::default();
        self.split = None;
        self.grid = Default::default();
        self.drafts = None;
        self.trash = None;
        self.backlinks = None;
        self.collapsed.clear();
        self.tree_scroll = Default::default();
        self.selection = Default::default();
        self.history = None;
        self.back.clear();
        self.ahead.clear();
        self.active = 0;
        self.offset = 0;
        self.pending_hit = None;
        self.query_id += 1;
        self.results = None;
        self.partial_results = None;
        self.search_index = Default::default();
        self.search_panel = Default::default();
        self.wiki = Default::default();
        self.cancel_search
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.status = "Выберите заметку".into();
        self.move_log = None;
        self.page.clear();
        self.embeds = Default::default();
        self.live_task_origin = None;
        self.undo_task = None;
        self.redo_task = None;
        self.startup(w, cx)
    }
    fn close_active(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.split = None;
        self.empty_slots.close_note(self.active);
        self.tabs.remove(self.active);
        self.empty_slots.retain_notes(self.tabs.len());
        self.history = None;
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        if let Some(t) = self.tabs.get(self.active) {
            self.open(t.n.path.clone(), w, cx)
        } else if !self.empty_tabs.is_empty() {
            self.reload_page(cx);
            self.show_empty(Some(0), w, cx);
        } else {
            self.status = "Нет открытых заметок".into();
            self.reload_page(cx);
            self.focus_document(w, cx)
        }
    }
    fn tree_row(&self, i: usize, p: &str, cx: &Context<Self>) -> AnyElement {
        if p.ends_with('/') {
            let name = p.trim_end_matches('/').rsplit('/').next().unwrap();
            let icon = if self.collapsed.contains(p) {
                "▸"
            } else {
                "▾"
            };
            let desk = cx.weak_entity();
            let folder = p.to_owned();
            let mark = vault::Bookmark::Folder(p.to_owned());
            return div()
                .h(px(30.))
                .id(("folder-actions", i))
                .child(self.tree_btn(
                    100 + i,
                    format!("{}{icon}  {name}", "　".repeat(p.matches('/').count() - 1)),
                    Cmd::Collapse(p.to_owned()),
                    cx,
                ))
                .context_menu(move |menu, _, cx| {
                    let menu = rename::menu_item(menu, &desk, &folder, cx);
                    bookmarks::menu_item(menu, &desk, Cmd::ToggleMark(mark.clone()), cx)
                })
                .into_any_element();
        }
        if !self.v.contains_note(p) {
            let name = p.rsplit('/').next().unwrap();
            let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
            let desk = cx.weak_entity();
            let file = p.to_owned();
            return div()
                .h(px(30.))
                .id(("attachment-actions", i))
                .rounded_md()
                .when(
                    self.selection.files.is_empty() && self.active_tree_path() == Some(p),
                    |d| d.bg(self.selected()),
                )
                .child(self.tree_btn(
                    100 + i,
                    format!(
                        "{}{}   {}",
                        "　".repeat(p.matches('/').count()),
                        stem,
                        ext.to_ascii_uppercase()
                    ),
                    Cmd::Open(p.to_owned()),
                    cx,
                ))
                .context_menu(move |menu, _, cx| {
                    let menu = bookmarks::menu_item(menu, &desk, Cmd::MarkFile(file.clone()), cx);
                    rename::menu_item(menu, &desk, &file, cx)
                })
                .into_any_element();
        }
        let name = p.rsplit('/').next().unwrap();
        let target = p.to_owned();
        let desk = cx.weak_entity();
        div()
            .h(px(30.))
            .id(("file-actions", i))
            .rounded_md()
            .when(
                self.selection.files.is_empty() && self.active_tree_path() == Some(p),
                |d| d.bg(self.selected()),
            )
            .child(self.tree_btn(
                100 + i,
                format!(
                    "{}{}",
                    "　".repeat(p.matches('/').count()),
                    &name[..name.len() - 3]
                ),
                Cmd::Open(p.to_owned()),
                cx,
            ))
            .context_menu(move |menu, _, cx| {
                let menu = bookmarks::menu_item(menu, &desk, Cmd::MarkFile(target.clone()), cx);
                if desk.upgrade().is_some_and(|s| {
                    let s = s.read(cx);
                    s.selection.files.contains(&target) && s.selection.files.len() > 1
                }) {
                    return rename::menu_item(menu, &desk, &target, cx);
                }
                let menu = rename::menu_item(menu, &desk, &target, cx);
                let merge_target = target.clone();
                let owner = desk.clone();
                let menu = if desk
                    .upgrade()
                    .is_some_and(|s| s.read(cx).workspace.composer)
                {
                    menu.item(
                        PopupMenuItem::new("Объединить с другой заметкой…").on_click(
                            move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| {
                                    s.action(Cmd::Open(merge_target.clone()), w, cx);
                                    if s.tabs
                                        .get(s.active)
                                        .is_some_and(|t| t.n.path == merge_target)
                                    {
                                        s.action(Cmd::Compose(false), w, cx)
                                    }
                                });
                            },
                        ),
                    )
                } else {
                    menu
                };
                let target = target.clone();
                let desk = desk.clone();
                menu.item(
                    PopupMenuItem::new("Открыть в новом окне").on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |s, cx| s.open_in_window(target.clone(), w, cx));
                    }),
                )
            })
            .into_any_element()
    }
    fn tree_btn(&self, id: usize, label: String, c: Cmd, cx: &Context<Self>) -> impl IntoElement {
        self.button(id, label, c, true, cx)
    }
    fn btn(&self, id: usize, label: String, c: Cmd, cx: &Context<Self>) -> impl IntoElement {
        self.button(id, label, c, false, cx)
    }
    fn button(
        &self,
        id: usize,
        label: String,
        c: Cmd,
        tree: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let hover = self.selected();
        let target = if self.workspace.page_preview {
            match &c {
                Cmd::Open(p) | Cmd::GroupTab(p) if self.v.can_preview(p) => {
                    Some(vault::PreviewTarget::File(p.clone(), None))
                }
                Cmd::Link(from, l) => Some(vault::PreviewTarget::Link(from.clone(), l.clone())),
                _ => None,
            }
        } else {
            None
        };
        let tip = match &c {
            Cmd::Inspect(item) => Some(format!(
                "{} · {} Б · {}",
                item.local_time(),
                item.bytes,
                item.path
            )),
            Cmd::Open(path) | Cmd::GroupTab(path) => Some(path.clone()),
            Cmd::ToWindow(_) => Some(label.clone()),
            Cmd::CloseOtherTab => Some("Закрыть вкладку в соседней группе".into()),
            Cmd::OtherRead => Some("Сменить режим соседней группы".into()),
            _ => hotkeys::Command::lookup(&c).map(|cmd| cmd.label(&self.workspace)),
        };
        let tree_file = tree && matches!(c, Cmd::Open(_));
        let chosen = matches!(&c,Cmd::Open(p) if tree_file && self.selection.files.contains(p));
        let drag = match &c {
            Cmd::Open(p) | Cmd::Collapse(p)
                if tree
                    && self.term.is_empty()
                    && !self.special_view()
                    && (self.v.contains_note(p) || self.v.movable_entry(p)) =>
            {
                Some(self.tree_drag(p))
            }
            _ => None,
        };
        let folder = match &c {
            Cmd::Collapse(p) => Some(p.clone()),
            Cmd::Folder if id == 1 => Some(String::new()),
            _ => None,
        };
        let accent = self.accent();
        let button = div().id(id).when(chosen, |d| {
            d.bg(self.selected())
                .text_color(self.accent())
                .border_l_2()
                .border_color(self.accent())
        });
        #[cfg(all(test, windows))]
        let button = button.when(
            tree_file
                || matches!(c, Cmd::Collapse(_))
                || matches!(id, 1 | 19 | 80044 | 80101 | 80106 | 80107),
            |d| {
                d.relative().child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, _, _| {
                            crate::smoke::TREE_POINTS.with_borrow_mut(|points| {
                                points.insert(id, bounds.center());
                            });
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        );
        #[cfg(test)]
        let button = button.when(
            matches!(
                c,
                Cmd::Inspect(_)
                    | Cmd::HistoryEdge(_)
                    | Cmd::ReloadHistory
                    | Cmd::HistoryPeriod
                    | Cmd::PreviewExpiry
                    | Cmd::CancelExpiry
                    | Cmd::RecoverExpiry(_)
                    | Cmd::ApplyExpiry(_)
            ) || matches!(c, Cmd::Review(_))
                && matches!(
                    id,
                    155013 | 155032 | 155034 | 155021 | 800000 | 156100..=156106
                ),
            |d| {
                d.relative().child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, _, _| {
                            crate::smoke::MERGE_POINT.with(|p| {
                                if p.get().0 == id {
                                    p.set((id, Some(bounds.center())))
                                }
                            });
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        );
        #[cfg(test)]
        let button = button.when(
            (80000..81000).contains(&id) && matches!(c, Cmd::Slides),
            |d| {
                d.relative().child(
                    canvas(
                        |_, _, _| (),
                        |bounds, _, _, _| {
                            crate::smoke::SLIDE_MENU.with(|p| p.set(Some(bounds.center())));
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        );
        button
            .px_3()
            .when(
                self.split.is_some() && (id == 2 || (11..=16).contains(&id)),
                |d| d.px_1(),
            )
            .py_2()
            .when(tree && matches!(c, Cmd::Collapse(_) | Cmd::Open(_)), |d| {
                d.py_1().px_2()
            })
            .rounded_md()
            .cursor_pointer()
            .flex_none()
            .whitespace_nowrap()
            .overflow_hidden()
            .hover(move |s| s.bg(hover))
            .when_some(tip.filter(|_| target.is_none()), |d, text| {
                d.tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                })
            })
            .when_some(target, |d, t| {
                d.on_mouse_move(cx.listener(move |s, e, _, cx| s.hover_target(t.clone(), e, cx)))
            })
            .child(div().truncate().child(label))
            .when_some(drag, |d, drag| {
                let desk = cx.weak_entity();
                d.on_drag(drag, move |drag, _, w, cx| drag.begin(desk.clone(), w, cx))
            })
            .when_some(folder, |d, folder| {
                d.drag_over::<tree_selection::FileDrag>(move |d, _, _, _| {
                    d.bg(hover).border_1().border_color(accent)
                })
                .on_drop(cx.listener(
                    move |s, drag: &tree_selection::FileDrag, w, cx| {
                        s.drop_tree(drag, &folder, w, cx)
                    },
                ))
            })
            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                if tree_file
                    && let Cmd::Open(path) = &c
                    && s.click_tree_file(path, e.modifiers(), cx)
                {
                    return;
                }
                s.action(c.clone(), w, cx)
            }))
    }
}
impl Desk {
    fn build(
        v: Arc<Vault>,
        appearance: vault::Appearance,
        workspace: vault::Workspace,
        status: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active() && s.hover.as_ref().is_some_and(|h| h.in_window(None)) {
                #[cfg(all(test, windows))]
                smoke::group_preview::interrupted(s, w);
                s.dismiss_hover(cx)
            }
        })
        .detach();
        Desk {
            file_host: None,
            files_out: Default::default(),
            autosave: Default::default(),
            pending_save: None,
            tags: None,
            hover: None,
            footnote_panel: false,
            footnote_list: Default::default(),
            outline_panel: None,
            layouts: Default::default(),
            manager: None,
            layout_error: None,
            resize: None,
            widths: vault::Layout::default().widths,
            view_focus: cx.focus_handle(),
            appearance,
            workspace,
            preferences_window: None,
            tab_menu: false,
            stacked: false,
            labels: Default::default(),
            strips: Default::default(),
            split: None,
            grid: Default::default(),
            bookmarks: false,
            mark_edit: None,
            review: None,
            graph: None,
            graph_tab: None,
            move_log: None,
            rename: None,
            move_progress: None,
            v,
            paths: Default::default(),
            tree_cache: None,
            selection: Default::default(),
            tree_scroll: Default::default(),
            tree_motion: Default::default(),
            active: 0,
            tabs: vec![],
            closed: vec![],
            recent_documents: vec![],
            quick_index: Default::default(),
            term: String::new(),
            empty_tabs: vec![],
            popouts: Vec::new(),
            window_epoch: Arc::new(()),
            window_rows: Default::default(),
            window_blanks: Default::default(),
            file_slots: vec![],
            empty_slots: Default::default(),
            parked_query: None,
            search_open: false,
            offset: 0,

            page: vec![],
            embeds: Default::default(),
            pictures: Default::default(),
            figures: Default::default(),
            bases: vec![],
            base: None,
            boards: Vec::new(),
            board: None,
            audio: Default::default(),
            publish: None,
            pairing: None,
            web: Default::default(),
            slides: None,
            pdf: Default::default(),
            zoom: None,
            live_task_origin: None,
            undo_task: None,
            redo_task: None,
            results: None,
            partial_results: None,
            search_index: Default::default(),
            search_panel: Default::default(),
            case_sensitive: false,
            cancel_search: Arc::default(),
            sidebar: Default::default(),
            backlinks: None,
            linked_backlinks: Vec::new(),
            left: true,
            right: true,
            picker: None,
            wiki: Default::default(),
            deleting: None,
            trash: None,
            drafts: None,
            history: None,
            back: vec![],
            ahead: vec![],
            pending_hit: None,
            query_id: 0,
            collapsed: Default::default(),
            status,
            q: cx.new(|cx| InputState::new(w, cx).placeholder("Поиск по заметкам")),
        }
    }
}
impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(all(windows, test))]
        crate::smoke::synthetic_input::isolate(w);
        #[cfg(all(windows, test))]
        smoke::hit_latency::stage(3);
        if self.file_host.is_some() {
            return self.file_window_view(w, cx).into_any_element();
        }
        self.sync_mirror(w, cx);
        self.validate_hover(cx);
        self.images(false, cx);
        self.sync_figures(cx);

        self.pdf_pages(false, cx);
        self.sync_wiki(w, cx);
        self.update_outgoing();
        self.sync_document_links(w, cx);
        self.watch_backlinks(cx);
        self.start_queries(PaneTarget::Active, cx);
        self.start_queries(PaneTarget::Secondary, cx);
        for i in 0..self.grid.branches.len() {
            self.start_queries(
                PaneTarget::Branch(self.grid.branches[i].1.mirror.entity_id()),
                cx,
            );
        }
        self.sync_live_media(cx);
        if self
            .tags
            .as_ref()
            .is_some_and(|p| !p.source.ptr_eq(&Arc::downgrade(&self.v)))
        {
            self.scan_tags(cx);
        }
        let visible = usize::from(self.left) + usize::from(self.sidebar_visible());
        let limit = ((f32::from(w.viewport_size().width) - 380.) / visible.max(1) as f32).max(160.);
        let widths = self.widths.map(|v| px((v as f32).min(limit)));
        if self.appearance.status
            && self.workspace.words
            && self.graph.is_none()
            && !self.special_view()
            && let Some(t) = self.tabs.get_mut(self.active)
        {
            t.update_counts(t.reading || t.popout.is_some(), cx);
        }
        let panel = self.panel();
        if self.workspace.outline
            && self.outline_panel.is_some()
            && self.sidebar_visible()
            && let Some(index) = self.panel_index(RightTab::Outline)
            && let Some(t) = self.tabs.get_mut(index)
        {
            t.outline.update(&t.n);
            self.outline_panel = Some(t.outline.bind_filter(w, cx));
            t.outline.extend_drag(t.e.entity_id(), w, cx);
        }
        let lilac = self.accent();
        let selected = self.selected();
        let scroll = self.tree_scroll.0.borrow().base_handle.clone();
        let motion = self.tree_motion.clone();
        let search_visible = self.workspace.search_enabled
            && (!self.workspace.files_enabled
                || self.search_open
                || !self.term.is_empty()
                || !self.q.read(cx).value().is_empty()
                || self.q.read(cx).focus_handle(cx).is_focused(w));
        let mut left = div()
            .id("files")
            .on_drag_move::<tree_selection::FileDrag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    motion.start(&scroll, drag_scroll::Axis::Tree, w)
                }
            })
            // A detached window can cover the tree or lie outside it.
            .capture_any_mouse_up(tree_selection::outside)
            .on_mouse_up_out(MouseButton::Left, tree_selection::outside)
            .w(widths[0])
            .flex_1()
            .min_h_0()
            .when(self.term.is_empty(), |d| {
                d.flex().flex_col().overflow_hidden()
            })
            .when(!self.term.is_empty(), |d| d.overflow_y_scroll())
            .bg(panel)
            .px_2()
            .py_1()
            .when(search_visible, |d| d.child(Input::new(&self.q)));
        if !self.selection.files.is_empty() && self.term.is_empty() {
            left = left.child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("Выбрано · {}", self.selection.files.len())),
                    )
                    .when(self.workspace.bookmarks_enabled, |d| {
                        d.child(self.tool(80048, Icon::Bookmark, Cmd::MarkSelection, cx))
                    })
                    .child(self.btn(80049, "×".into(), Cmd::ClearSelection, cx)),
            );
        }
        if self.offset > 0 && !self.term.is_empty() {
            left = left.child(self.btn(
                4,
                "← Назад".into(),
                Cmd::Page(self.offset.saturating_sub(200)),
                cx,
            ))
        }
        let tree = self.term.is_empty();
        let searching = !tree;
        if searching {
            left = left.child(self.search_view(cx))
        } else if search_visible {
            left = left.child(self.recent_view(cx))
        }
        if self.workspace.files_enabled && tree && !search_visible && !self.paths.is_empty() {
            left = left.child(
                uniform_list(
                    "vault-tree",
                    self.paths.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| s.paths.get(i).map(|p| s.tree_row(i, p, cx)))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.tree_scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            );
        }
        if searching
            && self
                .results
                .as_ref()
                .is_some_and(|r| self.offset + 200 < r.files)
        {
            left = left.child(self.btn(5, "Далее →".into(), Cmd::Page(self.offset + 200), cx))
        }
        if !self.workspace.files_enabled && !self.workspace.search_enabled && !self.bookmarks {
            left = left
                .child(
                    div()
                        .p_2()
                        .child("Включите файлы, поиск или закладки в настройках"),
                )
                .child(self.btn(80065, "Настройки".into(), Cmd::Settings, cx));
        }
        if self.bookmarks {
            left = self.marks_panel(widths[0], cx);
        }
        let left = div()
            .flex()
            .flex_col()
            .h_full()
            .flex_none()
            .w(widths[0])
            .bg(panel)
            .child(self.left_toolbar(search_visible, cx))
            .child(left)
            .child(
                div()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(selected)
                    .child(div().min_w_0().flex_1().overflow_hidden().child(self.btn(
                        1,
                        self.v.name().unwrap_or_else(|| "Открыть папку".into()),
                        Cmd::Folder,
                        cx,
                    )))
                    .child(self.tool(39, Icon::Settings, Cmd::Settings, cx)),
            );
        let area_width = f32::from(w.viewport_size().width)
            - 48.
            - if self.left {
                f32::from(widths[0]) + 5.
            } else {
                0.
            }
            - if self.right {
                f32::from(widths[1]) + 5.
            } else {
                0.
            };
        let linked_width = if self.linked_backlinks.is_empty() {
            0.
        } else {
            (area_width * 0.42).clamp(185., 480.)
        };
        self.prepare_stack(area_width - linked_width, cx);
        let mut nav = self.tab_strip(false, None, cx);
        nav = self.empty_strip(nav, false, cx);
        if let Some(g) = self.graph.as_ref().or(self.graph_tab.as_ref()) {
            let active = self.graph.is_some();
            let title = if g.options.local.is_some() {
                "Локальный граф"
            } else {
                "Граф"
            };
            let desk = cx.weak_entity();
            let tab = div()
                .id("graph-tab")
                .flex_none()
                .rounded_md()
                .when(active, |d| d.bg(selected).px_3().py_2().child(title))
                .when(!active, |d| {
                    d.child(self.btn(38, title.into(), Cmd::ResumeGraph, cx))
                });
            #[cfg(all(test, windows))]
            let tab = tab.relative().child(
                canvas(
                    |_, _, _| (),
                    |bounds, _, _, _| {
                        crate::smoke::MARK_GRAPH.with(|p| p.set(Some(bounds.center())));
                    },
                )
                .absolute()
                .inset_0(),
            );
            nav = nav.child(tab.context_menu(move |menu, _, cx| {
                let Some(owner) = desk.upgrade() else {
                    return menu;
                };
                let s = owner.read(cx);
                let Some(graph) = s.graph.as_ref().or(s.graph_tab.as_ref()) else {
                    return menu;
                };
                let Ok(mark) = vault::GraphBookmark::try_from(graph.state(true, cx)) else {
                    return menu;
                };
                bookmarks::menu_item(
                    menu,
                    &desk,
                    Cmd::ToggleMark(vault::Bookmark::Graph(mark)),
                    cx,
                )
            }));
        }
        let note_view = !self.special_view() && self.graph.is_none() && !self.tabs.is_empty();
        let show_header = note_view && self.workspace.header;
        let nav_tools = |d: Div| {
            d.child(self.tool(12, Icon::Back, Cmd::GoBack, cx))
                .child(self.tool(13, Icon::Forward, Cmd::GoForward, cx))
        };
        let actions = |d: Div| {
            if note_view {
                d.child(self.note_actions(PaneTarget::Active, self.preview(), cx))
            } else {
                d.child(self.tool(
                    15,
                    Icon::More,
                    if self.empty_index().is_some() || self.active_file_path().is_some() {
                        Cmd::Menu
                    } else {
                        Cmd::Palette
                    },
                    cx,
                ))
            }
        };
        let top = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(40.))
            .bg(panel)
            .px_1()
            .when(self.split.is_some(), |d| {
                d.border_b_1().border_color(selected)
            })
            .child(self.tool(11, Icon::Left, Cmd::ToggleLeft, cx))
            .when(!show_header && self.split.is_none(), nav_tools)
            .child(nav)
            .when(
                self.active_file_path()
                    .is_some_and(|p| !self.shared_file(&p) && self.grid.file(&p).is_none()),
                |d| d.child(self.tool(187000, Icon::Detach, Cmd::Popout, cx)),
            )
            .when(
                !note_view
                    && self.empty_index().is_none()
                    && (self.graph.is_some() || self.special_view()),
                |d| d.child(self.tool(14, Icon::Close, Cmd::Close, cx)),
            )
            .when(!show_header, actions)
            .child(self.tool(6, Icon::Add, Cmd::NewTab, cx))
            .child(self.tool(16, Icon::Right, Cmd::ToggleRight, cx));
        let mut area = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .pb_4()
            .pt_1()
            .flex()
            .flex_col()
            .items_center();
        if let Some(t) = self.tabs.get(self.active) {
            let font = if self.appearance.mono {
                "Consolas"
            } else {
                "Segoe UI"
            };
            let size = px(self.appearance.font as f32);
            if show_header {
                area =
                    area.child(self.note_header(PaneTarget::Active, &t.n.path, self.preview(), cx));
            }
            let body = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(font)
                .text_size(size)
                .when(self.workspace.readable, |s| s.max_w(px(760.)));
            area = area.child(if self.preview() {
                body.id("reader-body")
                    .child(self.reading_view(PaneTarget::Active, cx))
            } else {
                let id = t.e.entity_id();
                self.card_events(body.id(("live-editor", id)), id, cx)
                    .on_mouse_move(
                        cx.listener(move |s, e: &MouseMoveEvent, _, cx| s.hover_editor(id, e, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, ev: &MouseDownEvent, _, cx| {
                            if let Some(t) = s.tabs.get(s.active).filter(|t| t.e.entity_id() == id)
                            {
                                t.live_press(ev, cx)
                            }
                        }),
                    )
                    .on_click(cx.listener(move |s, ev: &ClickEvent, w, cx| {
                        if let Some(t) = s.tabs.get(s.active).filter(|t| t.e.entity_id() == id)
                            && let Some(hit) = t.live_hit(ev, cx)
                        {
                            cx.stop_propagation();
                            s.apply_inline_hit(id, hit, w, cx);
                        }
                    }))
                    .child(
                        Editor::new(&t.e)
                            .size_full()
                            .appearance(false)
                            .bordered(false)
                            .font_family(font)
                            .text_size(size)
                            .aria_label("Текст заметки"),
                    )
                    .when(self.workspace.live, |body| {
                        body.relative().child(live::grips::layer(id, cx)).when(
                            self.workspace.properties && t.live.1.property_rows.get() > 0,
                            |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .overflow_hidden()
                                        .child(self.inline_properties(t, cx)),
                                )
                            },
                        )
                    })
            });
        }
        if let Some(view) = &self.base {
            area = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(self.base_view(view, cx));
        }
        if let Some(view) = &self.board {
            area = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .overflow_hidden()
                .child(self.board_view(view, cx));
        }
        if let Some(g) = &self.graph {
            area = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.graph_view(g, cx));
        }
        if let Some(i) = self.web.active {
            area = self.web_view(i, cx)
        }
        if let Some(t) = &self.pdf.active {
            area = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .overflow_hidden()
                .child(self.pdf_overlay(
                    t,
                    w.viewport_size().width - if self.left { widths[0] } else { px(0.) } < px(600.),
                    cx,
                ));
        }
        if self.empty_index().is_some()
            || (self.tabs.is_empty() && !self.special_view() && self.graph.is_none())
        {
            area = self.empty_view(PaneTarget::Active, cx);
        }
        if let Some(path) = self.active_file_path()
            && self.files_out.contains_key(&path)
        {
            area = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(path)
                .child(self.btn(187002, "Перейти в отдельное окно ↗".into(), Cmd::Popout, cx));
        }
        let mut right = self.sidebar_view(widths[1], cx);
        if let Some(rows) = &self.drafts {
            right = div()
                .id("drafts")
                .w(px(288.))
                .h_full()
                .overflow_y_scroll()
                .flex_none()
                .bg(panel)
                .p_3()
                .text_color(lilac)
                .child(self.btn(24, "← Закрыть черновики".into(), Cmd::Cancel, cx));
            if rows.is_empty() {
                right = right.child("Нет черновиков")
            } else {
                right = right.child(div().py_2().child("Восстановить в отдельную копию"))
            }
            for (i, item) in rows.iter().enumerate() {
                let age = item.modified.elapsed().unwrap_or_default().as_secs();
                right = right.child(self.btn(
                    60000 + i,
                    format!("{} · {} Б · {} с", item.path, item.bytes, age),
                    Cmd::RecoverDraft(item.clone()),
                    cx,
                ))
            }
        }
        if let Some(rows) = &self.trash {
            right = div()
                .id("trash")
                .w(px(272.))
                .h_full()
                .overflow_y_scroll()
                .flex_none()
                .bg(panel)
                .p_3()
                .text_color(lilac)
                .child(self.btn(21, "← Закрыть корзину".into(), Cmd::Cancel, cx));
            if rows.is_empty() {
                right = right.child("Корзина пуста")
            } else {
                right = right.child(div().py_2().child("Восстановить заметку"))
            }
            for (i, item) in rows.iter().enumerate() {
                let age = item.modified.elapsed().unwrap_or_default().as_secs() / 60;
                right = right.child(self.btn(
                    50000 + i,
                    format!("{} · {age} мин", item.path),
                    Cmd::Undelete(item.clone()),
                    cx,
                ))
            }
        }
        let area = self.stack_area(false, area, cx);
        let center = div().flex().flex_1().min_w_0().min_h_0();
        let with_right = |d: Div| {
            d.children(self.linked_view(linked_width, cx))
                .when(self.sidebar_visible(), |d| {
                    d.child(self.divider(1, cx)).child(right)
                })
        };
        let center = if self.split.is_some() && self.graph.is_none() && self.web.active.is_none() {
            with_right(center.child(self.groups(top, area, cx)))
        } else {
            with_right(
                center.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(top)
                        .child(div().flex().flex_1().min_h_0().child(area)),
                ),
            )
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("Segoe UI")
            .text_sm()
            .text_color(rgb(if self.appearance.light {
                0x272433
            } else {
                0xeeeaf9
            }))
            .bg(rgb(if self.appearance.light {
                0xffffff
            } else {
                0x1e1e20
            }))
            .track_focus(&self.view_focus)
            .on_modifiers_changed(cx.listener(Self::hover_modifiers))
            .on_scroll(cx.listener(|s, _, _, cx| s.dismiss_hover(cx)))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if s.hover
                    .as_ref()
                    .is_some_and(|h| !h.in_window(None) || h.position != e.position)
                {
                    s.dismiss_hover(cx)
                }
                if let Some((i, start, width)) = s.resize {
                    if e.dragging() {
                        let dx = f32::from(e.position.x - start);
                        s.widths[i] = (width as f32 + if i == 0 { dx } else { -dx })
                            .round()
                            .clamp(160., 600.) as u16;
                        cx.notify()
                    } else {
                        s.resize = None
                    }
                }
            }))
            .capture_any_mouse_down(cx.listener(|s, e: &MouseDownEvent, _, cx| {
                s.dismiss_hover(cx);
                if e.button == MouseButton::Left {
                    s.end_resize();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|s, _, _, _| s.end_resize()))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, cx| {
                    if s.drag_group_divider(e.position) {
                        cx.notify();
                    }
                    s.end_resize()
                }),
            )
            .when(self.wiki.pair.is_some(), |d| {
                use gpui_component::input::{Redo, Undo};
                d.capture_action(cx.listener(|s, _: &Undo, w, cx| s.wiki_history(true, w, cx)))
                    .capture_action(cx.listener(|s, _: &Redo, w, cx| s.wiki_history(false, w, cx)))
            })
            .when(self.wiki.popup.is_none(), |d| {
                use gpui_component::input::Paste;
                d.capture_action(cx.listener(|s, _: &Paste, w, cx| {
                    if s.note_paste(w, cx) {
                        cx.stop_propagation();
                        w.prevent_default();
                    }
                }))
            })
            .when(self.workspace.live && self.wiki.popup.is_none(), |d| {
                use gpui_component::input::{IndentInline, OutdentInline};
                d.capture_action(cx.listener(|s, _: &IndentInline, w, cx| {
                    if s.table_tab(false, w, cx) {
                        cx.stop_propagation();
                        w.prevent_default();
                    }
                }))
                .capture_action(cx.listener(|s, _: &OutdentInline, w, cx| {
                    if s.table_tab(true, w, cx) {
                        cx.stop_propagation();
                        w.prevent_default();
                    }
                }))
            })
            .when(self.wiki.popup.is_some(), |d| {
                use gpui_component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp};
                d.capture_action(cx.listener(|s, e: &Enter, w, cx| {
                    if !e.shift && !e.secondary {
                        s.wiki_action("enter", w, cx);
                    }
                }))
                .capture_action(cx.listener(|s, _: &IndentInline, w, cx| {
                    s.wiki_action("tab", w, cx);
                }))
                .capture_action(cx.listener(|s, _: &MoveDown, w, cx| {
                    s.wiki_action("down", w, cx);
                }))
                .capture_action(cx.listener(|s, _: &MoveUp, w, cx| {
                    s.wiki_action("up", w, cx);
                }))
                .capture_action(cx.listener(|s, _: &Escape, w, cx| {
                    s.wiki_action("escape", w, cx);
                }))
            })
            .capture_key_down(cx.listener(Self::key))
            .when_some(self.layout_error.as_ref(), |d, e| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .p_2()
                        .bg(panel)
                        .child(div().flex_1().child(format!("Раскладка недоступна · {e}")))
                        .child(self.btn(
                            94501,
                            "Закрыть без сохранения раскладки".into(),
                            Cmd::CloseWithoutLayout,
                            cx,
                        ))
                        .child(self.btn(94502, "Скрыть".into(), Cmd::DismissLayoutError, cx)),
                )
            })
            .when_some(self.move_log.as_ref(), |d, rows| {
                d.child(
                    div()
                        .id("rename-report")
                        .max_h(px(215.))
                        .overflow_y_scroll()
                        .bg(panel)
                        .p_3()
                        .child(
                            div()
                                .flex()
                                .child(self.btn(36, "Закрыть журнал".into(), Cmd::Cancel, cx))
                                .child(self.btn(
                                    37,
                                    "Отменить переименование".into(),
                                    Cmd::UndoMove,
                                    cx,
                                )),
                        )
                        .children(rows.iter().map(|line| div().child(line.clone()))),
                )
            })
            .when_some(self.rename.as_ref(), |d, r| {
                d.child(self.rename_view(r, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.appearance.ribbon, |d| d.child(self.ribbon(cx)))
                    .when(self.left, |d| d.child(left).child(self.divider(0, cx)))
                    .child(center),
            )
            .when(self.audio.busy() || self.audio.playing(), |d| {
                d.child(self.audio_bar(w.viewport_size().width < px(720.), cx))
            })
            .when_some(self.deleting.clone(), |d, (p, _)| {
                d.child(
                    div()
                        .flex()
                        .bg(panel)
                        .p_2()
                        .gap_3()
                        .child(format!("Переместить «{p}» в корзину?"))
                        .child(self.btn(22, "Отмена".into(), Cmd::Cancel, cx))
                        .child(self.btn(23, "В корзину".into(), Cmd::ConfirmDelete, cx)),
                )
            })
            .children(self.conflict_bar(cx))
            .child(
                div()
                    .bg(panel)
                    .px_4()
                    .py_1()
                    .text_color(lilac)
                    .flex()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(self.status.clone()),
                    )
                    .when(
                        self.appearance.status && self.graph.is_none() && !self.special_view(),
                        |d| {
                            d.when_some(self.tabs.get(self.active), |d, t| {
                                let mode = if self.preview() {
                                    "Чтение"
                                } else if self.workspace.live {
                                    "Live Preview"
                                } else {
                                    "Исходник"
                                };
                                if self.workspace.live
                                    && !self.preview()
                                    && let Some((height, width)) = t.live.dimensions(t.e.read(cx))
                                {
                                    return d.child(
                                        div()
                                            .id("table-selection")
                                            .cursor_pointer()
                                            .text_color(lilac)
                                            .child(format!(
                                                "Ячейки {height} × {width}  ·  Копировать"
                                            ))
                                            .on_click(cx.listener(|s, _, w, cx| {
                                                s.action(
                                                    Cmd::Cells(live_table::Cells::CopyRange),
                                                    w,
                                                    cx,
                                                )
                                            })),
                                    );
                                }
                                d.child(t.status_counts(mode, self.workspace.words))
                            })
                        },
                    ),
            )
            .when(self.split.is_some(), |d| d.child(self.divider_events(cx)))
            .children(self.hover_card(None, w, cx))
            .when_some(self.wiki.popup.as_ref(), |d, p| {
                d.child(self.wiki_view(p, w, cx))
            })
            .when(self.tab_menu, |d| d.child(self.document_menu(cx)))
            .when_some(self.manager.as_ref(), |d, m| {
                d.child(self.manager_view(m, cx))
            })
            .when_some(
                self.picker
                    .as_ref()
                    .filter(|_| self.inline_field(cx).is_none()),
                |d, p| d.child(self.picker_view(p, cx)),
            )
            .when_some(self.pairing.as_ref(), |d, p| d.child(self.pair_view(p, cx)))
            .when_some(self.publish.as_ref(), |d, p| {
                d.child(self.publish_view(p, cx))
            })
            .when_some(self.slides.as_ref(), |d, show| {
                d.child(self.slide_view(show, w, cx))
            })
            .when_some(self.zoom.as_ref(), |d, path| {
                d.child(self.picture_overlay(path, cx))
            })
            .when_some(self.card_overlay(cx), |d, overlay| d.child(overlay))
            .when_some(self.base_rename_overlay(cx), |d, overlay| d.child(overlay))
            .when_some(self.mark_edit.as_ref(), |d, edit| {
                d.child(self.mark_form(edit, cx))
            })
            .when_some(self.review.as_ref(), |d, r| {
                d.child(self.review_view(r, cx))
            })
            .when_some(self.move_progress.clone(), |d, message| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(rgba(0x00000066))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .bg(panel)
                                .rounded_lg()
                                .shadow_lg()
                                .p_4()
                                .max_w(px(520.))
                                .child(message),
                        ),
                )
            })
            .map(|d| {
                #[cfg(all(test, windows))]
                smoke::hit_latency::stage(4);
                d
            })
            .into_any_element()
    }
}
fn sample_tabs(desk: Entity<Desk>, mut samples: Vec<u128>, w: &mut Window, cx: &mut App) {
    if samples.len() == 100 {
        vault::record("gpui", &samples);
        return;
    }
    let i = samples.len() % 2;
    let start = std::time::Instant::now();
    desk.update(cx, |s, cx| {
        s.action(Cmd::Open(s.tabs[i].n.path.clone()), w, cx)
    });
    w.on_next_frame(move |w, cx| {
        samples.push(start.elapsed().as_micros());
        sample_tabs(desk, samples, w, cx)
    });
}
fn main() -> std::process::ExitCode {
    let first = std::env::args_os().nth(1);
    if first.as_deref() == Some(std::ffi::OsStr::new("--figure-stdio")) {
        return figures::worker();
    }
    #[cfg(windows)]
    if let Some(mode @ ("--pdf-render-stdio" | "--pdf-thumbnail-stdio" | "--pdf-outline-stdio")) =
        first.as_ref().and_then(|arg| arg.to_str())
    {
        return match pdf::worker(mode) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(_) => std::process::ExitCode::FAILURE,
        };
    }
    run(first.map(Into::into));
    std::process::ExitCode::SUCCESS
}
fn run(folder: Option<std::path::PathBuf>) {
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        let mut status = "Выберите папку с Markdown".to_string();
        let v = folder
            .as_ref()
            .map(|p| {
                Vault::open(p).unwrap_or_else(|e| {
                    status = e;
                    Vault::default()
                })
            })
            .unwrap_or_default();
        let layouts = if v.name().is_some() {
            v.layouts()
        } else {
            Ok(vault::Layouts::default())
        };
        let saved = layouts
            .as_ref()
            .ok()
            .and_then(|l| l.last.as_ref())
            .and_then(|l| l.window.as_ref())
            .filter(|_| {
                std::env::var_os("CK_BENCH").is_none() && std::env::var_os("CK_TABS").is_none()
            });
        let Some((display_id, bounds)) = placement::restore(saved, None, [1100., 740.], cx) else {
            cx.quit();
            return;
        };
        let options = WindowOptions {
            display_id,
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some("CheKakObs".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.open_window(options, move |w, cx| {
            let main_id = w.window_handle().window_id();
            cx.on_window_closed(move |cx, id| {
                if main_id == id {
                    cx.quit()
                }
            })
            .detach();
            let desk = cx.new(|cx| {
                let appearance = v.appearance().unwrap_or_default();
                let workspace = v.workspace().unwrap_or_default();
                settings::theme(appearance.light, cx);
                let mut s = Desk::build(v.into(), appearance, workspace, status, w, cx);
                s.startup_with(layouts, w, cx);
                cx.spawn_in(w, async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(4))
                            .await;
                        let Ok((before, paths, watch, query)) = this.update(cx, |s, _| {
                            (
                                s.v.clone(),
                                s.tabs.iter().map(|t| t.n.path.clone()).collect::<Vec<_>>(),
                                s.results.as_ref().map(|_| s.search_index.clone()),
                                s.query_id,
                            )
                        }) else {
                            break;
                        };
                        let source = before.clone();
                        let (scan, paths, changed) = cx
                            .background_executor()
                            .spawn(async move {
                                let scan = source.rescan(&paths);
                                let changed = matches!(scan, Ok(None))
                                    && watch.is_some_and(|index| index.changed(&source));
                                (scan, paths, changed)
                            })
                            .await;
                        if this
                            .update(cx, |s, cx| {
                                if s.move_progress.is_some()
                                    || !Arc::ptr_eq(&before, &s.v)
                                    || !s.tabs.iter().map(|t| &t.n.path).eq(paths.iter())
                                {
                                    return;
                                }
                                match scan {
                                    Ok(Some(next)) => {
                                        s.v = Arc::new(next);
                                        s.build_graph(true, cx);
                                        s.offset = 0;
                                        s.refresh(cx)
                                    }
                                    Err(e) => {
                                        s.status = format!("Обновление дерева · {e}");
                                        cx.notify()
                                    }
                                    Ok(None) if changed && s.query_id == query => s.refresh(cx),
                                    Ok(None) => (),
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                // Settings observes Desk too. Always sync editors in their own window.
                let editor_window = w.window_handle();
                cx.spawn_in(w, async move |this, cx| {
                    loop {
                        cx.background_executor().timer(autosave::TICK).await;
                        if editor_window
                            .update(cx, |_, w, cx| {
                                this.update(cx, |s, cx| {
                                    if s.move_progress.is_some() {
                                        return;
                                    }
                                    #[cfg(all(test, windows))]
                                    let poll_start = std::time::Instant::now();
                                    let term = s.q.read(cx).value().to_string();
                                    s.poll_audio(cx);
                                    s.poll_graph(cx);
                                    s.poll_heading(cx);
                                    s.watch_backlinks(cx);
                                    if s.workspace.search_enabled {
                                        s.poll_recent(&term, cx);
                                    }
                                    if s.workspace.search_enabled && term != s.term {
                                        if !term.is_empty() {
                                            s.parked_query = None;
                                        }
                                        s.term = term;
                                        s.action(Cmd::Page(0), w, cx)
                                    }
                                    let full = s.autosave.full_sync_due(std::time::Instant::now());
                                    #[cfg(all(test, windows))]
                                    let io_start = std::time::Instant::now();
                                    let ready = s.periodic(full, w, cx);
                                    if full {
                                        // Reading snapshots use the editor even during a conflict.
                                        s.poll_readers(cx);
                                        if ready {
                                            s.poll_embeds(cx);
                                        } else if s.zoom.is_some() {
                                            // A note conflict must not freeze the original image.
                                            s.images(true, cx);
                                        }
                                    }
                                    #[cfg(all(test, windows))]
                                    smoke::input_bench::poll(full, poll_start, io_start);
                                })
                            })
                            .and_then(|result| result)
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                s
            });
            #[cfg(test)]
            smoke::exercise(desk.clone(), folder.unwrap(), w);
            let test = desk.clone();
            w.on_next_frame(move |w, cx| {
                if vault::ready() && test.read(cx).v.search("", 0).len() >= 32 {
                    test.update(cx, |s, cx| {
                        for p in s.v.search("", 0).into_iter().take(32) {
                            s.open(p, w, cx)
                        }
                    });
                    w.on_next_frame(move |w, cx| sample_tabs(test, vec![], w, cx));
                }
            });
            let handle = desk.clone();
            w.on_window_should_close(cx, move |w, cx| {
                handle.update(cx, |s, cx| {
                    s.can_leave_recording(cx) && s.save_session(w, cx)
                })
            });
            cx.new(|cx| Root::new(desk, w, cx))
        })
        .detach();
        cx.activate(true)
    })
}

#[cfg(test)]
mod smoke;
