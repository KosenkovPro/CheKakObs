use gpui::{prelude::*, *};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::{
    Root, Theme, ThemeMode,
    input::{Editor, EditorState, Input, InputState},
};
use std::sync::Arc;
use vault::{Draft, Note, Snapshot, Vault};
const APP_ID: &str = "pro.kosenkov.chekakobs";
mod autosave;
mod backlinks;
mod bases;
mod board;
mod bookmarks;
mod composer;
mod conflict;
mod empty_tabs;
mod figures;
mod fonts;
mod font_wheel;
mod footnotes;
mod formatting;
mod editor_menu;
mod spelling;
mod go_to;
mod graph;
mod grid;
mod linked_backlinks;
mod linked_window;
mod main_links;
mod note_header;
mod note_path;
mod recovery_panel;
use grid::PaneTarget;
mod groups;
mod hotkeys;
mod icons;
mod mark_edit;
mod sidebar;
mod suggestions;
mod sync_scroll;
mod syntax;
use vault::RightTab;
mod external;
mod folding;
mod journal;
mod launch;
mod layout;
mod live;
mod live_cards;
mod live_media;
mod live_table;
mod table_size;
mod media_window;
mod navigation;
mod outline;
mod pairing;
mod paste_picture;
mod paste_html;
mod drop_text;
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
mod accent;
mod clipper;
mod drag_scroll;
mod extensions;
mod file_tabs;
mod file_window;
mod mcp_config;
mod mcp_editor;
mod mcp_find;
mod mcp_session;
mod pane_file;
mod panel_order;
mod proposal;
mod rename;
mod undo_log;
mod reopen;
mod ribbon;
mod search_navigation;
mod search_panel;
mod settings;
mod slash;
mod slides;
mod stack;
mod status;
mod tab_search;
mod tabs;
mod tags;
mod tree_controls;
mod tree_menu;
mod tree_selection;
mod updates;
mod vault_menu;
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
    popout_pin: Option<bool>,
    main_position: Option<(vault::View, gpui_component::input::Rope)>,
    opening: bool,
    reading: bool,
    // Consumed once by the owning window after the GPUI editor is attached.
    open_window_reader: std::cell::Cell<bool>,
    outline: outline::Tree,
    reading_scroll: reading::Viewport,
    live: live::Index,
    counts: Option<words::Counter>,
    window_selection: Option<words::Counter>,
    pinned: bool,
    draft: Option<Draft>,
    picture_paste: paste_picture::PasteState,
    local_saves: autosave::LocalSaves,
    save_cache: autosave::BufferCache,
    conflict: Option<String>,
    n: Note,
    e: Entity<EditorState>,
}
struct Desk {
    font_wheel: font_wheel::Gesture,
    file_host: Option<file_window::Host>,
    files_out: file_window::Windows,
    graph_host: Option<graph::window::Host>,
    graph_editor: std::rc::Rc<std::cell::Cell<Option<AnyWindowHandle>>>,
    graph_windows: graph::window::Windows,
    graph_opening: Option<EntityId>,
    graph_pending: std::collections::BTreeSet<String>,
    media_out: media_window::Windows,
    file_openings: file_window::Openings,
    autosave: autosave::Schedule,
    pending_save: Option<autosave::Pending>,
    sweep: external::Sweep,
    review: Option<conflict::Review>,
    hover: Option<preview::Hover>,
    footnote_panel: bool,
    footnote_list: std::cell::RefCell<footnotes::List>,
    stacked: bool,
    labels: stack::Labels,
    strips: [tabs::Strip; 2],
    split: Option<groups::Pane>,
    sync_scroll: sync_scroll::State,
    grid: grid::Grid,
    outline_panel: Option<Entity<InputState>>,
    tags: Option<tags::Panel>,
    layouts: vault::Layouts,
    manager: Option<layout::Manager>,
    layout_error: Option<String>,
    widths: [u16; 2],
    navigation_percent: u8,
    resize: Option<(usize, Pixels, u16)>,
    view_focus: FocusHandle,
    tree_focus: FocusHandle,
    tree_cursor: Option<String>,
    followed_file: Option<String>,
    appearance: vault::Appearance,
    workspace: vault::Workspace,
    settings_owner: AnyWindowHandle,
    preferences_window: Option<AnyWindowHandle>,
    preferences_pending: bool,
    update_panel: Entity<settings::updates::Panel>,
    tab_menu: bool,
    bookmarks: bool,
    mark_cache: bookmarks::Cache,
    mark_transfer: Option<std::rc::Rc<mark_edit::Drag>>,
    mark_scroll: UniformListScrollHandle,
    mark_edit: Option<mark_edit::Edit>,
    graph: Option<graph::Graph>,
    graph_tab: Option<graph::Graph>,
    extra_graphs: Vec<graph::Graph>,
    graph_slot: usize,
    move_log: Option<undo_log::Log>,
    log_scan: Arc<()>,
    daily_pending: bool,
    undo_write: Option<mcp_session::WriteReceipt>,
    rename: Option<rename::Rename>,
    move_progress: Option<String>,
    composition_write: Option<mcp_session::WriteReceipt>,
    rename_write: Option<mcp_session::WriteReceipt>,
    v: std::sync::Arc<Vault>,
    tabs: Vec<Tab>,
    closed: Vec<reopen::Closed>,
    closed_epoch: u64,
    tab_visits: tab_search::Visits,
    recent_documents: Vec<String>,
    quick_index: vault::quick::Index,
    quick_alias_epoch: Arc<vault::quick::AliasWatch>,
    active: usize,
    q: Entity<InputState>,
    term: String,
    empty_tabs: Vec<bool>,
    popouts: Vec<AnyWindowHandle>,
    window_blocks: std::collections::HashMap<EntityId, bases::WindowBlocks>,
    window_epoch: Arc<()>,
    // Each pending editor or file window holds one weak lease until its row
    // has joined this layout. A replacement layout starts a fresh count.
    window_openings: std::rc::Rc<()>,
    // Layout changes replace window_epoch but keep the same vault open.
    spelling_generation: std::cell::Cell<u64>,
    vault_session: Arc<()>,
    pending_recoveries: Vec<Arc<Vault>>,
    recovery_receipt: Option<recovery_panel::Receipt>,
    window_rows: std::collections::HashMap<WindowId, tabs::WindowRow>,
    main_links: [tabs::WindowRow; 2],
    linked_sources: std::collections::HashMap<EntityId, Tab>,
    window_slides: std::collections::HashMap<WindowId, slides::Show>,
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
    reader_find: Option<reading::find::Find>,
    reader_selection: reading::selection::Selection,
    embeds: reading::Embeds,
    pictures: pictures::Cache,
    figures: figures::Cache,
    bases: Vec<vault::BaseState>,
    base: Option<bases::View>,
    property_steps: bases::PropertySteps,
    boards: Vec<vault::BoardState>,
    board: Option<board::View>,
    canvas_cache: board::Cache,
    audio: recorder::Audio,
    publish: Option<publish::Panel>,
    proposal: Option<proposal::Review>,
    clip: Option<clipper::Panel>,
    pairing: Option<pairing::Panel>,
    web: web::Tabs,
    slides: Option<slides::Show>,
    pdf: pdf::Pdf,
    zoom: Option<String>,
    live_task_origin: Option<(EntityId, gpui_component::input::Rope)>,
    history_press: hotkeys::HistoryPress,
    task_trail: reading::TaskTrail,
    results: Option<vault::Results>,
    partial_results: Option<vault::Results>,
    search_index: vault::SearchIndex,
    window_search_epoch: Arc<()>,
    search_history_epoch: Arc<()>,
    search_panel: search_panel::Panel,
    case_sensitive: bool,
    cancel_search: Arc<std::sync::atomic::AtomicBool>,
    sidebar: sidebar::State,
    backlinks: Option<backlinks::Panel>,
    linked_backlinks: Vec<linked_backlinks::Linked>,
    window_mentions: std::collections::HashMap<WindowId, popout::mentions::Rail>,
    left: bool,
    right: bool,
    deleting: Option<(String, String, Arc<()>)>,
    trash: Option<recovery_panel::List<vault::Deleted>>,
    drafts: Option<recovery_panel::List<Snapshot>>,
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
    NewTab(Note),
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
    BalanceGroups,
    SyncScroll,
    FindTabs,
    RecentTabs,
    TabHit(Box<tab_search::Hit>),
    NextGroup,
    PreviousGroup,
    FocusGroup(grid::Direction),
    SwitchGroup,
    GroupTab(String),
    MergeGroups,
    Popout,
    LinkedPopout,
    LinkedTab,
    ToWindow(AnyWindowHandle),
    Stack,
    Cycle(bool),
    TabNumber(usize),
    CloseOtherTab,
    OtherRead,
    Tags,
    Outline,
    Footnotes,
    InsertFootnote(bool),
    VisitFootnote,
    Properties,
    AllProperties,
    AddProperty,
    NoteProperties,
    AddInlineProperty,
    Property(String, vault::properties::Action, String, String),
    CheckProperty(String, usize, bool, String, String),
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
    ToggleComment,
    ToggleFence,
    InsertMath(bool),
    InsertMermaid,
    InsertQuery,
    InsertBaseBlock,
    ListEdit(vault::ListKey),
    Section(vault::SectionAction),
    Surround(char),
    Occurrence(vault::Occurrence),
    CursorVertical(bool),
    CycleCursor(bool),
    ReorderLines(vault::LineAction),
    LineClipboard(bool),
    PasteLines,
    LocalLinkHistory(bool),
    CopyBlockLink(bool),
    PastePicture,
    PasteText(bool),
    PasteHtml,
    ResizeImage(vault::ImageSize),
    ToggleEmbed,
    EditCaption,
    EditLink,
    CursorLink(bool),
    CursorTag(bool),
    SearchProperty(String),
    SearchTag(String, bool),
    LinkBeside(String, String),
    WindowLink(String, String),
    FollowWindow(String, String),
    FollowBeside(String, String),
    FollowSplit(String, String),
    RemoveLink,
    CodeLanguage,
    CopySection,
    CopyCodeBlock,
    SelectCodeBlock,
    Callout(&'static str),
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
    SelectTreeFiles,
    CopyTreePaths,
    CopyTreeLinks,
    MoveTreeFiles,
    NewMarkGroup,
    ManageMark(mark_edit::Action),
    MarkFile(String),
    MarkCursor(bool),
    MarkSearch,
    ToggleMark(vault::Bookmark),
    VisitMark(vault::Bookmark),
    Bookmarks,
    CopyPath,
    OpenExternal,
    FindInNote(bool),
    GoToLine,
    GoToHeading,
    GoToBlock,
    CopyVaultPath,
    CopyUri,
    CopyObsidianUri,
    CopyNoteLink,
    ToggleTitle,
    ToggleHeader,
    ToggleWidth,
    FontLarger,
    FontSmaller,
    FontReset,
    Reveal,
    RevealTree,
    Pin,
    CloseOthers,
    Reopen,
    CloseWindow,
    Graph(bool),
    LocalGraphWindow,
    ResumeGraph,
    GraphControl(graph::Control),
    MoveLog,
    CompositionLog,
    Rename,
    RenameEntry(String),
    BrowseDestination,
    MoveDestination(String),
    EditMove,
    MoveCurrent,
    PlanMove,
    ApplyMove(vault::LinkPolicy),
    UndoMove,
    Compose(bool),
    Web,
    ReviewProposal,
    ImportClip,
    Extension(String, Box<vault::extensions::Command>),
    WebTab(usize),
    WebOp(web::Op),
    Pair,
    Publish,
    ExportNote,
    RecoverRecording,
    StartRecording,
    StopRecording,
    CancelRecording,
    CopyAudioTime,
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
    LinkDetails(usize, Option<usize>),
    Suggest(suggestions::Op),
    LinkSource(String, Arc<vault::SearchHit>),
    Mention(backlinks::Op),
    DocumentBacklinks,
    LinkedBacklinks,
    SelectLinked(EntityId),
    DockLinked(EntityId, Option<usize>),
    WindowLinked(EntityId, EntityId),
    CloseLinked(EntityId),
    DocumentMention(EntityId, backlinks::Op),
    Inspect(Snapshot),
    HistoryEdge(bool),
    ReloadHistory,
    HistoryArchive(String),
    HistoryPeriod,
    PreviewExpiry,
    RecoverExpiry(String),
    CancelExpiry,
    ApplyExpiry(Arc<vault::HistoryPlan>),
    KeepBoth,
    Review(conflict::Action),
    ToggleLeft,
    ToggleRight,
    CycleLeft(bool),
    CycleRight(bool),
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
    RecentVault(std::path::PathBuf),
    Open(String),
    Link(String, String),
    PrepareMissingNote(String, String, String),
    PrepareDaily(String, String),
    Follow(String, String),
    OpenFragment(String, String),
    Read,
    RefreshReading,
    FoldAll(bool),
    ToggleFold,
    FoldCursor(bool),
    FoldLevel(usize),
    Save,
    Page(usize),
}
impl Desk {
    fn recovery_in_progress(&self) -> bool {
        self.pending_recoveries
            .iter()
            .any(|base| base.same_root(&self.v))
    }
    fn wait_for_recovery(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.recovery_in_progress() {
            return false;
        }
        self.status = "Дождитесь завершения восстановления файла".into();
        cx.notify();
        true
    }
    fn focus_document(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.graph.is_none() && !self.special_view()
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
        if !self.guard_file_edit(cx) {
            return;
        }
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
        let blank = self
            .empty_index()
            .filter(|i| !self.main_links[0].links.contains_key(i));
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
                self.main_links[0].remove_link(k);
                self.empty_tabs.remove(k);
                replace_at = self.empty_slots.replace_with_note(k);
            }
            i
        } else {
            let n = incoming.expect("unopened note was read above");
            if let Some(i) = blank {
                self.main_links[0].remove_link(i);
                self.empty_tabs.remove(i);
                replace_at = self.empty_slots.replace_with_note(i);
            }
            let at = replace_at
                .filter(|_| self.split.is_none())
                .unwrap_or(self.tabs.len())
                .min(self.tabs.len());
            let tab = self.resume_note_tab(n, w, cx);
            self.tabs.insert(at, tab);
            at
        };
        if let Some(p) = &mut self.split
            && !p.state.current.contains(&path)
        {
            if self.workspace.default_view == vault::DefaultView::Inherit {
                self.tabs[self.active].reading = inherited;
            }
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
        self.task_trail = Default::default();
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
            // Keep edits made before preedit recoverable without recording IME candidates.
            let text = if editor.is_composing() {
                SharedString::new(editor.committed_text().to_string())
            } else {
                editor.value()
            };
            // Undo can return to the old base after an external edit. Until
            // the disk revision is confirmed, that base is not a safe copy.
            if text.as_ref() != t.n.text.as_str() || (t.conflict.is_some() && t.draft.is_some()) {
                let previous = t.draft.as_ref().map(|d| d.revision().to_owned());
                if let Err(e) =
                    t.n.encoded(&text)
                        .and_then(|raw| self.v.checkpoint(&t.n.path, &raw, &mut t.draft))
                {
                    ok = false;
                    t.conflict = Some(e.clone());
                    self.status = e;
                    cx.notify()
                } else if previous.as_deref() != t.draft.as_ref().map(Draft::revision) {
                    cx.notify();
                }
            } else if t.draft.is_some() {
                // Undo can beat the external-change watcher. Preserve the
                // editor base before the next sync installs a different file.
                if self.v.changed(&t.n.path, &t.n.rev) {
                    let message = match self.v.preserve_buffer(&t.n, &text, &mut t.draft) {
                        Ok(()) => format!("Файл изменился извне · {}", t.n.path),
                        Err(e) => { ok = false; e }
                    };
                    t.conflict = Some(message.clone());
                    self.status = message;
                    cx.notify();
                } else if let Some(d) = t.draft.take()
                    && let Err(e) = d.clear()
                {
                    self.status = format!("{} · {e}", t.n.path);
                    cx.notify();
                }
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
    fn sync_one_note(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.finish_periodic(cx) {
            return false;
        }
        let skip = self
            .tabs
            .iter()
            .map(|t| t.e.entity_id())
            .filter(|other| *other != id)
            .collect::<Vec<_>>();
        self.sync_except(&skip, w, cx)
    }
    fn sync_except(&mut self, skip: &[EntityId], w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.sync_notes(skip, None, w, cx)
    }
    fn sync_notes(
        &mut self,
        skip: &[EntityId],
        draft_only: Option<EntityId>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.checkpoint_except(skip, cx) {
            return false;
        }
        let mut error = None;
        let mut changed = false;
        let mut deferred = false;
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
            if draft_only == Some(t.e.entity_id()) || t.e.read(cx).is_composing() {
                deferred = true;
                continue;
            }
            let text = t.e.read(cx).value();
            let n = &mut t.n;
            if text.as_ref() != n.text.as_str() {
                if t.draft.is_none() {
                    deferred = true;
                    continue;
                }
                match self.v.save(&n.path, &n.rev, &text) {
                    Ok(rev) => {
                        changed = true;
                        t.conflict = None;
                        let cleanup = t.draft.take().and_then(|d| d.clear().err());
                        t.local_saves.record(&n.rev, &rev);
                        n.rev = rev;
                        n.text = text.to_string();
                        n.links = vault::links(&text);
                        if let Some(tags) = &mut self.tags {
                            tags.update_note(n);
                        }
                        self.status = autosave::saved_message(&n.path, self.appearance.language);
                        if let Some(message) = cleanup {
                            self.status.push_str(&format!(" · {message}"));
                        }
                        cx.notify()
                    }
                    Err(e) => {
                        t.conflict = Some(e.clone());
                        error = Some(e)
                    }
                }
            } else {
                let external = self.sweep.pending.remove(&t.e.entity_id());
                if i != self.active
                    && !external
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
                if t.opening {
                    continue;
                }
                let result = self.v.read_if_changed(&n.path, &n.rev).and_then(|next| {
                    if let Some(note) = next {
                        let preserve = t.conflict.is_some() && t.draft.is_some();
                        if preserve {
                            self.v.preserve_buffer(&t.n, &text, &mut t.draft)?;
                        }
                        t.install_external(note, w, cx)?;
                        if preserve {
                            // Keep the verified old base in recovery, no longer
                            // owned by the editor displaying the external file.
                            t.draft = None;
                        }
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                });
                match result {
                    Ok(false) => {
                        if t.conflict.take().is_some() {
                            if let Some(d) = t.draft.take()
                                && let Err(e) = d.clear()
                            {
                                self.status = format!("{} · {e}", t.n.path);
                            }
                            cx.notify()
                        }
                    }
                    Ok(true) => {
                        changed = true;
                        if let Some(tags) = &mut self.tags {
                            tags.update_note(&t.n);
                        }
                        self.status = format!("{} · обновлено извне", t.n.path);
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
        !deferred && self.review.is_none()
    }
    fn after_notes_changed(&mut self, cx: &mut Context<Self>) {
        self.sidebar.catalog.invalidate();
        if Arc::weak_count(&self.quick_alias_epoch) != 0 {
            self.quick_alias_epoch = Arc::default();
            cx.notify();
        }
        if Arc::weak_count(&self.window_search_epoch) != 0 {
            self.window_search_epoch = Arc::new(());
            cx.notify();
        }
        self.refresh_visible_graphs(cx);
        self.refresh_note_readers(cx);
        let dated = !matches!(
            self.workspace.tree_order.unwrap_or_default(),
            vault::TreeOrder::Name | vault::TreeOrder::Reverse
        );
        if dated {
            self.invalidate_dates(cx);
        }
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
        self.daily_pending = false;
        if !self.module_available(&c) {
            self.status = "Модуль выключен".into();
            cx.notify();
            return;
        }
        // Reject navigation before it can modify tab order, selection or history.
        // Saving notes and handling conflicts remain independent of file forms.
        if matches!(
            &c,
            Cmd::Open(_)
                | Cmd::Follow(..)
                | Cmd::OpenFragment(..)
                | Cmd::Link(..)
                | Cmd::PrepareMissingNote(..)
                | Cmd::PrepareDaily(..)
                | Cmd::LinkBeside(..)
                | Cmd::FollowBeside(..)
                | Cmd::FollowSplit(..)
                | Cmd::VisitMark(_)
                | Cmd::GoBack
                | Cmd::GoForward
                | Cmd::Jump(_)
                | Cmd::Cycle(_)
                | Cmd::TabNumber(_)
                | Cmd::New
                | Cmd::NewTab
                | Cmd::NewOtherTab
                | Cmd::SelectEmpty(_)
                | Cmd::LinkedTab
                | Cmd::SelectLinked(_)
                | Cmd::DockLinked(..)
                | Cmd::Split(_)
                | Cmd::Spread(_)
                | Cmd::RotateGroups
                | Cmd::BalanceGroups
                | Cmd::NextGroup
                | Cmd::PreviousGroup
                | Cmd::FocusGroup(_)
                | Cmd::SwitchGroup
                | Cmd::GroupTab(_)
                | Cmd::MergeGroups
                | Cmd::CloseOtherTab
                | Cmd::Reopen
                | Cmd::RandomNote
                | Cmd::UniqueNote
                | Cmd::Today
                | Cmd::Nearby(_)
                | Cmd::NewCanvas
                | Cmd::NewBase
                | Cmd::Quick
                | Cmd::Palette
                | Cmd::FindTabs
                | Cmd::RecentTabs
                | Cmd::TabHit(_)
        ) && !self.guard_file_edit(cx)
        {
            return;
        }
        self.pending_hit = None;
        if let Some(host) = &self.file_host
            && !matches!(&c,Cmd::Open(path) if path==&host.path)
        {
            match c {
                Cmd::Close | Cmd::CloseWindow | Cmd::Popout => {
                    if self.guard_file_edit(cx) {
                        w.remove_window();
                    }
                }
                Cmd::Open(_)
                | Cmd::Follow(_, _)
                | Cmd::OpenFragment(..)
                | Cmd::FindTabs
                | Cmd::Pin
                | Cmd::RecentTabs => host.route(c, cx),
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
        if matches!(
            c,
            Cmd::CloseWindow | Cmd::CloseWithoutLayout | Cmd::Folder | Cmd::RecentVault(_)
        ) && !self.can_leave_recording(cx)
        {
            return;
        }
        self.dismiss_hover(cx);
        let secondary = match c {
            Cmd::Tags => Some(RightTab::Tags),
            Cmd::Outline => Some(RightTab::Outline),
            Cmd::Footnotes => Some(RightTab::Footnotes),
            Cmd::Backlinks => Some(RightTab::Backlinks),
            Cmd::Unlinked => Some(RightTab::Mentions),
            Cmd::History => Some(RightTab::History),
            Cmd::Outgoing => Some(RightTab::Outgoing),
            Cmd::Properties | Cmd::AllProperties => Some(RightTab::Properties),
            _ => None,
        };
        if let Some(kind) = secondary.filter(|&kind| self.can_show_companion(kind)) {
            if self.inspector_composing(cx) { return; }
            if kind == RightTab::History && self.history_visible() {
                self.dismiss_history();
                cx.notify();
                return;
            }
            if kind == RightTab::Properties {
                self.sidebar.catalog.active = matches!(c, Cmd::AllProperties);
            }
            self.select_companion(kind, w, cx);
            return;
        }
        if matches!(
            c,
            Cmd::Outline
                | Cmd::Properties
                | Cmd::AllProperties
                | Cmd::Tags
                | Cmd::Footnotes
                | Cmd::History
                | Cmd::Outgoing
                | Cmd::AddProperty
        ) {
            self.park_backlinks(cx);
            self.trash = None;
            self.drafts = None;
        }
        if matches!(
            c,
            Cmd::Outline
                | Cmd::Tags
                | Cmd::Properties
                | Cmd::AllProperties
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
                | Cmd::AllProperties
                | Cmd::AddProperty
                | Cmd::Backlinks
                | Cmd::Unlinked
                | Cmd::Outgoing
                | Cmd::History
                | Cmd::Trash
                | Cmd::Drafts
        ) {
            self.close_tags();
            self.outline_panel = None;
        }
        if !matches!(c, Cmd::Menu | Cmd::Page(_)) {
            self.tab_menu = false
        }
        if !matches!(c, Cmd::ConfirmDelete) {
            self.deleting = None
        }
        if !matches!(
            c,
            Cmd::BrowseDestination
                | Cmd::EditMove
                | Cmd::PlanMove
                | Cmd::ApplyMove(_)
                | Cmd::Page(_)
        ) {
            self.rename = None
        }
        let beside = matches!(c, Cmd::LinkBeside(..));
        let detached = matches!(c, Cmd::WindowLink(..));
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
            Cmd::Properties | Cmd::AllProperties | Cmd::Outgoing => {
                if !matches!(c, Cmd::Outgoing) {
                    self.sidebar.catalog.active = matches!(c, Cmd::AllProperties);
                }
                self.sidebar.outgoing = matches!(c, Cmd::Outgoing);
                self.leave_graph();
                self.right = true;
                self.close_primary_history();
                self.park_backlinks(cx);
            }
            Cmd::NoteProperties => self.show_property_list(w, cx),
            Cmd::AddProperty | Cmd::AddInlineProperty => {
                if let Err(e) = self.add_property(matches!(c, Cmd::AddInlineProperty), w, cx) {
                    self.status = e;
                }
            }
            Cmd::CheckProperty(key, item, checked, path, rev) => {
                self.check_reading_property(key, item, checked, path, rev, w, cx);
            }
            Cmd::Property(key, i, path, rev) => {
                if let Err(e) = self.open_property(key, i, path, rev, w, cx) {
                    self.status = e;
                }
            }
            Cmd::SearchProperty(query) => self.search_property_query(query, w, cx),
            Cmd::SearchTag(name, toggle) => self.select_tag(&name, toggle, w, cx),
            Cmd::CursorTag(toggle) => {
                if let Some(editor) = self.navigation_editor(cx) {
                    let e = editor.read(cx);
                    match vault::cursor_tag(&e.value(), &e.selections()) {
                        Ok((_, name)) => self.select_tag(&name, toggle, w, cx),
                        Err(error) => self.status = error,
                    }
                }
            }
            Cmd::CursorLink(beside) if self.selected_link(false).is_some() => {
                self.follow_linked_cursor(PaneTarget::Active, beside, None, w, cx);
            }
            _ if self.selected_link(false).is_some() && editor_menu::linked_action(&c) => {
                if self.enabled(&c) && let Some(link) = self.selected_link(false) {
                    let origin = editor_menu::heading_jump(&c).then(|| self.visit(cx)).flatten();
                    let result = self.linked_editor_action(link, &c, w, cx);
                    if let Some(old) = origin && result.is_ok() {
                        self.back.push(old);
                        self.ahead.clear();
                    }
                    self.status = result.unwrap_or_else(|error| error);
                    cx.notify();
                }
            }
            Cmd::CursorLink(beside) => {
                if !self.preview()
                    && !self.special_view()
                    && self.graph.is_none()
                    && let Some(t) = self.tabs.get(self.active)
                {
                    match self.cursor_command(t, beside, cx) {
                        Ok(cmd) => self.action(cmd, w, cx),
                        Err(error) => self.status = error,
                    }
                }
            }
            Cmd::VisitFootnote
            | Cmd::InsertCallout
            | Cmd::Callout(_)
            | Cmd::ToggleComment
            | Cmd::ToggleFence
            | Cmd::InsertMath(_)
            | Cmd::InsertMermaid
            | Cmd::InsertQuery
            | Cmd::InsertBaseBlock
            | Cmd::CopyBlockLink(_)
            | Cmd::PastePicture
            | Cmd::PasteText(_) | Cmd::PasteHtml
            | Cmd::ResizeImage(_)
            | Cmd::ToggleEmbed
            | Cmd::EditCaption
            | Cmd::EditLink
            | Cmd::RemoveLink
            | Cmd::Occurrence(_)
            | Cmd::CursorVertical(_)
            | Cmd::CycleCursor(_)
            | Cmd::ReorderLines(_)
            | Cmd::LineClipboard(_)
            | Cmd::PasteLines
            | Cmd::LocalLinkHistory(_)
            | Cmd::ListEdit(_)
            | Cmd::Section(_)
            | Cmd::Surround(_)
            | Cmd::CodeLanguage
            | Cmd::CopySection
            | Cmd::CopyCodeBlock
            | Cmd::SelectCodeBlock
            | Cmd::InsertFootnote(_)
            | Cmd::Format(_)
            | Cmd::Lines(_)
            | Cmd::Table(_)
            | Cmd::Cells(_) => {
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
                if self.guard_window_fields(cx) && self.sync(w, cx) {
                    w.remove_window()
                }
            }
            Cmd::Settings => self.settings_window(w, cx),
            Cmd::ToWindow(h) if self.empty_index().is_some() => self.send_blank(h, w, cx),
            Cmd::ToWindow(h) => self.send_tab(h, w, cx),
            Cmd::LinkedTab => {
                if self.enabled(&Cmd::LinkedTab)
                    && let Some(link) = self.duplicate_main_link(cx)
                {
                    self.main_links[0].insert_link(self.empty_tabs.len(), Some(link));
                    self.show_empty(None, w, cx);
                }
            }
            Cmd::LinkedPopout => {
                if let Some(link) = self.selected_link(false).cloned() {
                    self.open_linked_window(link.source, Some(&link), w, cx);
                } else if self.enabled(&Cmd::LinkedPopout)
                    && let Some(t) = self.tabs.get(self.active)
                {
                    self.open_linked_window(t.e.entity_id(), None, w, cx);
                }
            }
            Cmd::Popout if self.web.active.is_some() => self.detach_web(w, cx),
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
                self.stacked = !self.stacked;
                if self.graph.is_none() && self.web.active.is_none() {
                    self.focus_document(w, cx);
                }
            }
            Cmd::Cycle(_) | Cmd::TabNumber(_) => self.select_tab(c, w, cx),
            Cmd::Menu => self.tab_menu = !self.tab_menu,
            Cmd::Split(down) => self.split_group(down, w, cx),
            Cmd::SyncScroll => self.toggle_sync_scroll(cx),
            Cmd::FindTabs => self.start_picker(picker::Mode::OpenTabs(false), w, cx),
            Cmd::RecentTabs => self.start_picker(picker::Mode::OpenTabs(true), w, cx),
            Cmd::TabHit(hit) => self.jump_open_tab(*hit, w, cx),
            Cmd::BalanceGroups => self.balance_group_command(cx),
            Cmd::RotateGroups => {
                if let Some(p) = &mut self.split {
                    p.state.down = !p.state.down;
                    cx.notify();
                }
            }
            Cmd::NextGroup => self.next_group(w, cx),
            Cmd::PreviousGroup => self.cycle_group(false, w, cx),
            Cmd::FocusGroup(direction) => self.focus_direction(direction, w, cx),
            Cmd::Spread(down) => self.split_distinct(down, w, cx),
            Cmd::SwitchGroup if self.switch_to_graph(w, cx) => {}
            Cmd::SwitchGroup => {
                if let Some(i) = self.peer_web() {
                    self.switch_group(None, w, cx);
                    if self.peer_web() != Some(i) {
                        self.select_web(i, w, cx);
                    }
                } else if let Some(path) = self.other_file_path().map(str::to_owned) {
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
                if self.split.is_none() {
                    self.focus_document(w, cx);
                }
            }
            Cmd::Pin if self.graph.is_some() => {
                if let Some(graph) = &mut self.graph {
                    graph.tab_pinned = !graph.tab_pinned;
                }
            }
            Cmd::Pin if self.web.active.is_some() => self.web_op(web::Op::Pin, w, cx),
            Cmd::Pin if self.active_file_path().is_some() => {
                if let Some(path)=self.active_file_path(){
                    let group=self.main_links[0].group.clone();
                    let enabled=!self.main_links[0].file_pins.contains(&path);
                    self.set_file_pin(&group,&path,enabled,cx);
                }
            }
            Cmd::Pin if self.selected_link(false).is_some() => {
                if let Some(link) = self.selected_link(false) {
                    link.pinned.set(!link.pinned.get());
                    cx.notify();
                }
            }
            Cmd::Pin => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.pinned = !t.pinned
                }
            }
            Cmd::Bookmark => self.mark_tab(w, cx),
            Cmd::MarkTabs => self.mark_tabs(w, cx),
            Cmd::MarkSelection => self.mark_selection(w, cx),
            Cmd::SelectTreeFiles | Cmd::CopyTreePaths | Cmd::CopyTreeLinks | Cmd::MoveTreeFiles => {
                self.tree_command(c, w, cx)
            }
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
                self.park_main_search(w, cx);
                self.mark_edit = None;
                self.bookmarks = false;
                self.left = true;
                self.tree_focus.focus(w, cx);
                self.refresh(cx);
            }
            Cmd::SearchPane => self.mode(c, w, cx),
            Cmd::Bookmarks => {
                self.bookmarks = !self.left
                    || !self.bookmarks
                    || (!self.workspace.files_enabled && !self.workspace.search_enabled);
                self.left = true;
                self.mark_edit = None;
            }
            Cmd::RevealTree => self.reveal_current(w, cx),
            Cmd::CopyUri | Cmd::CopyObsidianUri => {
                if let Some(t) = self.visible_note() {
                    self.copy_uri(&t.n.path.clone(), matches!(c, Cmd::CopyObsidianUri), cx);
                }
            }
            Cmd::CopyVaultPath | Cmd::CopyNoteLink => {
                if let Some(t) = self.visible_note() {
                    let path = t.n.path.clone();
                    self.copy_note_reference(&path, matches!(c, Cmd::CopyNoteLink), cx);
                }
            }
            Cmd::ToggleTitle | Cmd::ToggleHeader | Cmd::ToggleWidth
            | Cmd::FontLarger | Cmd::FontSmaller | Cmd::FontReset => {
                let setting = match c {
                    Cmd::FontLarger => settings::Setting::Font(1),
                    Cmd::FontSmaller => settings::Setting::Font(-1),
                    Cmd::FontReset => settings::Setting::Font(vault::Appearance::default().font as i8 - self.appearance.font as i8),
                    Cmd::ToggleTitle => settings::Setting::InlineTitle,
                    Cmd::ToggleHeader => settings::Setting::Header,
                    _ => settings::Setting::Readable,
                };
                if let Err(e) = self.change_setting(setting, w, cx) {
                    self.status = e
                }
            }
            Cmd::OpenExternal => {
                if let Some(path) = self.visible_note().map(|t| t.n.path.clone()) {
                    self.open_note_external(&path, cx);
                }
            }
            Cmd::GoToLine => self.start_line_jump(w, cx),
            Cmd::GoToHeading => self.start_index_jump(false, w, cx),
            Cmd::GoToBlock => self.start_index_jump(true, w, cx),
            Cmd::FindInNote(false) if self.board.is_some() => self.start_canvas_find(w, cx),
            Cmd::FindInNote(false) if self.active_web_reader().is_some() => self.start_web_find(w,cx),
            Cmd::FindInNote(false) if self.selected_link(false).is_some() => {
                if let Some(link) = self.selected_link(false) {
                    self.find_linked_note(link, w, cx);
                }
            }
            Cmd::FindInNote(false) if self.preview() => self.start_reader_find(w, cx),
            Cmd::FindInNote(replace) => {
                if self.enabled(&c)
                    && let Some(t) = self.visible_note()
                {
                    t.find_in_editor(replace, w, cx);
                }
            }
            Cmd::CopyPath | Cmd::Reveal => {
                if let Some(t) = self.visible_note() {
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
                let active_file = self.active_file_path();
                if self.guard_file_edit(cx)
                    && self.sync(w, cx)
                    && let Some(keep) = active_file
                        .clone()
                        .or_else(|| self.graph.as_ref().map(|_| String::new()))
                        .or_else(|| self.tabs.get(self.active).map(|t| t.n.path.clone()))
                {
                    let files = self.surviving_file_slots(&keep);
                    self.remember_others(&keep, cx);
                    self.keep_pinned_links(&keep, cx);
                    if let Some(p) = &mut self.split {
                        p.state.current.retain(|path| {
                            *path == keep
                                || self
                                    .tabs
                                    .iter()
                                    .any(|t| t.n.path == *path && t.survives_close_others(&keep))
                        });
                    }
                    for t in std::mem::take(&mut self.tabs) {
                        if t.survives_close_others(&keep)
                            || self.grid.contains(&t.n.path)
                            || self
                                .split
                                .as_ref()
                                .is_some_and(|p| p.state.other.iter().any(|v| v.path == t.n.path))
                        {
                            self.tabs.push(t);
                        } else {
                            self.retain_linked_source(t, cx);
                        }
                    }
                    self.active = self.tabs.iter().position(|t| t.n.path == keep).unwrap_or(0);
                    for id in self.graphs_to_close() {
                        self.take_graph(id);
                    }
                    self.close_group_files(active_file.as_deref(), files);
                    self.web.leave();
                    for i in (0..self.web.items.len()).rev() {
                        if self.close_group_page(i) {
                            self.web.items.remove(i);
                        }
                    }
                }
            }
            Cmd::CloseWindow => {
                if self.save_session(w, cx) {
                    w.remove_window()
                }
            }
            Cmd::Graph(local) => self.show_graph(local, w, cx),
            Cmd::LocalGraphWindow => {
                if let Err(message) = self.local_graph_window(w, cx) {
                    self.status = message.into();
                }
            }
            Cmd::ResumeGraph => self.resume_graph(w, cx),
            Cmd::GraphControl(action) => self.graph_control(action, w, cx),
            Cmd::MoveLog => self.open_undo_log(undo_log::Kind::Rename, w, cx),
            Cmd::CompositionLog => self.open_undo_log(undo_log::Kind::Composition, w, cx),
            Cmd::Rename => {
                self.move_log = None;
                self.begin_rename(w, cx)
            }
            Cmd::RenameEntry(path) => self.begin_entry(path, w, cx),
            Cmd::MoveCurrent => {
                if self.enabled(&Cmd::MoveCurrent) {
                    self.move_log = None;
                    self.begin_rename(w, cx);
                    self.browse_destination(w, cx);
                }
            }
            Cmd::BrowseDestination => self.browse_destination(w, cx),
            // Destination rows are bound to their picker input, never global commands.
            Cmd::MoveDestination(_) => return,
            Cmd::EditMove => self.edit_move(w, cx),
            Cmd::PlanMove => self.plan_move(w, cx),
            Cmd::ApplyMove(policy) => self.commit_move(policy, w, cx),
            Cmd::Compose(extract) => self.begin_composition(extract, w, cx),
            Cmd::Extension(id, command) => match self.extension_action(&id, &command) {
                Some(Cmd::VisitMark(mark)) => self.visit_mark(mark, w, cx),
                Some(action) => self.action(action, w, cx),
                None => self.status = "Команда расширения недоступна".into(),
            },
            Cmd::ReviewProposal => self.review_proposal(w, cx),
            Cmd::ImportClip => self.import_clip(w, cx),
            Cmd::Web => {
                if self.workspace.web {
                    self.start_picker(picker::Mode::Web, w, cx)
                }
            }
            Cmd::WebTab(i) => self.focus_web_tab(i, w, cx),
            Cmd::WebOp(op) => self.web_op(op, w, cx),
            Cmd::Pair => self.begin_pair(w, cx),
            Cmd::Publish => self.begin_publish(w, cx),
            Cmd::ExportNote => self.begin_note_export(w, cx),
            Cmd::RecoverRecording
            | Cmd::StartRecording
            | Cmd::StopRecording
            | Cmd::CancelRecording
            | Cmd::CopyAudioTime
            | Cmd::PausePlayback
            | Cmd::SeekPlayback(_)
            | Cmd::StopPlayback => {
                if let Err(e) = self.record_action(c, w, cx) {
                    self.status = e
                }
            }
            Cmd::Slides => self.start_slides(w, cx),
            Cmd::UndoComposition => self.undo_from_log(undo_log::Kind::Composition, w, cx),
            Cmd::UndoMove => self.undo_from_log(undo_log::Kind::Rename, w, cx),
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
                    self.deleting = Some((t.n.path.clone(), t.n.rev.clone(), Arc::new(())));
                }
            }
            Cmd::ConfirmDelete => {
                if let Some((path, rev, _)) = self.deleting.take()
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
                                self.remove_active(None, w, cx);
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
            Cmd::Drafts => {
                self.trash = None;
                self.clear_history();
                self.right = true;
                self.drafts = Some(recovery_panel::List::load(
                    self.drafts.take(),
                    self.v.clone(),
                    w,
                    cx,
                ));
            }
            Cmd::Trash => {
                self.drafts = None;
                self.clear_history();
                self.right = true;
                self.trash = Some(recovery_panel::List::load(
                    self.trash.take(),
                    self.v.clone(),
                    w,
                    cx,
                ));
            }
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
                Some(vault::LocalMedia::Video) => self.open_video(p, Default::default(), w, cx),
                Some(vault::LocalMedia::Audio) => {
                    if let Err(e) = self.play_audio(Ok(p), Default::default(), None, w, cx) {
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
                matches!(&prepared, Some(PreparedOpen::NewTab(_))),
                match prepared {
                    Some(PreparedOpen::Note(n) | PreparedOpen::NewTab(n)) => Some(n),
                    _ => None,
                },
                w,
                cx,
            ),
            Cmd::PrepareDaily(date, expected) => {
                if let Err(message) = self.prepare_property_daily(&date, &expected, w, cx) {
                    self.status = message;
                }
            }
            Cmd::PrepareMissingNote(from, target, expected) => {
                if self.v.file_target(&from, &target).is_none()
                    && self.v.missing_note_path(&from, &target).as_ref() == Some(&expected)
                {
                    self.suggest_linked_note(expected, w, cx);
                } else {
                    self.status = self.appearance.language.text(
                        "Путь изменился или занят. Обновите список свойств",
                        "Path changed or unavailable. Refresh properties",
                    ).into();
                }
            }
            Cmd::Link(_, l) | Cmd::LinkBeside(_, l) | Cmd::WindowLink(_, l)
                if vault::launch::is_uri(&l) =>
            {
                self.launch(vault::launch::Request::uri(&l), w, cx)
            }
            Cmd::Link(_, l) | Cmd::LinkBeside(_, l) | Cmd::WindowLink(_, l)
                if vault::web::address(&l).is_ok() =>
            {
                self.open_web(&l, w, cx)
            }
            Cmd::Link(from, l) | Cmd::LinkBeside(from, l) | Cmd::WindowLink(from, l) => {
                if let Some(target) = self.v.file_target(&from, &l) {
                    use vault::FileTarget;
                    match target {
                        Ok(FileTarget::Pdf(t)) => self.follow_pdf(t, detached, w, cx),
                        Ok(FileTarget::Video(path, time)) => self.open_video(path, time, w, cx),
                        Ok(FileTarget::Audio(path, time)) => {
                            if let Err(e) = self.play_audio(Ok(path), time, None, w, cx) {
                                self.status = e;
                            }
                        }
                        Ok(FileTarget::Base(path)) => self.show_base_link(path, &l, w, cx),
                        Ok(FileTarget::Canvas(path)) => self.show_board(path, w, cx),
                        Ok(FileTarget::Image(path)) => self.show_picture(Some(path), w, cx),
                        Err(e) => self.status = e,
                    }
                    cx.notify();
                    return;
                }
                let paths = self.v.link_targets(&from, &l);
                match paths.as_slice() {
                    [] => {
                        if let Some(path) = self.v.missing_note_path(&from, &l) {
                            self.suggest_linked_note(path, w, cx);
                        } else {
                            self.status = "Ссылка не найдена".into()
                        }
                    }
                    [path] if detached => self.action(Cmd::FollowWindow(path.clone(), l), w, cx),
                    [path] if beside => self.action(Cmd::FollowBeside(path.clone(), l), w, cx),
                    [path] => self.action(Cmd::Follow(path.clone(), l), w, cx),
                    _ => self.start_picker(
                        picker::Mode::Links {
                            from,
                            paths,
                            link: l,
                            detached,
                            beside,
                        },
                        w,
                        cx,
                    ),
                }
            }
            Cmd::FollowWindow(path, link) => self.open_window_link(path, Some(link), w, cx),
            Cmd::FollowBeside(p, l) => match self.new_note_tab(p.clone(), w, cx) {
                Err(message) => self.status = message,
                Ok(())
                    if l.split('|').next().is_some_and(|s| s.contains('#'))
                        && (self.at_note(&p)
                            || self
                                .selected_link(false)
                                .is_some_and(|link| link.path(self) == p)) =>
                {
                    self.follow_note_position(p, l, false, w, cx);
                }
                Ok(()) => {}
            },
            Cmd::FollowSplit(path, link) => {
                if let Err(message) = self.note_to_right(&path, w, cx) {
                    self.status = message;
                } else if !link.is_empty()
                    && !self.follow_linked_fragment(&path, &link, false, w, cx)
                {
                    self.status = self.appearance.language.text(
                        "Не удалось перейти к фрагменту в новой группе",
                        "Could not navigate to the fragment in the new group",
                    ).into();
                }
            }
            Cmd::OpenFragment(path, part) => self.open_local_fragment(path, part, w, cx),
            Cmd::Follow(p, l) => self.follow_note(p, l, w, cx),
            Cmd::FoldAll(_) | Cmd::ToggleFold | Cmd::FoldCursor(_) | Cmd::FoldLevel(_) => self.fold_document(c, w, cx),
            Cmd::Read if self.selected_link(false).is_some() => {
                self.edit_main_link(PaneTarget::Active, w, cx)
            }
            Cmd::RefreshReading => self.refresh_reading(PaneTarget::Active, cx),
            Cmd::Read => {
                use reading::find::Transfer;
                if self.reader_find.as_ref().is_some_and(|f|f.composing(cx)){return;}
                if self.sync(w, cx) {
                    let mut entering = None;
                    if self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.main_position.is_some() && t.popout.is_some())
                    {
                        if let Err(message) = self.resume_linked_in_main(cx) {
                            self.status = message;
                            cx.notify();
                            return;
                        }
                    } else if let Some(t) = self.tabs.get_mut(self.active) {
                        t.outline.clear_restore();
                        if t.popout.is_some() {
                            t.clear_popout();
                            t.reading = false;
                        } else {
                            t.reading = !t.reading;
                            let editor=t.e.clone();
                            if t.reading {
                                let scroll=t.reading_scroll.clone();
                                self.enter_reading_search(&editor,scroll,self.view_focus.clone(),self.appearance.language,w,cx);
                                entering = Some(editor);
                            } else {
                                self.selection_to_editor(PaneTarget::Active, &editor, cx);
                                self.leave_reading_search(&editor,cx);
                            }
                        }
                    }
                    self.focus_document(w, cx);
                    self.reload_active_reader(cx);
                    if let Some(editor) = entering {
                        self.selection_to_reader(PaneTarget::Active, &editor, cx);
                    }
                }
            }
            Cmd::ToggleTask(task) => {
                self.change_task(task, None, w, cx);
            }
            Cmd::TaskHistory(redo) => {
                if let Some(task) = self
                    .tabs
                    .get(self.active)
                    .and_then(|t| self.task_trail.next(t.e.entity_id(), redo))
                    .cloned()
                {
                    self.change_task(task, Some(redo), w, cx);
                } else {
                    self.restore_section(redo, w, cx);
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
                } else if let Some(g) = &self.graph {
                    self.close_graph_tab(g.query.entity_id(), w, cx);
                } else if !self.tabs.is_empty() && self.sync(w, cx) {
                    self.close_group_tab(w, cx);
                }
            }
            Cmd::KeepBoth => self.keep_both(w, cx),
            Cmd::Review(_) => unreachable!(),
            Cmd::Backlinks | Cmd::Unlinked => {
                let plain = matches!(c, Cmd::Unlinked);
                if self.sidebar.plain != plain {
                    self.park_backlinks(cx);
                }
                self.sidebar.plain = plain;
                self.toggle_backlinks(w, cx);
            }
            Cmd::LinkPage(page) => self.outgoing_page(page, cx),
            Cmd::Suggest(op) => self.suggest(op, w, cx),
            Cmd::LinkDetails(i, offset) => self.link_details(i, offset, cx),
            Cmd::LinkSource(path, hit) => {
                if let Some(t) = self.link_tab().filter(|t| t.n.path == path)
                    && let Some(editor) = self.linked_editor(t.e.entity_id())
                {
                    if let Some(range) = hit.selection_in(&editor.read(cx).value()) {
                        self.reveal_link_range(t.e.entity_id(), range, w, cx);
                    } else {
                        self.status = "Текст изменился · обновите список ссылок".into();
                    }
                } else {
                    self.open_hit(path, (*hit).clone(), w, cx);
                }
            }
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
                    let Some(note) = self.visible_note().map(|t| t.e.entity_id()) else {
                        return;
                    };
                    self.show_linked(note, w, cx);
                    if let Some(window) = self
                        .linked_backlinks
                        .last()
                        .and_then(|l| self.linked_window(l))
                        && let Some(h) = self.popouts.iter().find(|h| h.window_id() == window)
                    {
                        let _ = h.update(cx, |_, other, _| other.activate_window());
                    }
                }
            }
            Cmd::WindowLinked(id, anchor) => {
                if let Some(h) = self
                    .tabs
                    .iter()
                    .find(|t| t.e.entity_id() == anchor)
                    .and_then(|t| t.popout)
                {
                    self.show_linked(id, w, cx);
                    if let Some(l) = self.linked_backlinks.last_mut().filter(|l| l.note == id) {
                        l.slot = None;
                        l.anchor = Some(anchor);
                        let _ = h.update(cx, |_, other, _| other.activate_window());
                    }
                }
            }
            Cmd::DockLinked(id, slot) => {
                if slot.is_none_or(|s| s < self.linked_slot_count())
                    && let Some(i) = self.linked_backlinks.iter().position(|l| l.note == id)
                {
                    let mut tab = self.linked_backlinks.remove(i);
                    tab.slot = slot;
                    tab.anchor = None;
                    self.linked_backlinks.push(tab);
                    cx.notify();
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
                if self.history.is_some() && !self.sidebar.secondary_history {
                    self.dismiss_history();
                } else {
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
            Cmd::HistoryArchive(path) => {
                if self.history_matches(&path) && self.history_archive(path, w, cx).is_err() {
                    self.status = self.appearance.language.text("Завершите действие в настройках", "Finish the current settings operation").into();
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
                self.sidebar.history_base = None;
                self.sidebar.history_stamp = Arc::new(());
                self.sidebar.history_scroll = Default::default();
            }
            Cmd::ApplyExpiry(plan) => self.apply_expiry(plan, cx),
            Cmd::Inspect(snapshot) => self.inspect_snapshot(snapshot, None, false, w, cx),
            Cmd::CycleLeft(forward) => self.cycle_left(forward, w, cx),
            Cmd::CycleRight(forward) => self.cycle_right(forward, w, cx),
            Cmd::ToggleLeft => self.left = !self.left,
            Cmd::ToggleRight => {
                self.right = !self.right;
                if !self.right
                    && (self.drafts.as_ref().is_some_and(|l| l.focused(w, cx))
                        || self.trash.as_ref().is_some_and(|l| l.focused(w, cx)))
                {
                    self.focus_document(w, cx);
                }
            }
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
                self.keep_manual_tree_position();
                self.selection.revealed_folder = None;
                if !self.collapsed.remove(&p) {
                    self.collapsed.insert(p);
                }
                self.refresh(cx)
            }
            Cmd::Folder | Cmd::RecentVault(_) => {
                let recent = if let Cmd::RecentVault(path) = c {
                    Some(path)
                } else {
                    None
                };
                self.switch_vault(recent, w, cx);
            }
        }
        cx.notify()
    }
    fn enter_vault(&mut self, v: Vault, w: &mut Window, cx: &mut Context<Self>) {
        self.parked_query = None;
        self.search_open = false;
        self.proposal = None;
        self.clip = None;
        self.sync_scroll = Default::default();
        self.workspace = v.workspace().unwrap_or_default();
        self.rename = None;
        self.mark_edit = None;
        self.bookmarks = false;
        self.preferences_pending = false;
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
        self.vault_session = Arc::new(());
        self.composition_write = None;
        self.rename_write = None;
        self.undo_write = None;
        self.v = v.into();
        self.tags = None;
        self.outline_panel = None;
        self.graph = None;
        self.graph_tab = None;
        self.extra_graphs.clear();
        self.graph_slot = 0;
        self.bases.clear();
        self.base = None;
        self.boards.clear();
        self.canvas_cache = Default::default();
        self.file_slots.clear();
        self.web = Default::default();
        self.board = None;
        self.tabs.clear();
        self.sweep = Default::default();
        self.linked_backlinks.clear();
        self.window_mentions.clear();
        self.window_rows.clear();
        self.main_links = Default::default();
        self.linked_sources.clear();
        self.window_slides.clear();
        self.window_blanks.clear();
        self.clear_file_windows(cx);
        self.window_blocks.clear();
        self.popouts.clear();
        self.graph_editor = Default::default();
        self.window_epoch = Arc::new(());
        self.property_steps = Default::default();
        self.mark_transfer = None;
        self.mark_cache = Default::default();
        self.mark_scroll = Default::default();
        self.window_openings = Default::default();
        self.closed.clear();
        self.closed_epoch += 1;
        self.empty_tabs.clear();
        self.empty_slots = Default::default();
        self.tab_visits = Default::default();
        self.recent_documents.clear();
        self.quick_index = Default::default();
        self.quick_alias_epoch = Arc::default();
        self.split = None;
        self.grid = Default::default();
        self.drafts = None;
        self.trash = None;
        self.backlinks = None;
        self.collapsed.clear();
        self.tree_scroll = Default::default();
        self.tree_cursor = None;
        self.followed_file = None;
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
        self.search_history_epoch = Arc::new(());
        self.search_panel = Default::default();
        self.wiki = Default::default();
        self.cancel_search
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.status = "Выберите заметку".into();
        self.move_log = None;
        self.page.clear();
        self.embeds = Default::default();
        self.live_task_origin = None;
        self.task_trail = Default::default();
        self.startup(w, cx)
    }
    fn close_active(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let visual =
            self.remember_note(self.tabs[self.active].capture_main(cx), self.active, false);
        self.remove_active(Some(visual), w, cx)
    }
    fn remove_active(&mut self, closed_at: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        self.forget_note_rank(self.active);
        self.split = None;
        self.empty_slots.close_note(self.active);
        let tab = self.tabs.remove(self.active);
        if closed_at.is_some() {
            self.retain_linked_source(tab, cx);
        }
        self.empty_slots.retain_notes(self.tabs.len());
        self.history = None;
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        if closed_at.is_some_and(|pos| self.select_neighbor(pos, w, cx)) {
            return;
        }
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
            let desk = cx.weak_entity();
            let folder = p.to_owned();
            let mark = vault::Bookmark::Folder(p.to_owned());
            return div()
                .h(px(30.))
                .id(("folder-actions", i))
                .when(self.selection.revealed_folder.as_deref() == Some(p), |d| {
                    d.rounded_md().bg(self.panel_active())
                })
                .child(self.tree_btn(100 + i, name.to_owned(), Cmd::Collapse(p.to_owned()), cx))
                .context_menu(move |menu, _, cx| {
                    if desk.upgrade().is_some_and(|d| {
                        let selected = &d.read(cx).selection.files;
                        selected.len() > 1 && selected.contains(&folder)
                    }) {
                        return tree_menu::file_items(menu, &desk, &folder, cx);
                    }
                    let menu = tree_menu::folder_items(menu, &desk, &folder, cx);
                    let menu = rename::menu_item(menu, &desk, &folder, cx);
                    bookmarks::menu_item(menu, &desk, Cmd::ToggleMark(mark.clone()), cx)
                })
                .into_any_element();
        }
        if !self.v.contains_note(p) {
            let name = p.rsplit('/').next().unwrap();
            let (stem, _) = name.rsplit_once('.').unwrap_or((name, ""));
            let desk = cx.weak_entity();
            let file = p.to_owned();
            return div()
                .h(px(30.))
                .id(("attachment-actions", i))
                .rounded_md()
                .when(
                    self.selection.files.is_empty() && self.active_tree_path() == Some(p),
                    |d| d.bg(self.panel_active()),
                )
                .child(self.tree_btn(100 + i, stem.to_owned(), Cmd::Open(p.to_owned()), cx))
                .context_menu(move |menu, w, cx| {
                    let menu=popout::transfer_menu(menu,&desk,&file,None,w,cx);
                    tree_menu::file_items(menu, &desk, &file, cx)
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
                |d| d.bg(self.panel_active()),
            )
            .child(self.tree_btn(
                100 + i,
                name[..name.len() - 3].to_owned(),
                Cmd::Open(p.to_owned()),
                cx,
            ))
            .context_menu(move |menu, w, cx| {
                let menu=popout::transfer_menu(menu,&desk,&target,None,w,cx);
                tree_menu::file_items(menu, &desk, &target, cx)
            })
            .into_any_element()
    }
    fn tree_btn(&self, id: usize, label: String, c: Cmd, cx: &Context<Self>) -> impl IntoElement {
        self.button(id, label, c, true, None, cx)
    }
    fn btn(&self, id: usize, label: String, c: Cmd, cx: &Context<Self>) -> impl IntoElement {
        self.button(id, label, c, false, None, cx)
    }
    fn button(
        &self,
        id: usize,
        label: String,
        c: Cmd,
        tree: bool,
        guard: Option<sidebar::Guard>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let hover = self.chrome_hover();
        let tree_path = match &c {
            Cmd::Open(path) | Cmd::Collapse(path) if tree => Some(path.as_str()),
            _ => None,
        };
        let depth = tree_path.map_or(0, |p| p.trim_end_matches('/').matches('/').count().min(6));
        let extension = tree_path
            .filter(|p| !p.ends_with('/') && !self.v.contains_note(p))
            .and_then(|p| p.rsplit('/').next()?.rsplit_once('.'))
            .map(|(_, ext)| ext.to_ascii_uppercase())
            .filter(|ext| !ext.is_empty());
        let menu_note = if self.tab_menu
            && matches!(c, Cmd::OpenExternal | Cmd::FindInNote(_) | Cmd::AddProperty)
        {
            self.visible_note()
                .map(|t| (t.e.entity_id(), t.n.path.clone()))
        } else {
            None
        };
        let web_key = match &c {
            Cmd::WebTab(i) => self.web.key(*i).map(|key| (key, None)),
            Cmd::WebOp(_) | Cmd::Popout => self
                .web
                .active
                .and_then(|i| Some((self.web.key(i)?, self.web.items[i].host))),
            _ => None,
        };
        let review_token = if matches!(c, Cmd::Review(_) | Cmd::KeepBoth) {
            self.review.as_ref().map(|r| Arc::downgrade(&r.request))
        } else {
            None
        };
        let target = if self.workspace.page_preview {
            match &c {
                Cmd::Open(p) | Cmd::GroupTab(p) if self.previewable_file(p) => {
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
            Cmd::LinkSource(..) => Some(label.clone()),
            Cmd::ToWindow(_) => Some(label.clone()),
            Cmd::CloseOtherTab => Some(self.appearance.language.text("Закрыть вкладку в соседней группе", "Close tab in adjacent group").into()),
            Cmd::OtherRead => Some(self.appearance.language.text("Сменить режим соседней группы", "Change mode in adjacent group").into()),
            _ => hotkeys::Command::lookup(&c).map(|cmd| cmd.label(&self.workspace, self.appearance.language)),
        };
        let tree_file = tree && matches!(c, Cmd::Open(_));
        let chosen = (tree
            && matches!(&c,Cmd::Open(p)|Cmd::Collapse(p) if self.tree_cursor.as_ref()==Some(p)))
            || matches!(&c,Cmd::Open(p)|Cmd::Collapse(p) if tree && self.selection.files.contains(p));
        let drag = match &c {
            Cmd::Open(p) | Cmd::Collapse(p)
                if tree
                    && self.term.is_empty()
                    && ((!self.special_view()
                        && (self.v.contains_note(p) || self.v.movable_entry(p)))
                        || (tree_file
                            && self.board.is_some()
                            && self.workspace.canvas
                            && (self.v.contains_note(p)
                                || self.v.movable_entry(p)
                                || self.v.is_base(p)
                                || self.v.is_board(p)))) =>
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
                d.relative()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .py_0()
                    .pr_2()
                    .pl(px(8. + 14. * depth as f32))
                    .children((0..depth).map(|level| {
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(12. + 14. * level as f32))
                            .w(px(1.))
                            .bg(self.chrome_line())
                    }))
            })
            .rounded_md()
            .cursor_pointer()
            .flex_none()
            .whitespace_nowrap()
            .overflow_hidden()
            .when(!chosen, |d| d.hover(move |s| s.bg(hover)))
            .when_some(tip.filter(|_| target.is_none()), |d, text| {
                d.tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                })
            })
            .when_some(target, |d, t| {
                d.on_mouse_move(cx.listener(move |s, e, _, cx| s.hover_target(t.clone(), e, cx)))
            })
            .when(tree, |d| match &c {
                Cmd::Collapse(path) => {
                    let icon = if self.collapsed.contains(path) {
                        Icon::ChevronRight
                    } else {
                        Icon::ChevronDown
                    };
                    d.child(div().flex_none().w(px(16.)).child(self.glyph(icon, 13.)))
                }
                _ => d,
            })
            .child(
                div()
                    .when(tree, |d| d.flex_1().min_w_0())
                    .truncate()
                    .child(label),
            )
            .when_some(extension, |d, ext| {
                d.child(
                    div()
                        .flex_none()
                        .ml_1()
                        .max_w(px(60.))
                        .truncate()
                        .text_size(px(10.))
                        .text_color(self.muted_text())
                        .child(ext),
                )
            })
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
                if let Some((editor, path)) = &menu_note
                    && (!s.tab_menu
                        || !s
                            .visible_note()
                            .is_some_and(|t| t.e.entity_id() == *editor && t.n.path == *path))
                {
                    return;
                }
                if let Some((key, host)) = &web_key {
                    let Some(page) = s.web.locate(key) else {
                        return;
                    };
                    if matches!(c, Cmd::WebTab(_)) {
                        s.action(Cmd::WebTab(page), w, cx);
                        return;
                    }
                    if s.web.active != Some(page) || s.web.items[page].host != *host {
                        return;
                    }
                }
                if let Some(token) = &review_token
                    && !s
                        .review
                        .as_ref()
                        .is_some_and(|r| token.ptr_eq(&Arc::downgrade(&r.request)))
                {
                    return;
                }
                if let Some(guard) = &guard {
                    s.outgoing_click(guard, c.clone(), e.modifiers(), w, cx);
                    return;
                }
                if tree
                    && s.term.is_empty()
                    && let Cmd::Open(path) | Cmd::Collapse(path) = &c
                {
                    s.tree_cursor = Some(path.clone());
                    s.tree_focus.focus(w, cx);
                }
                if tree
                    && let Cmd::Open(path) | Cmd::Collapse(path) = &c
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
        let lang = appearance.language;
        cx.observe_window_activation(w, |s, w, cx| {
            if w.is_window_active() {
                s.graph_editor.set(None);
            }
            cx.notify();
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
            graph_host: None,
            graph_editor: Default::default(),
            graph_windows: Default::default(),
            graph_opening: None,
            graph_pending: Default::default(),
            media_out: Default::default(),
            file_openings: Default::default(),
            autosave: Default::default(),
            pending_save: None,
            sweep: Default::default(),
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
            navigation_percent: 50,
            view_focus: cx.focus_handle(),
            tree_focus: cx.focus_handle(),
            tree_cursor: None,
            followed_file: None,
            appearance,
            font_wheel: Default::default(),
            workspace,
            settings_owner: w.window_handle(),
            preferences_window: None,
            preferences_pending: false,
            update_panel: cx.new(|_| settings::updates::Panel::default()),
            tab_menu: false,
            stacked: false,
            labels: Default::default(),
            strips: Default::default(),
            split: None,
            sync_scroll: Default::default(),
            grid: Default::default(),
            bookmarks: false,
            mark_cache: Default::default(),
            mark_transfer: None,
            mark_scroll: Default::default(),
            mark_edit: None,
            review: None,
            graph: None,
            graph_tab: None,
            extra_graphs: Vec::new(),
            graph_slot: 0,
            move_log: None,
            log_scan: Arc::default(),
            daily_pending: false,
            rename: None,
            move_progress: None,
            composition_write: None,
            rename_write: None,
            undo_write: None,
            v,
            paths: Default::default(),
            tree_cache: None,
            selection: Default::default(),
            tree_scroll: Default::default(),
            tree_motion: Default::default(),
            active: 0,
            tabs: vec![],
            closed: vec![],
            closed_epoch: 0,
            tab_visits: Default::default(),
            recent_documents: vec![],
            quick_index: Default::default(),
            quick_alias_epoch: Arc::default(),
            term: String::new(),
            empty_tabs: vec![],
            popouts: Vec::new(),
            window_blocks: Default::default(),
            window_epoch: Arc::new(()),
            window_openings: Default::default(),
            spelling_generation: Default::default(),
            vault_session: Arc::new(()),
            pending_recoveries: Vec::new(),
            recovery_receipt: None,
            window_rows: Default::default(),
            main_links: Default::default(),
            linked_sources: Default::default(),
            window_slides: Default::default(),
            window_blanks: Default::default(),
            file_slots: vec![],
            empty_slots: Default::default(),
            parked_query: None,
            search_open: false,
            offset: 0,

            page: vec![],
            reader_find: None,
            reader_selection: Default::default(),
            embeds: Default::default(),
            pictures: Default::default(),
            figures: Default::default(),
            bases: vec![],
            base: None,
            property_steps: Default::default(),
            boards: Vec::new(),
            board: None,
            canvas_cache: Default::default(),
            audio: Default::default(),
            publish: None,
            proposal: None,
            clip: None,
            pairing: None,
            web: Default::default(),
            slides: None,
            pdf: Default::default(),
            zoom: None,
            live_task_origin: None,
            history_press: Default::default(),
            task_trail: Default::default(),
            results: None,
            partial_results: None,
            search_index: Default::default(),
            window_search_epoch: Arc::new(()),
            search_history_epoch: Arc::new(()),
            search_panel: Default::default(),
            case_sensitive: false,
            cancel_search: Arc::default(),
            sidebar: Default::default(),
            backlinks: None,
            linked_backlinks: Vec::new(),
            window_mentions: Default::default(),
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
            q: cx.new(|cx| InputState::new(w, cx).placeholder(lang.text("Поиск по заметкам", "Search notes"))),
        }
    }
}
impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for pane in self.split.iter_mut().chain(self.grid.branches.iter_mut().map(|(_,p)|p)) {
            if pane.selection.dragging() {
                let current=w.is_window_active() && pane.state.reading && pane.selection_focus.is_focused(w);
                pane.selection.keep_drag(current.then_some(&pane.embeds.sources));
            }
        }
        if self.reader_selection.dragging() {
            let current=w.is_window_active() && self.view_focus.is_focused(w) && self.preview()
                && !self.special_view() && self.graph.is_none();
            self.reader_selection.keep_drag(current.then_some(&self.embeds.sources));
        }
        self.sync_property_completion(cx);
        let lang = self.appearance.language;
        self.update_web_visibility();
        #[cfg(windows)]
        self.sync_web_shortcuts(w, cx);
        #[cfg(all(windows, test))]
        crate::smoke::synthetic_input::isolate(w);
        #[cfg(all(windows, test))]
        smoke::hit_latency::stage(3);
        if self.graph_host.is_some() {
            return self.graph_window_view(w, cx).into_any_element();
        }
        if self.file_host.is_some() {
            return self.file_window_view(w, cx).into_any_element();
        }
        self.sync_quick_picker(cx);
        self.sync_main_links(w, cx);
        if self.reader_find.as_ref().is_some_and(|f| {
            !self.preview()
                || self.special_view()
                || self
                    .visible_note()
                    .is_none_or(|t| t.e.entity_id() != f.owner)
        }) {
            self.reader_find = None;
        }
        if w.is_window_active() && self.picker.is_none() {
            self.remember_main_tab();
        }
        self.update_linked_status(cx);
        self.sync_history_owner(cx);
        self.sync_footnotes(w, cx);
        self.sync_properties(w, cx);
        self.sync_mirror(w, cx);
        self.validate_inline_video(cx);
        self.validate_hover(cx);
        self.images(false, cx);
        self.sync_figures(cx);

        self.sync_wiki(w, cx);
        self.update_outgoing(w, cx);
        self.sync_document_links(w, cx);
        self.sync_companion_links(w, cx);
        self.watch_backlinks(cx);
        self.start_queries(PaneTarget::Active, cx);
        self.start_queries(PaneTarget::Secondary, cx);
        for i in 0..self.grid.branches.len() {
            self.start_queries(
                PaneTarget::Branch(self.grid.branches[i].1.mirror.entity_id()),
                cx,
            );
        }
        syntax::request_readers(self,cx);
        self.sync_live_media(cx);
        self.sync_pdf_editors(w.window_handle(), cx);
        self.pdf_pages(false, cx);
        self.sync_tag_views(cx);
        self.sync_tag_filter(None, w, cx);
        let widths = self.panel_widths(w);
        let swapped = self.workspace.swapped_sidebars;
        if self.appearance.status
            && self.workspace.words
            && self.graph.is_none()
            && !self.special_view()
            && let Some(t) = self.tabs.get_mut(self.active)
        {
            t.update_counts(t.reading || t.popout.is_some(), cx);
        }
        let panel = self.panel();
        self.sync_outline(w, cx);
        let lilac = self.accent();
        let selected = self.chrome_line();
        let scroll = self.tree_scroll.0.borrow().base_handle.clone();
        let motion = self.tree_motion.clone();
        if !self.tree_focus.is_focused(w) {
            self.tree_cursor = None;
        }
        let search_visible = self.main_search_visible(w, cx);
        let mut left = div()
            .id("files")
            .when(
                self.workspace.files_enabled && !search_visible && !self.bookmarks,
                |d| d.track_focus(&self.tree_focus).tab_index(0),
            )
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
            .flex()
            .flex_col()
            .overflow_hidden()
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
                            .child(format!("{} · {}", lang.text("Выбрано", "Selected"), self.selection.files.len())),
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
                lang.text("← Назад", "← Previous").into(),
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
            left = left.child(self.btn(5, lang.text("Далее →", "Next →").into(), Cmd::Page(self.offset + 200), cx))
        }
        if !self.workspace.files_enabled && !self.workspace.search_enabled && !self.bookmarks {
            left = left
                .child(
                    div()
                        .p_2()
                        .child(lang.text("Включите файлы, поиск или закладки в настройках", "Enable files, search or bookmarks in settings")),
                )
                .child(self.btn(80065, lang.text("Настройки", "Settings").into(), Cmd::Settings, cx));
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
            .when(
                self.workspace.files_enabled && !search_visible && !self.bookmarks,
                |d| d.child(self.tree_controls(cx)),
            )
            .child(left)
            .child(
                div()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(selected)
                    .child(div().min_w_0().flex_1().overflow_hidden().child(self.btn(
                        1,
                        self.v.name().unwrap_or_else(|| lang.text("Открыть папку", "Open folder").into()),
                        Cmd::Folder,
                        cx,
                    )))
                    .child(self.vault_menu(cx))
                    .child(self.tool(39, Icon::Settings, Cmd::Settings, cx)),
            );
        let (editor_width, linked_width) = self.editor_widths(w, widths.map(f32::from));
        self.prepare_stack(editor_width, w.is_window_active(), cx);
        let mut nav = self.tab_strip(false, None, cx);
        nav = self.empty_strip(nav, false, cx);
        let nav = self.graph_strip(nav, self.is_stack(false), &self.main_links[0].group, cx);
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
                    if self.web.active.is_some()
                        || self.empty_index().is_some()
                        || self.active_file_path().is_some()
                    {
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
            .bg(rgba(self.labels.palette.strip))
            .px_1()
            .when(self.split.is_some(), |d| {
                d.border_b_1().border_color(selected)
            })
            .child(self.tool(11, Icon::Left, if swapped { Cmd::ToggleRight } else { Cmd::ToggleLeft }, cx))
            .when(!show_header && self.split.is_none(), nav_tools)
            .map(|d| self.stack_edge(d, 0, false, cx))
            .child(nav)
            .map(|d| self.stack_edge(d, 0, true, cx))
            .when(
                self.web.active.is_some()
                    || self
                        .active_file_path()
                        .is_some_and(|p| !self.shared_file(&p) && self.grid.file(&p).is_none()),
                |d| d.child(self.tool(187000, Icon::Detach, Cmd::Popout, cx)),
            )
            .when(
                !note_view && self.graph.is_none()
                    && self.active_file_path().is_some_and(|path| self.files_out.contains_key(&path)),
                |d| d.child(self.tool(14, Icon::Close, Cmd::Close, cx)),
            )
            .when(!show_header, actions)
            .child(self.tool(6, Icon::Add, Cmd::NewTab, cx))
            .child(self.tool(187001, Icon::TabList, Cmd::FindTabs, cx))
            .child(self.closed_menu_button(cx))
            .child(self.tool(16, Icon::Right, if swapped { Cmd::ToggleLeft } else { Cmd::ToggleRight }, cx));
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
            let font = crate::fonts::note(self.appearance.mono);
            let size = px(self.appearance.font as f32);
            if show_header {
                area =
                    area.child(self.note_header(PaneTarget::Active, &t.n.path, self.preview(), cx));
            }
            if note_view && self.workspace.show_title() {
                let path = note_path::NotePath::group(self, PaneTarget::Active, &t.n.path, cx);
                area = area.child(path.title(self, Some(cx)));
            }
            let body = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(font)
                .text_size(size)
                .when(self.appearance.font_wheel, |d| d.relative().child(font_wheel::capture(cx.weak_entity(), None)))
                .when(self.workspace.readable, |s| {
                    s.max_w(px(self.workspace.readable_width() as f32))
                });
            area = area.child(if self.preview() {
                body.id("reader-body")
                    .child(self.reading_view(PaneTarget::Active, cx))
            } else {
                let id = t.e.entity_id();
                self.card_events(body.id(("live-editor", id)), id, cx)
                    .on_action(cx.listener(move |s, action: &editor_menu::Run, w, cx| {
                        if s.tabs.get(s.active).is_some_and(|t| t.e.entity_id() == id && t.popout.is_none())
                            && !s.preview() && !s.special_view() && s.graph.is_none() && !s.mcp_dialog_open()
                        {
                            if let Err(message) = s.run_editor_menu(id, action, w, cx) {
                                s.status = message;
                                cx.notify();
                            }
                        }
                    }))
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
                            .context_menu(editor_menu::builder(cx.weak_entity(), id))
                            .size_full()
                            .appearance(false)
                            .bordered(false)
                            .font_family(font)
                            .text_size(size)
                            .aria_label(lang.text("Текст заметки", "Note text")),
                    )
                    .map(|body| drop_text::target(body, t.e.clone(), cx.weak_entity(), self.accent()))
                    .when(self.workspace.live, |body| {
                        body.relative().child(live::grips::layer(id, cx)).when(
                            self.workspace.live_property_display() == vault::PropertyDisplay::Visible && t.live.1.property_rows.get() > 0,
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
                .child(self.btn(187002, lang.text("Перейти в отдельное окно ↗", "Focus separate window ↗").into(), Cmd::Popout, cx));
        }
        let docked = self.inspector_docked();
        let mut right = self.sidebar_view(if docked { widths[0] } else { widths[1] }, None, cx);
        if let Some(rows) = &self.drafts {
            right = rows.view(self, widths[1], cx);
        }
        if let Some(rows) = &self.trash {
            right = rows.view(self, widths[1], cx);
        }
        let mut inspector = Some(right);
        let companion = self.companion_kind();
        let split_navigation = docked || companion.is_some();
        let mut navigation = div().flex().flex_col().flex_none().w(widths[0]).h_full().bg(panel)
            .child(div().min_h_0().overflow_hidden()
                .when(!split_navigation, |top| top.flex_1())
                .when(split_navigation, |top| top.flex_none().h(relative(f32::from(self.navigation_percent) / 100.)))
                .child(left));
        if split_navigation {
            let lower = div().flex_1().min_h_0().overflow_hidden();
            let lower = if companion.is_some() {
                lower.child(self.sidebar_view(widths[0], companion, cx))
            } else {
                lower.children(inspector.take())
            };
            navigation = self.navigation_divider(navigation, None, cx).child(lower);
        } else if self.split_inspector() && self.right_tabs().iter().any(|(key, (tab, _, _))|
            self.workspace.navigation_inspectors.contains(*key) && self.enabled(&sidebar::command(*tab))) {
            navigation = navigation.child(self.inspector_header(true, cx));
        }
        let area = self.stack_area(false, area, cx);
        let center = div().flex().flex_1().min_w_0().min_h_0();
        let with_right = |d: Div| {
            d.children(self.linked_view(None, linked_width, cx))
        };
        let center = self.observe_scrolling(center, cx);
        let center = if self.split.is_some() {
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
            .font_family(crate::fonts::ui())
            .text_sm()
            .text_color(self.normal_text())
            .bg(self.tab_surface())
            .track_focus(&self.view_focus)
            .on_modifiers_changed(cx.listener(Self::hover_modifiers))
            .on_scroll(cx.listener(|s, _, w, cx| {
                if !s
                    .hover
                    .as_ref()
                    .is_some_and(|h| h.in_window(None) && (h.pinned || h.over_card(w.mouse_position())))
                {
                    s.dismiss_hover(cx);
                }
            }))
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if s.hover
                    .as_ref()
                    .is_some_and(|h| !h.in_window(None) || !h.keep_at(e.position))
                {
                    s.dismiss_hover(cx)
                }
                if let Some((i, start, width)) = s.resize {
                    if e.dragging() {
                        let dx = f32::from(e.position.x - start);
                        s.widths[i] = (width as f32 + if (i == 0) != swapped { dx } else { -dx })
                            .round()
                            .clamp(160., 600.) as u16;
                        cx.notify()
                    } else {
                        s.resize = None
                    }
                }
            }))
            .capture_any_mouse_down(cx.listener(|s, e: &MouseDownEvent, _, cx| {
                s.daily_pending = false;
                if !s
                    .hover
                    .as_ref()
                    .is_some_and(|h| h.in_window(None) && h.over_card(e.position))
                {
                    s.dismiss_hover(cx);
                }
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
            .capture_action(cx.listener(|s, _: &gpui_component::input::Undo, w, cx| s.wiki_history(true, w, cx)))
            .capture_action(cx.listener(|s, _: &gpui_component::input::Redo, w, cx| s.wiki_history(false, w, cx)))
            .when(self.wiki.popup.is_none(), |d| {
                use gpui_component::input::Paste;
                d.capture_action(cx.listener(|s, _: &gpui_component::input::Copy, w, cx| {
                    s.main_range_key(crate::formatting::RangeKey::Copy, w, cx);
                }))
                .capture_action(cx.listener(|s, _: &gpui_component::input::Cut, w, cx| {
                    s.main_range_key(crate::formatting::RangeKey::Cut, w, cx);
                }))
                .capture_action(cx.listener(|s, _: &gpui_component::input::Delete, w, cx| {
                    s.main_range_key(crate::formatting::RangeKey::Clear, w, cx);
                }))
                .capture_action(
                    cx.listener(|s, _: &gpui_component::input::Backspace, w, cx| {
                        if s.list_key(vault::ListKey::Backspace, false, w, cx) {
                            cx.stop_propagation();
                            w.prevent_default();
                        } else {
                            s.main_range_key(crate::formatting::RangeKey::Clear, w, cx);
                        }
                    }),
                )
                .capture_action(cx.listener(|s, _: &Paste, w, cx| {
                    if s.note_paste(false, w, cx) {
                        cx.stop_propagation();
                        w.prevent_default();
                    }
                }))
            })
            .when(self.wiki.popup.is_none(), |d| {
                use gpui_component::input::{Enter, IndentInline, OutdentInline};
                d.capture_action(cx.listener(|s, e: &Enter, w, cx| {
                    if e.secondary {
                        return;
                    }
                    let handled = s
                        .table_enter(e.shift, false, w, cx)
                        .unwrap_or_else(|message| {
                            s.status = message;
                            cx.notify();
                            true
                        });
                    let key = if e.shift { vault::ListKey::Continue } else { vault::ListKey::Enter };
                    if handled || s.list_key(key, false, w, cx) {
                        cx.stop_propagation();
                        w.prevent_default();
                    }
                }))
                .capture_action(cx.listener(|s, _: &IndentInline, w, cx| {
                    if s.table_tab(false, w, cx) || s.list_key(vault::ListKey::Indent, false, w, cx)
                    {
                        cx.stop_propagation();
                        w.prevent_default();
                    }
                }))
                .capture_action(cx.listener(|s, _: &OutdentInline, w, cx| {
                    if s.table_tab(true, w, cx) || s.list_key(vault::ListKey::Outdent, false, w, cx)
                    {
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
                        .child(div().flex_1().child(format!("{} · {e}", lang.text("Раскладка недоступна", "Layout unavailable"))))
                        .child(self.btn(
                            94501,
                            lang.text("Закрыть без сохранения раскладки", "Close without saving layout").into(),
                            Cmd::CloseWithoutLayout,
                            cx,
                        ))
                        .child(self.btn(94502, lang.text("Скрыть", "Hide").into(), Cmd::DismissLayoutError, cx)),
                )
            })
            .when_some(self.move_log.as_ref(), |d, log| d.child(self.undo_log_view(log, cx)))
            .when_some(
                self.rename
                    .as_ref()
                    .filter(|r| self.title_target(r).is_none()),
                |d, r| d.child(self.rename_view(r, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.appearance.ribbon, |d| d.child(self.ribbon(cx)))
                    .child(
                        div().flex().flex_1().min_w_0().min_h_0()
                            .when(swapped, |row| row.flex_row_reverse())
                            .when(self.left, |row| row.child(navigation).child(self.divider(0, cx)))
                            .child(center)
                            .when(self.inspector_strip(), |row| row.child(self.inspector_header(false, cx)))
                            .when(self.sidebar_visible() && !docked, |row| row.child(self.divider(1, cx)).children(inspector)),
                    ),
            )
            .when(self.audio.busy() || self.audio.playing(), |d| {
                d.child(self.audio_bar(w.viewport_size().width < px(720.), cx))
            })
            .when_some(self.deleting.clone(), |d, (p, _, _)| {
                d.child(
                    div()
                        .flex()
                        .bg(panel)
                        .p_2()
                        .gap_3()
                        .child(match lang { vault::UiLanguage::Ru => format!("Переместить «{p}» в корзину?"), vault::UiLanguage::En => format!("Move “{p}” to trash?") })
                        .child(self.btn(22, lang.text("Отмена", "Cancel").into(), Cmd::Cancel, cx))
                        .child(self.btn(23, lang.text("В корзину", "Move to trash").into(), Cmd::ConfirmDelete, cx)),
                )
            })
            .children(self.conflict_bar(cx))
            .child(
                div()
                    .bg(panel)
                    .px_4()
                    .py_1()
                    .text_color(self.muted_text())
                    .flex()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .id("status-message")
                            .tooltip({
                                let message = self.status.clone();
                                move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(message.clone())
                                        .build(w, cx)
                                }
                            })
                            .child(self.status.clone()),
                    )
                    .when(
                        self.appearance.status
                            && self.graph.is_none()
                            && (!self.special_view() || self.selected_link(false).is_some()),
                        |d| {
                            d.when_some(self.visible_note(), |d, t| {
                                if self.selected_link(false).is_none()
                                    && self.workspace.live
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
                                d.child(self.note_status(t, w, cx))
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
            .when_some(self.proposal.as_ref(), |d, p| {
                d.child(self.proposal_view(p, cx))
            })
            .when_some(self.clip.as_ref(), |d, p| d.child(self.clip_view(p, cx)))
            .when_some(self.publish.as_ref(), |d, p| {
                d.child(self.publish_view(p, cx))
            })
            .when_some(self.slides.as_ref(), |d, show| {
                d.child(self.slide_view(show, w, cx, Self::slide_to))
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
            .children(self.present_inline_video())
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
fn desktop_main() -> std::process::ExitCode {
    let first = std::env::args_os().nth(1);
    if first.as_deref() == Some(std::ffi::OsStr::new("--mcp-stdio")) {
        return mcp_session::start();
    }
    #[cfg(not(windows))]
    if first.as_deref() == Some(std::ffi::OsStr::new("--edition-stdio")) {
        return web::site_worker::run();
    }
    if first.as_deref() == Some(std::ffi::OsStr::new("--figure-stdio")) {
        return figures::worker();
    }
    if let Some(mode @ ("--pdf-render-stdio" | "--pdf-thumbnail-stdio" | "--pdf-outline-stdio")) =
        first.as_ref().and_then(|arg| arg.to_str())
    {
        return match pdf::worker(mode) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(_) => std::process::ExitCode::FAILURE,
        };
    }
    match launch::start() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("CheKakObs")
                .set_description(e)
                .show();
            std::process::ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
fn run(folder: Option<std::path::PathBuf>) {
    run_with(folder, None)
}
fn run_with(folder: Option<std::path::PathBuf>, request: Option<vault::launch::Request>) {
    run_session(folder, request, None)
}
fn run_session(
    folder: Option<std::path::PathBuf>,
    request: Option<vault::launch::Request>,
    session: Option<mcp_session::Session>,
) {
    let application = gpui_platform::application();
    let incoming = if !cfg!(test) && session.is_none() && cfg!(target_os = "macos") {
        Some(launch::system_links(&application))
    } else {
        None
    };
    application.run(move |cx| {
        cx.set_app_identity(APP_ID, "CheKakObs");
        fonts::init(cx);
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
            app_id: Some(crate::APP_ID.into()),
            display_id,
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(
                    if session.is_some() {
                        "CheKakObs · MCP"
                    } else {
                        "CheKakObs"
                    }
                    .into(),
                ),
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
                let mut appearance = v.appearance().unwrap_or_default();
                settings::resolve_theme(&mut appearance,w.appearance());
                cx.observe_window_appearance(w,|s:&mut Desk,w,cx|s.observe_theme(w.appearance(),cx)).detach();
                cx.observe_window_activation(w,|s:&mut Desk,w,cx|{
                    if s.appearance.system_theme && w.is_window_active() { s.observe_theme(cx.window_appearance(),cx); }
                }).detach();
                let workspace = v.workspace().unwrap_or_default();
                fonts::configure(&appearance);
                reading::colors::configure(&appearance.theme_colors, appearance.light);
                settings::theme(appearance.light, cx);
                let mut s = Desk::build(v.into(), appearance, workspace, status, w, cx);
                s.startup_with(layouts, w, cx);
                if session.is_some() || request.is_some()
                    || incoming.as_ref().is_some_and(|links| !links.is_empty())
                {
                    s.daily_pending = false;
                }
                if let Some(session) = session {
                    session.attach(w, cx);
                } else if let Some(incoming) = incoming {
                    launch::receive_links(incoming, w, cx);
                }
                cx.spawn_in(w, async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(4))
                            .await;
                        let Ok((before, paths, watch, query, dates, probes, graph, aliases)) = this
                            .update(cx, |s, cx| {
                                (
                                    s.v.clone(),
                                    s.tabs.iter().map(|t| t.n.path.clone()).collect::<Vec<_>>(),
                                    (s.results.is_some()
                                        || Arc::weak_count(&s.window_search_epoch) != 0)
                                        .then(|| s.search_index.clone()),
                                    s.query_id,
                                    s.tree_cache
                                        .as_ref()
                                        .filter(|cache| cache.matches(&s.v, &s.collapsed))
                                        .and_then(|cache| cache.dates.clone()),
                                    s.idle_probes(cx),
                                    s.graph_watches(cx),
                                    (Arc::weak_count(&s.quick_alias_epoch) != 0)
                                        .then(|| s.quick_alias_epoch.clone()),
                                )
                            })
                        else {
                            break;
                        };
                        let source = before.clone();
                        let (
                            scan,
                            paths,
                            changed,
                            stale_dates,
                            external,
                            stale_graph,
                            stale_aliases,
                        ) = cx
                            .background_executor()
                            .spawn(async move {
                                let scan = source.rescan(&paths);
                                let changed = matches!(scan, Ok(None))
                                    && watch.is_some_and(|index| index.changed(&source));
                                let stale_dates = dates
                                    .filter(|d| matches!(scan, Ok(None)) && d.changed(&source));
                                let external = match &scan {
                                    Ok(next) => {
                                        external::detect(next.as_ref().unwrap_or(&source), probes)
                                    }
                                    Err(_) => Vec::new(),
                                };
                                let stale_graph = graph.into_iter()
                                    .filter(|g| matches!(scan, Ok(None)) && g.changed(&source))
                                    .collect::<Vec<_>>();
                                let stale_aliases = aliases.filter(|baseline| {
                                    matches!(scan, Ok(None))
                                        && Arc::weak_count(baseline) != 0
                                        && baseline.changed(&source)
                                });
                                (
                                    scan,
                                    paths,
                                    changed,
                                    stale_dates,
                                    external,
                                    stale_graph,
                                    stale_aliases,
                                )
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
                                s.schedule_external(external);
                                if stale_aliases
                                    .is_some_and(|old| Arc::ptr_eq(&old, &s.quick_alias_epoch))
                                {
                                    s.quick_alias_epoch = Arc::default();
                                    cx.notify();
                                }
                                s.refresh_graph_watches(&stale_graph, cx);
                                if matches!(scan, Ok(None)) {
                                    s.poll_boards(cx);
                                }
                                if matches!(scan, Ok(None)) {
                                    s.poll_tag_changes(cx);
                                    s.poll_property_catalog(cx);
                                }
                                let reorder = stale_dates.as_ref().is_some_and(|watch| {
                                    s.tree_cache
                                        .as_ref()
                                        .and_then(|c| c.dates.as_ref())
                                        .is_some_and(|current| Arc::ptr_eq(watch, current))
                                });
                                if reorder {
                                    s.invalidate_dates(cx)
                                }
                                match scan {
                                    Ok(Some(next)) => {
                                        s.v = Arc::new(next);
                                        s.search_reconnect(cx);
                                        s.quick_alias_epoch = Arc::default();
                                        s.poll_boards(cx);
                                        for t in &s.tabs {
                                            if !s.v.contains_note(&t.n.path) {
                                                s.sweep.pending.insert(t.e.entity_id());
                                            }
                                        }
                                        s.refresh_visible_graphs(cx);
                                        s.refresh(cx)
                                    }
                                    Err(e) => {
                                        s.status = format!("Обновление дерева · {e}");
                                        cx.notify()
                                    }
                                    Ok(None) if changed => {
                                        if Arc::weak_count(&s.window_search_epoch) != 0 {
                                            s.window_search_epoch = Arc::new(());
                                            cx.notify();
                                        }
                                        if s.query_id == query && s.results.is_some() {
                                            s.refresh(cx);
                                        }
                                    }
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
                                    s.poll_graph_windows(cx);
                                    s.poll_heading(cx);
                                    s.watch_backlinks(cx);
                                    s.follow_tree_file(w, cx);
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
            if let Some(request) = request {
                let target = desk.clone();
                w.on_next_frame(move |w, cx| {
                    target.update(cx, |s, cx| {
                        if s.v.name().is_some() {
                            s.launch(Ok(request), w, cx);
                        }
                    })
                });
            }
            let handle = desk.clone();
            w.on_window_should_close(cx, move |w, cx| {
                handle.update(cx, |s, cx| {
                    if !s.pending_recoveries.is_empty() {
                        s.status = "Дождитесь завершения восстановления файлов".into();
                        cx.notify();
                        return false;
                    }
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
