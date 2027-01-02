mod access;
mod file_paths;
mod new_vault;
pub use new_vault::{VaultFolder, VaultParent};
mod note_lock;
use note_lock::{Claims, NoteLock, take_claim};
mod attachments;
pub use attachments::{AttachmentSources, PreparedAttachments};
mod audio;
pub mod comparison;
mod media_tracks;
pub mod proposal;
pub use media_tracks::{VideoGeometry, mixed_container};
mod media_time;
pub use media_time::MediaTime;
mod playback;
#[cfg(test)]
mod profile_race;
pub mod quick;
pub use audio::{PreparedRecording, Recording, RecordingFormat, audio_embed, recording_embed};
pub use playback::{AudioPosition, AudioVersion, Playback};
pub mod bases;
pub mod board;
mod callouts;
mod counts;
pub use callouts::{
    Callout, CalloutContext, callout_context, callout_icon, edit_callouts, kind as callout_kind,
    wrap_callout,
};
mod trash;
pub use counts::Counts;
pub use trash::{Deleted, TreeTrashPlan};
pub mod graph;
mod layout;
mod pdf;
mod pdf_outline;
pub use pdf_outline::{PdfDestination, PdfSection, pdf_outline, pdf_page_count};
mod pdf_text;
pub use pdf::{
    PdfAnnotation, PdfGeometry, PdfLink, PdfListPosition, PdfRegion, PdfSidebarState, PdfTarget,
    PdfTextSelection,
};
pub use pdf_text::{PdfHit, PdfSearch, PdfText, pdf_matches, pdf_text, pdf_text_page};
mod attachment_usage;
mod file_link;
mod paste_picture;
mod pictures;
pub use attachment_usage::{AttachmentSource, AttachmentUsage};
pub use file_link::{FileKind, FileTarget};
pub use paste_picture::PreparedPicture;
mod bookmarks;
mod mark_order;
pub use mark_order::{BookmarkImport, ImportMark, MarkChange, MarkItem, MarkRow, mark_parent};
pub mod editor_import;
pub mod journal_import;
mod preferences;
pub mod ribbon_import;
pub mod shortcut_import;
pub mod sidebar_import;
mod workspace_import;
pub use workspace_import::ImportedWorkspace;
pub mod theme_colors;
pub use bookmarks::{Bookmark, GraphBookmark};
pub use pictures::{LocalMedia, Picture};
pub mod properties;
pub mod tags;
mod templates;
pub use layout::{
    BaseState, BlankWindow, BoardSelection, BoardState, BookmarkPosition, CatalogPosition,
    DetachedReading, DocumentFooter, EditorFolds, EmptySlots, FileView, FilteredTags,
    FooterPosition, GraphHighlight, GraphState, GraphWindowState, GroupGrid, Layout, LayoutRibbon,
    LayoutSearch, Layouts, LinkedSizes, MainPanel, MainSearch, MediaWindowState, OutgoingPosition,
    OutlineFilter, OutlineState, PageState, PdfSpread, PdfState, Placement, QuickTab, ReadingFolds,
    ReadingSearch, RibbonPosition, RightTab, SearchView, SearchViewport, SidebarAnchor,
    SidebarPositions, SidebarTabs, Split, StripPosition, SuggestionPosition, TagPosition,
    TreePosition, VideoPlayback, View, Visit, WindowBacklinks, WindowNavigation, WindowOutline,
    WindowPanel, WindowSearch, WindowTags,
};
pub use templates::{
    DailyMonth, DateLocale, Journal, TemplateInsertion, check_body_position, check_insertion,
    note_body_start, note_body_start_chars,
};
mod defined_links;
mod formatting;
mod text_case;
pub use text_case::{TextCase, change_case};
mod occurrences;
pub use occurrences::{BracketIndex, Occurrence, cut_selections, select_occurrences, word_at};
mod link_edit;
mod web_links;
pub use defined_links::{definition_use_count, reference_embeds};
pub use link_edit::{
    ImageSize, InlineToken, LinkEdit, cursor_link, cursor_link_where, edit_link,
    paste_clipboard_text, paste_fragments, paste_note_text, web_destination,
};
mod delimiters;
pub use delimiters::{
    base_markdown, code_language, comment_ranges, insert_base_block, insert_math, insert_mermaid,
    insert_query, project as project_comments, query_markdown, toggle_code_blocks, toggle_comments,
};
mod indentation;
mod lines;
pub use indentation::{IndentAction, indent_lines};
mod list_edit;
pub use list_edit::tasks::{TaskAction, TaskSummary, edit_tasks, task_summary};
mod indent_folds;
pub use indent_folds::{IndentRow, indent_rows};
pub use list_edit::{
    LineAction, ListKey, copy_lines, list_edit, list_key_edit, paste_lines, reorder_lines,
};
pub mod extensions;
pub mod launch;
pub mod pair;
mod profile;
pub mod publish;
mod slash;
mod spelling;
pub use spelling::{SpellingLanguages, spelling_words};
mod slides;
pub mod web;
pub use lines::{LineStyle, format_lines};
pub use slash::{markdown_pair_positions, slash_position};
pub use slides::Slides;
mod markup;
pub use formatting::{FormatEdit, toggle_format};
pub use markup::Format;
mod live;
mod live_code;
pub use live::{
    InlineDestination, InlineIndex, InlineJump, LiveFold, LiveListItem, LiveStyle, cursor_tag,
    editor_with_lists, horizontal_rules, indexed_editor_model, list_bullet, live_editor_model,
    live_embeds, live_model, live_projection, live_properties, live_spans, live_yaml_end,
    source_editor_model, source_navigation,
};
pub use live_code::{
    CodeSection, EditorCode, code_sections, query_source_range, selected_code_sections,
    source_code_blocks,
};
mod figures;
pub use figures::{Figure, FigureKind, FigureSpan, figures};
mod markdown_rows;
mod table_edit;
pub use table_edit::{
    CellArrow, CellPaste, CellSelection, CellTextMode, TableAction, TableClipboard, TableCopy,
    active_cell_range, append_tsv_cell, copy_cells, copy_table_html, copy_table_part,
    copy_table_text, edit_table, edit_table_at_corner, extend_cell_selection, in_cell,
    is_cell_rectangle, paste_cell_text, paste_live_cells, paste_transposed, reading_cells_html,
    rectangle_origin, repeat_cells, replace_cells, selected_cells, step_cell_selection,
    table_from_tsv, table_highlight_ranges, table_rectangle_bounds, table_selection,
    table_selection_bounds, typed_table_pipe, typed_table_text, visit_tsv_cell,
};
mod preview;
pub use markdown_rows::{
    ColumnAlignment, MarkdownRow, ReadingRow, adjacent_cell, adjacent_cell_range, cell_content,
    markdown_rows, table_spans, vertical_cell_ranges,
};
mod reading;
mod reading_layout;
pub use preview::{Excerpt, MediaPreview, PreviewTarget};
pub use reading_layout::{ListMarker, ReadingLayout};
mod footnotes;
pub use footnotes::{
    Footnote, convert_footnote, define_footnote, footnote_index, footnote_labels, footnotes,
    insert_footnote,
};
mod link_format;
pub mod mentions;
mod recovery;
mod retention;
pub use retention::{ExpirySummary, HistoryPlan, Retention};
mod references;
pub use link_format::{LinkFormat, LinkPath};
pub mod block_links;
mod sections;
pub mod suggest;
pub use sections::{
    SectionAction, SectionDrop, SectionMove, SectionOrder, SectionReorder, edit_section,
    edit_section_with_order, outline_digest, plan_section_drop, plan_section_move,
};
mod composer;
mod rename;
mod undo_plan;
pub use composer::{ComposeRequest, Composition, PlacementMode, Replacement};
pub use undo_plan::{UndoFile, UndoPlan, UndoState};
mod exclusions;
mod index;
mod outgoing_filter;
pub use outgoing_filter::OutgoingFilter;
mod tree_order;
pub use tree_order::{ExplorerMetadata, FolderScope, TreeDates, TreeOrder};
mod reader;
mod search;
pub use access::RecoveryPin;
pub use exclusions::Exclusions;
pub use index::{PanelQuery, QueryWatch, SearchBuild, SearchIndex, SearchStats};
pub use preferences::{
    Appearance, CanvasOptions, DefaultView, Destination, Folding, PropertyDisplay, SnippetWatch,
    ThemeCatalog, UiLanguage, Workspace,
};
pub use reader::{
    BaseCatalog, BaseItem, BodyEditor, DailyCreation, FileMove, JournalCreation, LinkPreference,
    LocalInventory, LocalSearch, MoveProfile, MoveReview, NoteCapture, NoteHistory, PropertyEdit,
    PropertyOperation, RecycleNote, SnippetChange, ThemeChange, VaultReader,
};
pub use reading::{
    CodeHeader, CodeLine, Inline, LiveAsset, LiveCard, LiveCode, LiveLink, LiveMarker,
    LiveMarkerKind, LiveNotes, LiveRow, MediaEmbed, ReadingBuffers, ReadingLine, ReadingOrigin,
    ReadingPage, ReadingSeed, ReadingSources, Task, visit_tasks,
};
pub use recovery::{
    Draft, DraftComparison, DraftDiskState, DraftReport, ExternalBase, ExternalRefresh,
    HistoryQuery, ParkedNoteGuard, PinnedDraft, RecoveryCatalog, RecoveryChanges, RecoveryListing,
    RecoveryPreview, RecoveryVersion, Snapshot, SnapshotClock, SnapshotDay, SnapshotInterval,
    SnapshotPreview, StagingKind,
};
pub use references::{
    Backlink, BlockMarker, FragmentResolution, Heading, NavigationHeading, Outgoing, SectionFold,
    block_markers, fragment_row, heading_fragment_parts, heading_key, link_label,
    navigation_outline, outgoing, outline, resolve_fragment, section_folds,
};
pub use rename::{
    DocumentLink, LinkPolicy, MoveBlock, MoveConflict, RecoveryLinks, RenameFailure, RenamePlan,
    TreeCopyPlan, relocated,
};
pub use search::{
    CanvasMatch, DocumentMatches, Group as SearchGroup, Hit as SearchHit, NoteQuery, Results,
    SearchCopy, SearchOperator, SearchOrder, SearchPosition, SearchPreferences, SearchRequest,
    selected_query,
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub type Result<T> = std::result::Result<T, String>;
enum DocumentKind<'a> {
    Note,
    Periodic(&'a mut SnapshotClock),
    Base,
    Canvas,
    RestoreCanvas,
    RestoreBase,
}
#[derive(Default, Clone)]
pub struct Vault {
    // All snapshots of a desktop session see locale changes. Each Bases
    // evaluation captures a single value before reading the first row.
    base_english: std::sync::Arc<std::sync::atomic::AtomicBool>,
    // A standalone CLI query has no rights to follow hard links, including
    // when it reopens a dependency after indexing.
    restricted_inputs: bool,
    // Captured at initial indexing, never part of the visible file tree.
    staging_candidates: std::sync::Arc<[String]>,
    folders: BTreeSet<String>,
    root: PathBuf,
    paths: file_paths::IndexedPaths,
    canvases: file_paths::IndexedPaths,
    bases: BTreeSet<String>,
    assets: file_paths::IndexedPaths,
    other_files: BTreeSet<String>,
    missing: BTreeSet<String>,
}
#[derive(Serialize, Clone)]
pub struct Note {
    pub path: String,
    pub text: String,
    pub rev: String,
    pub links: Vec<String>,
    #[serde(skip)]
    bom: bool,
    #[serde(skip)]
    crlf: bool,
}
impl Note {
    pub fn same_format(&self, other: &Self) -> bool {
        (self.bom, self.crlf) == (other.bom, other.crlf)
    }
    pub fn format_label(&self) -> &'static str {
        match (self.bom, self.crlf) {
            (true, true) => "UTF-8 BOM · CRLF",
            (true, false) => "UTF-8 BOM · LF",
            (false, true) => "UTF-8 · CRLF",
            (false, false) => "UTF-8 · LF",
        }
    }
    pub fn encoded(&self, text: &str) -> Result<String> {
        encode(text, self.bom, self.crlf)
    }
}
// A revision identifies bytes even when no editor can safely decode them.
fn validate_note_bytes(raw: &str) -> Result<()> {
    if raw.contains('\0') {
        return Err("Требуется UTF-8".into());
    }
    if raw.contains('\r') {
        let pairs = raw.matches("\r\n").count();
        if pairs != raw.matches('\r').count() || pairs != raw.matches('\n').count() {
            return Err("Смешанные окончания строк".into());
        }
    }
    Ok(())
}

fn encode(text: &str, bom: bool, crlf: bool) -> Result<String> {
    let mut data = text.replace("\r\n", "\n");
    if data.contains(['\r', '\0']) {
        return Err("Недопустимый символ".into());
    }
    if crlf {
        data = data.replace('\n', "\r\n")
    }
    if bom {
        data.insert(0, '\u{feff}')
    }
    Ok(data)
}
#[cfg(test)]
thread_local! {
    static FAIL_SYNC:std::cell::Cell<Option<usize>>=const{std::cell::Cell::new(None)};
    static WRITE_LIMIT:std::cell::Cell<usize>=const{std::cell::Cell::new(usize::MAX)};
}
fn storage_error(location: &str, e: std::io::Error) -> String {
    use std::io::ErrorKind;
    if matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded)
        || (cfg!(windows) && matches!(e.raw_os_error(), Some(39 | 112 | 1295 | 1816)))
    {
        format!(
            "Не удалось записать {location}. Освободите место или проверьте квоту, затем повторите сохранение. {e}"
        )
    } else {
        e.to_string()
    }
}
const NOTE: &str = "заметку в хранилище";
const HISTORY: &str = "историю в профиле";
const DRAFT: &str = "черновик в профиле";

fn sync_file(file: &fs::File) -> Result<()> {
    sync_data(file).map_err(err)
}
fn sync_data(file: &fs::File) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(remaining) = FAIL_SYNC.get() {
        FAIL_SYNC.set(remaining.checked_sub(1));
        if remaining == 0 {
            return Err(std::io::Error::other("Ошибка синхронизации"));
        }
    }
    file.sync_all()
}
fn write_bytes(out: &mut impl Write, bytes: &[u8]) -> Result<()> {
    write_data(out, bytes).map_err(err)
}
fn write_data(out: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(test)]
    {
        let remaining = WRITE_LIMIT.get();
        if remaining < bytes.len() {
            out.write_all(&bytes[..remaining])?;
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        WRITE_LIMIT.set(remaining - bytes.len());
    }
    out.write_all(bytes)
}
fn err(e: impl ToString) -> String {
    e.to_string()
}
fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}
/// Count the same occurrences as Note::links without allocating target strings.
pub fn link_count(text: &str) -> usize {
    defined_links::occurrences(text).len()
}

pub fn links(s: &str) -> Vec<String> {
    graph::occurrences(s)
        .into_iter()
        .map(|(_, raw)| raw)
        .collect()
}
impl Vault {
    /// Identify an unsaved position using exactly the bytes a save would produce.
    pub fn buffer_revision(&self, note: &Note, text: &str) -> Result<String> {
        if note.text == text {
            return Ok(note.rev.clone());
        }
        Ok(self.revision(&note.path, note.encoded(text)?.as_bytes()))
    }

    // A delayed editor command must not apply to a different file with identical bytes.
    fn revision_hasher(&self, path: &str) -> blake3::Hasher {
        let mut h = blake3::Hasher::new();
        h.update(self.root.as_os_str().as_encoded_bytes());
        h.update(&[0]);
        h.update(path.as_bytes());
        h.update(&[0]);
        h
    }

    fn revision(&self, path: &str, bytes: &[u8]) -> String {
        self.revision_hasher(path)
            .update(bytes)
            .finalize()
            .to_hex()
            .to_string()
    }

    pub fn open(root: &Path) -> Result<Self> {
        Self::open_interruptible(root, || Ok(()))
    }
    fn canonical_vault_root(root: &Path) -> Result<PathBuf> {
        let root = root.canonicalize().map_err(err)?;
        if !root.is_dir()
            || root
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
        {
            return Err("Недоступная папка".into());
        }
        Ok(root)
    }
    fn open_interruptible(root: &Path, check: impl Fn() -> Result<()>) -> Result<Self> {
        check()?;
        let root = Self::canonical_vault_root(root)?;
        let mut paths = BTreeSet::new();
        let mut folders = BTreeSet::new();
        let mut canvases = BTreeSet::new();
        let mut assets = BTreeSet::new();
        let mut other_files = BTreeSet::new();
        let mut staging_candidates = Vec::new();
        for entry in walkdir::WalkDir::new(&root).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.path_is_symlink()
                || (cfg!(unix) && e.file_name().as_encoded_bytes().contains(&b'\\'))
            {
                return false;
            }
            let name = e.file_name().to_string_lossy();
            if !name.starts_with('.') {
                return true;
            }
            if e.file_type().is_dir()
                && StagingKind::from_path(&name).is_some()
                && let Ok(relative) = e.path().strip_prefix(&root)
                && let Some(s) = file_paths::disk_relative(relative)
            {
                staging_candidates.push(s);
            }
            false
        }) {
            check()?;
            let e = entry.map_err(err)?;
            if e.depth() > 0
                && e.file_type().is_dir()
                && let Ok(p) = e.path().strip_prefix(&root)
                && let Some(s) = file_paths::disk_relative(p)
            {
                folders.insert(format!("{}/", s));
            }
            if e.file_type().is_file()
                && let Ok(p) = e.path().strip_prefix(&root)
                && let Some(s) = file_paths::disk_relative(p)
            {
                let ext = p.extension().unwrap_or_default();
                if ext.eq_ignore_ascii_case("md") {
                    paths.insert(s);
                } else if ext.eq_ignore_ascii_case("canvas") {
                    canvases.insert(s);
                } else if matches!(
                    ext.to_ascii_lowercase().to_str(),
                    Some(
                        "jpg"
                            | "jpeg"
                            | "png"
                            | "webp"
                            | "gif"
                            | "svg"
                            | "pdf"
                            | "mp3"
                            | "mp4"
                            | "ogg"
                            | "opus"
                            | "wav"
                            | "webm"
                            | "3gp"
                            | "ogv"
                            | "m4a"
                            | "flac"
                            | "mov"
                            | "avif"
                            | "mkv"
                            | "bmp"
                            | "base"
                    )
                ) {
                    assets.insert(s);
                } else {
                    other_files.insert(s);
                }
            }
        }
        let bases = assets
            .iter()
            .filter(|p| p.to_ascii_lowercase().ends_with(".base"))
            .cloned()
            .collect();
        Ok(Self {
            base_english: Default::default(),
            restricted_inputs: false,
            staging_candidates: staging_candidates.into(),
            bases,
            folders,
            root,
            paths: paths.into(),
            canvases: canvases.into(),
            assets: assets.into(),
            other_files,
            missing: Default::default(),
        })
    }
    fn same_files(&self, other: &Self) -> bool {
        self.paths == other.paths
            && self.canvases == other.canvases
            && self.assets == other.assets
            && self.other_files == other.other_files
    }
    /// A transaction can remove an open source while another window still
    /// accepts input. Carry over draft/review access, never ordinary writes.
    pub fn retain_missing_editor(&mut self, previous: &Self, path: &str) {
        if self.root == previous.root
            && !self.paths.contains(path)
            && (previous.paths.contains(path) || previous.missing.contains(path))
        {
            self.missing.insert(path.to_owned());
        }
    }

    // Only keep recovery rights for missing files that were already open.
    pub fn rescan(&self, open: &[String]) -> Result<Option<Self>> {
        if self.root.as_os_str().is_empty() {
            return Ok(None);
        }
        let mut next = Self::open(&self.root)?;
        if next.root != self.root {
            return Err("Папка хранилища изменилась".into());
        }
        if next.folders == self.folders && self.same_files(&next) {
            return Ok(None);
        }
        // A writer scoped to checked CLI inputs must keep that restriction after
        // a move changes the index, including during automatic rollback.
        next.restricted_inputs = self.restricted_inputs;
        next.base_english = self.base_english.clone();
        next.missing = open
            .iter()
            .filter(|p| {
                !next.paths.contains(*p) && (self.paths.contains(*p) || self.missing.contains(*p))
            })
            .cloned()
            .collect();
        Ok(Some(next))
    }
    fn checked(&self, path: &str) -> Result<PathBuf> {
        if self.paths.contains(path) {
            return self.checked_entry(path);
        }
        Err(format!("Недоступно · {path}"))
    }
    fn checked_entry(&self, path: &str) -> Result<PathBuf> {
        if self.paths.contains(path) || self.canvases.contains(path) || self.bases.contains(path) {
            return self.canonical_file(path);
        }
        Err(format!("Недоступно · {path}"))
    }
    fn canonical_file(&self, path: &str) -> Result<PathBuf> {
        let p = self.root.join(path);
        if p.canonicalize().map_err(err)? == p && p.is_file() {
            return Ok(p);
        }
        Err(format!("Недоступно · {path}"))
    }
    /// Keep the normal resolution first, but let the reader choose between short names.
    pub fn link_targets(&self, from: &str, link: &str) -> Vec<String> {
        let Some(first) = self.resolve(from, link) else {
            return vec![];
        };
        let raw = crate::references::path_part(link);
        if raw.is_empty() || crate::references::qualified(raw, &first) {
            return vec![first];
        }
        let mut paths = vec![first.clone()];
        let name = first.rsplit('/').next().unwrap();
        paths.extend(
            self.paths
                .candidates(name)
                .iter()
                .filter(|p| p.as_ref() != first.as_str())
                .map(ToString::to_string),
        );
        paths
    }
    pub fn resolve(&self, from: &str, link: &str) -> Option<String> {
        self.resolve_with(from, link, |name| {
            self.paths.index().short(name).map(str::to_owned)
        })
    }

    fn resolve_with(
        &self,
        from: &str,
        link: &str,
        short: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        self.paths.resolve_with(from, link, short)
    }
    pub fn search(&self, q: &str, offset: usize) -> Vec<String> {
        if q.is_empty() {
            return self.paths.iter().skip(offset).take(200).cloned().collect();
        }
        self.find(q, offset, false, || false)
            .groups
            .into_iter()
            .map(|g| g.path)
            .collect()
    }
    /// Decode exactly the bytes whose revision was compared, including BOM
    /// and line endings. A metadata match alone never certifies a clean note.
    pub fn read_if_changed(&self, path: &str, rev: &str) -> Result<Option<Note>> {
        let bytes = access::external_bytes(&self.checked(path)?)?;
        let current = self.revision(path, &bytes);
        if current == rev {
            return Ok(None);
        }
        let raw = std::str::from_utf8(&bytes).map_err(err)?;
        Self::decode_note(path, raw, current).map(Some)
    }
    /// Read only the indexed note. Stream the original bytes so background
    /// probes never allocate a second complete copy of a large document.
    pub fn indexed_revision(&self, path: &str) -> Result<String> {
        let p = self.checked(path)?;
        let file = if self.restricted_inputs {
            self.open_move_input(&p)?
        } else {
            access::external_input(&p)?
        };
        self.stream_revision(path, &p, &file)
    }
    fn stream_revision(&self, path: &str, disk: &Path, file: &fs::File) -> Result<String> {
        #[cfg(unix)]
        let before = access::change_stamp(file)?;
        let mut digest = self.revision_hasher(path);
        digest.update_reader(file).map_err(err)?;
        #[cfg(not(windows))]
        access::verify_identity(disk, file)?;
        #[cfg(windows)]
        let _ = disk;
        #[cfg(unix)]
        if before != access::change_stamp(file)? {
            return Err("Файл изменился во время проверки ревизии".into());
        }
        Ok(digest.finalize().to_hex().to_string())
    }
    pub fn changed(&self, path: &str, rev: &str) -> bool {
        self.indexed_revision(path).as_deref() != Ok(rev)
    }
    // An open note may have reappeared since the last rescan. Only conflict
    // comparison can probe this path. Ordinary reads and writes stay indexed.
    fn review_path(&self, path: &str) -> Result<PathBuf> {
        if self.missing.contains(path) {
            self.canonical_file(path)
        } else {
            self.checked(path)
        }
    }
    pub fn review_revision(&self, path: &str) -> Result<String> {
        self.pinned_review_revision(path).map(|(rev, _)| rev)
    }
    fn pinned_review_revision(&self, path: &str) -> Result<(String, fs::File)> {
        let disk = self.review_path(path)?;
        let input = access::external_input(&disk)?;
        Ok((self.stream_revision(path, &disk, &input)?, input))
    }
    /// Fingerprint the same bytes we decode, including unsupported formats.
    pub fn review_source(&self, path: &str) -> (Result<String>, Result<Note>) {
        let bytes = match self
            .review_path(path)
            .and_then(|p| access::external_bytes(&p))
        {
            Ok(bytes) => bytes,
            Err(e) => return (Err(e.clone()), Err(e)),
        };
        let rev = self.revision(path, &bytes);
        let note = String::from_utf8(bytes)
            .map_err(|_| "Требуется UTF-8".to_string())
            .and_then(|raw| Self::decode_note(path, &raw, rev.clone()));
        (Ok(rev), note)
    }
    pub fn read(&self, path: &str) -> Result<Note> {
        let raw = self.read_indexed_text(self.checked(path)?)?;
        Self::decode_note(path, &raw, self.revision(path, raw.as_bytes()))
    }
    fn decode_note(path: &str, raw: &str, rev: String) -> Result<Note> {
        validate_note_bytes(raw)?;
        let text = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(raw)
            .replace("\r\n", "\n");
        Ok(Note {
            bom: raw.starts_with('\u{feff}'),
            crlf: raw.contains("\r\n"),
            path: path.into(),
            rev,
            links: links(&text),
            text,
        })
    }
    pub(crate) fn history_dir(&self, path: &str) -> Result<PathBuf> {
        if !self.paths.contains(path) && !self.missing.contains(path) {
            return Err("Нет такой заметки".into());
        }
        self.state_dir("history", &self.root.join(path))
    }
    fn state_dir(&self, section: &str, key: &Path) -> Result<PathBuf> {
        if self.root.as_os_str().is_empty() && section != "appearance" {
            return Err("Нет хранилища".into());
        }
        let history = profile::root()?
            .join(section)
            .join(hash(key.to_string_lossy().as_bytes()));
        // Compare existing canonical paths even before creating the first snapshot.
        // On Windows canonicalize() can add a verbatim prefix absent in LOCALAPPDATA.
        let mut ancestor = history.as_path();
        while !ancestor.try_exists().map_err(err)? {
            ancestor = ancestor.parent().ok_or("Недоступна папка истории")?;
        }
        let canonical = ancestor.canonicalize().map_err(err)?;
        if !self.root.as_os_str().is_empty() && canonical.starts_with(&self.root) {
            return Err("История внутри хранилища".into());
        }
        // Keep Windows' extended-length prefix for atomic moves of long draft names.
        let resolved = canonical.join(history.strip_prefix(ancestor).map_err(err)?);
        if resolved != history {
            return Err("Папка профиля перенаправлена".into());
        }
        Ok(resolved)
    }
    fn writer(history: &Path) -> Result<fs::File> {
        fs::create_dir_all(history).map_err(|e| storage_error(HISTORY, e))?;
        // Serialize cooperating writers across processes, then validate the disk revision.
        let guard = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(history.join("writer.lock"))
            .map_err(|e| storage_error(HISTORY, e))?;
        guard
            .try_lock()
            .map_err(|_| "Файл сохраняется в другом окне")?;
        Ok(guard)
    }
    pub fn save(&self, path: &str, rev: &str, text: &str) -> Result<String> {
        self.save_checked(path, rev, |old| {
            encode(text, old.starts_with('\u{feff}'), old.contains("\r\n"))
        })
    }
    /// Only for editor timer writes after the recovery draft has been checkpointed.
    pub fn save_periodic(
        &self,
        path: &str,
        rev: &str,
        text: &str,
        clock: &mut SnapshotClock,
    ) -> Result<String> {
        self.write_document(path, rev, None, DocumentKind::Periodic(clock), |old| {
            encode(text, old.starts_with('\u{feff}'), old.contains("\r\n"))
        })
    }

    fn save_checked(
        &self,
        path: &str,
        rev: &str,
        prepare: impl FnOnce(&str) -> Result<String>,
    ) -> Result<String> {
        self.write_note(path, rev, None, prepare)
    }
    fn save_claimed(
        &self,
        path: &str,
        rev: &str,
        text: &str,
        claim: &mut NoteLock,
    ) -> Result<String> {
        self.write_note(path, rev, Some(claim), |old| {
            encode(text, old.starts_with('\u{feff}'), old.contains("\r\n"))
        })
    }

    // Replacement can report an error after the new file became visible.
    // Never use the old lock to undo an ambiguous exchange.
    fn save_journaled(
        &self,
        path: &str,
        rev: &str,
        text: &str,
        claim: &mut NoteLock,
        uncertain: &mut bool,
    ) -> Result<String> {
        let mut publishing = false;
        let result = self.write_document_guarded(
            path,
            rev,
            Some(claim),
            DocumentKind::Note,
            |old| encode(text, old.starts_with('\u{feff}'), old.contains("\r\n")),
            |_| {
                // A draft may have arrived after batch review or during history
                // preparation. Apply the same rule to rollback and recovery.
                if pair::has_draft(self, path)? {
                    return Err(format!("Проверьте черновик · {path}"));
                }
                publishing = true;
                Ok(())
            },
        );
        *uncertain = result.is_err() && publishing && !self.read(path).is_ok_and(|n| n.rev == rev);
        result
    }
    fn write_note(
        &self,
        path: &str,
        rev: &str,
        claim: Option<&mut NoteLock>,
        prepare: impl FnOnce(&str) -> Result<String>,
    ) -> Result<String> {
        self.write_document(path, rev, claim, DocumentKind::Note, prepare)
    }
    fn write_document(
        &self,
        path: &str,
        rev: &str,
        claim: Option<&mut NoteLock>,
        kind: DocumentKind<'_>,
        prepare: impl FnOnce(&str) -> Result<String>,
    ) -> Result<String> {
        self.write_document_guarded(path, rev, claim, kind, prepare, |_| Ok(()))
    }

    fn write_document_guarded(
        &self,
        path: &str,
        rev: &str,
        claim: Option<&mut NoteLock>,
        kind: DocumentKind<'_>,
        prepare: impl FnOnce(&str) -> Result<String>,
        before_publish: impl FnOnce(&fs::File) -> Result<()>,
    ) -> Result<String> {
        let structured = !matches!(&kind, DocumentKind::Note | DocumentKind::Periodic(_));
        let (section, extension, limit) = match kind {
            DocumentKind::Note | DocumentKind::Periodic(_) => ("history", "md", 0),
            DocumentKind::Base | DocumentKind::RestoreBase => ("base-history", "base", 1_048_576),
            DocumentKind::Canvas | DocumentKind::RestoreCanvas => {
                ("canvas-history", "canvas", 8_388_608)
            }
        };
        let resolve = || {
            if (matches!(kind, DocumentKind::Base | DocumentKind::RestoreBase)
                && self.is_base(path))
                || (matches!(kind, DocumentKind::Canvas | DocumentKind::RestoreCanvas)
                    && self.is_board(path))
            {
                self.checked_entry(path)
            } else if !structured {
                self.checked(path)
            } else {
                Err("Файл недоступен".into())
            }
        };
        let p = resolve()?;
        let history = if structured {
            self.state_dir(section, &p)?
        } else {
            self.history_dir(path)?
        };
        let _guard = Self::writer(&history)?;
        let single;
        let note_lock = if let Some(lock) = claim.as_deref() {
            lock.verify(&p)?;
            lock
        } else {
            single = NoteLock::acquire(&p)?;
            &single
        };
        let read = || -> Result<String> {
            if !structured {
                return self.read_indexed_text(p.clone());
            }
            let mut s = String::new();
            std::io::Read::read_to_string(
                &mut std::io::Read::take(fs::File::open(&p).map_err(err)?, limit as u64 + 1),
                &mut s,
            )
            .map_err(err)?;
            if s.len() > limit {
                return Err(format!("Размер файла превышает {} МиБ", limit / 1_048_576));
            }
            Ok(s)
        };
        let old = read()?;
        let conflict = || format!("Конфликт · {path} · скопируйте правки перед перечитыванием");
        if self.revision(path, old.as_bytes()) != rev {
            return Err(conflict());
        }
        if !structured {
            validate_note_bytes(&old)?;
        }
        let data = prepare(&old)?;
        if !structured {
            validate_note_bytes(&data)?;
        } else if data.len() > limit {
            return Err(format!(
                "После правки размер файла превысит предел чтения {} МиБ",
                limit / 1_048_576
            ));
        }
        if old == data {
            // Preparation may have yielded to another writer. Even a no-op
            // must not acknowledge an obsolete revision as saved.
            if resolve()? != p {
                return Err(conflict());
            }
            let current = access::external_input(&p)?;
            note_lock.verify_file(&current)?;
            #[cfg(unix)]
            let stamp = access::change_stamp(&current)?;
            if !access::matches_bytes(&current, old.as_bytes())? {
                return Err(conflict());
            }
            #[cfg(unix)]
            if stamp != access::change_stamp(&current)? {
                return Err(conflict());
            }
            note_lock.verify(&p)?;
            return Ok(rev.into());
        }
        let original = access::final_input(&p)?;
        note_lock.verify_file(&original)?;
        if !access::matches_bytes(&original, old.as_bytes())? {
            return Err(conflict());
        }
        let permissions = original.metadata().map_err(err)?.permissions();
        let mut tmp = tempfile::NamedTempFile::new_in(p.parent().unwrap())
            .map_err(|e| storage_error(NOTE, e))?;
        access::compatible(&original, tmp.as_file())?;
        drop(original);
        write_data(tmp.as_file_mut(), data.as_bytes()).map_err(|e| storage_error(NOTE, e))?;
        tmp.as_file().set_permissions(permissions).map_err(err)?;
        sync_data(tmp.as_file()).map_err(|e| storage_error(NOTE, e))?;
        if !access::matches_bytes(&tmp.reopen().map_err(err)?, data.as_bytes())? {
            return Err("Ошибка записи".into());
        }
        let interval = self.snapshot_policy();
        let create = match &kind {
            DocumentKind::RestoreCanvas | DocumentKind::RestoreBase => true,
            DocumentKind::Periodic(clock) => {
                interval.is_some_and(|i| clock.due(&history, rev, i, std::time::Instant::now()))
            }
            _ => interval.is_some(),
        };
        let _snapshot = if create {
            let saved = recovery::publish_snapshot(&history, rev, extension, old.as_bytes())?;
            // A missing search hint must never prevent an otherwise safe save.
            let _ = self.index_history_path(path);
            Some(saved)
        } else {
            None
        };
        #[cfg(test)]
        trash::interrupt("before-save");
        // Keep both identities claimed across replacement. Batch operations
        // must continue protecting the new file until their journal is complete.
        if resolve()? != p {
            return Err(conflict());
        }
        before_publish(tmp.as_file())?;
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let replacement = Some(access::replace(
            &p,
            tmp,
            note_lock,
            |f| access::matches_bytes(f, old.as_bytes()),
            |f| access::matches_bytes(f, data.as_bytes()),
        )?);
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        let replacement = {
            let replacement = claim
                .as_ref()
                .map(|_| NoteLock::acquire(tmp.path()))
                .transpose()?;
            let input = access::final_input(&p)?;
            if !access::matches_bytes(&input, old.as_bytes())? {
                return Err(conflict());
            }
            access::compatible_mode(&input, tmp.as_file())?;
            note_lock.verify(&p)?;
            drop(input);
            tmp.persist(p).map_err(|e| storage_error(NOTE, e.error))?;
            replacement
        };
        if let (Some(slot), Some(next)) = (claim, replacement) {
            *slot = next;
        }
        #[cfg(test)]
        trash::interrupt("after-save");
        let next = self.revision(path, data.as_bytes());
        if let DocumentKind::Periodic(clock) = kind {
            clock.committed(history, &next, interval, create);
        }
        Ok(next)
    }
}
#[test]
fn storage_failures_report_the_affected_location() {
    for kind in [
        std::io::ErrorKind::StorageFull,
        std::io::ErrorKind::QuotaExceeded,
    ] {
        for location in [NOTE, HISTORY, DRAFT, "копию в корзине"] {
            let message = storage_error(location, kind.into());
            assert!(message.contains(location) && message.contains("квоту"));
        }
    }
}

#[test]
fn no_op_cannot_confirm_a_stale_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("A.md");
    fs::write(&path, "original").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let note = v.read("A.md").unwrap();
    let result = v.save_checked("A.md", &note.rev, |old| {
        fs::write(&path, "external").unwrap();
        Ok(old.to_owned())
    });
    assert!(result.is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "external");
}

#[cfg(unix)]
#[test]
fn literal_backslashes_never_alias_indexed_paths() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(r"nested\A.md"), "unsupported").unwrap();
    fs::create_dir(dir.path().join(r"hidden\folder")).unwrap();
    fs::write(dir.path().join(r"hidden\folder/B.md"), "unsupported").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    assert!(v.paths.is_empty() && v.folders.is_empty());
    assert!(v.resolve("Root.md", "A").is_none());
}

#[test]
fn structured_save_cannot_make_a_document_too_large_to_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "views: []";
    let path = "Table.base";
    fs::write(dir.path().join(path), raw).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let revision = vault.revision(path, raw.as_bytes());
    let result = vault.write_document(path, &revision, None, DocumentKind::Base, |_| {
        Ok(format!("{raw}\n#{}", "я".repeat(524_288)))
    });
    assert!(result.unwrap_err().contains("предел чтения"));
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), raw);
}

pub fn ready() -> bool {
    if std::env::var_os("CK_BENCH").is_some() {
        let _ = fs::File::create_new(format!("target/ready-{}", std::process::id()));
    }
    std::env::var_os("CK_TABS").is_some()
}
pub fn record(app: &str, samples: &[u128]) {
    if std::env::var_os("CK_TABS").is_some() && samples.len() == 100 {
        let data = samples
            .iter()
            .map(u128::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(format!("target/{app}-tabs.csv"), data).unwrap()
    }
}

impl Vault {
    pub fn same_root(&self, other: &Self) -> bool {
        self.root == other.root
    }
    pub fn name(&self) -> Option<String> {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    }
    pub fn quick(&self, q: &str, offset: usize) -> Vec<String> {
        self.quick_page(q, offset, 200, || false)
    }
    pub fn quick_page(
        &self,
        q: &str,
        offset: usize,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Vec<String> {
        self.quick_documents(q, offset, limit, true, true, cancelled)
    }
    pub fn quick_documents(
        &self,
        q: &str,
        offset: usize,
        limit: usize,
        boards: bool,
        bases: bool,
        cancelled: impl Fn() -> bool,
    ) -> Vec<String> {
        self.quick_filtered(
            q,
            offset,
            limit,
            (boards, bases),
            &Exclusions::default(),
            cancelled,
        )
    }
    pub fn quick_filtered(
        &self,
        q: &str,
        offset: usize,
        limit: usize,
        kinds: (bool, bool),
        excluded: &Exclusions,
        cancelled: impl Fn() -> bool,
    ) -> Vec<String> {
        self.quick_except(q, offset, limit, kinds, excluded, None, cancelled)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Search pagination, filters and source context are independent inputs to this query"
    )]
    pub fn quick_except(
        &self,
        q: &str,
        offset: usize,
        limit: usize,
        (boards, bases): (bool, bool),
        excluded: &Exclusions,
        omit: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Vec<String> {
        let needle = file_paths::key(q.trim());
        let by_name =
            |p: &String| needle.is_empty() || file_paths::key(p).contains(needle.as_ref());
        let names = self
            .paths
            .union(&self.canvases)
            .filter(|p| boards || !self.is_board(p))
            .chain(self.bases.iter().filter(|_| bases))
            .take_while(|_| !cancelled())
            .filter(|p| by_name(p));
        let aliases = self.paths.iter().take_while(|_| !cancelled()).filter(|p| {
            !by_name(p)
                && quick::aliases(self, p)
                    .iter()
                    .any(|a| file_paths::key(a).contains(needle.as_ref()))
        });
        let items = names.chain(aliases).filter(|p| Some(p.as_str()) != omit);
        if excluded.is_empty() {
            return items.skip(offset).take(limit).cloned().collect();
        }
        let mut tail = Vec::new();
        let mut out = Vec::new();
        let mut skip = offset;
        for path in items {
            if cancelled() {
                return vec![];
            }
            if excluded.matches(path) {
                if tail.len() < offset.saturating_add(limit) {
                    tail.push(path)
                }
            } else if skip > 0 {
                skip -= 1
            } else if out.len() < limit {
                out.push(path.clone())
            }
            if out.len() >= limit {
                return out;
            }
        }
        out.extend(tail.into_iter().skip(skip).take(limit - out.len()).cloned());
        out
    }
    fn check_new_note_folder(&self, folder: &str) -> Result<()> {
        if matches!(folder, "/" | "./") {
            return Ok(());
        }
        if folder.len() > 4096 || !self.folders.contains(&format!("{folder}/")) {
            return Err("Выберите существующую папку новых заметок".into());
        }
        self.entry_destination(&format!("{folder}/check.md"))?;
        Ok(())
    }

    fn note_folder<'a>(rule: &'a str, current: Option<&'a str>) -> Option<&'a str> {
        match rule {
            "/" => None,
            "./" => current
                .and_then(|path| path.rsplit_once('/'))
                .map(|(dir, _)| dir),
            other => Some(other),
        }
    }

    fn new_note_prefix(&self, rule: &str, current: Option<&str>) -> Result<String> {
        let Some(folder) = Self::note_folder(rule, current) else {
            return Ok(String::new());
        };
        self.check_new_note_folder(folder)?;
        Ok(format!("{folder}/"))
    }

    /// Derive the same vault-relative name as the creation picker without IO.
    pub fn note_destination(name: &str, rule: &str, current: Option<&str>) -> Result<String> {
        let name = name.trim().replace('\\', "/");
        if name.is_empty() || name.ends_with('/') {
            return Err("Введите название заметки".into());
        }
        let mut path = if name.contains('/') {
            name.strip_prefix("./").unwrap_or(&name).to_owned()
        } else {
            let folder = Self::note_folder(rule, current).unwrap_or_default();
            if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            }
        };
        if !path.to_ascii_lowercase().ends_with(".md") {
            path.push_str(".md");
        }
        Ok(path)
    }

    pub fn new_note_path(&self, name: &str, rule: &str, current: Option<&str>) -> Result<String> {
        let path = Self::note_destination(name, rule, current)?;
        if !name.contains(['/', '\\']) {
            self.new_note_prefix(rule, current)?;
        }
        self.destination(&path)?;
        Ok(path)
    }

    /// Creation-only check. URI capture also uses new_note_path for existing notes.
    pub fn available_note_path(
        &self,
        name: &str,
        rule: &str,
        current: Option<&str>,
    ) -> Result<String> {
        let path = self.new_note_path(name, rule, current)?;
        self.available_document_path(path)
    }

    pub fn untitled(&mut self) -> Result<String> {
        self.untitled_in("/", None)
    }

    pub fn untitled_in(&mut self, rule: &str, current: Option<&str>) -> Result<String> {
        self.untitled_localized(rule, current, UiLanguage::Ru)
    }

    pub fn untitled_localized(
        &mut self,
        rule: &str,
        current: Option<&str>,
        lang: UiLanguage,
    ) -> Result<String> {
        let path = self.untitled_destination(rule, current, lang)?;
        self.create(&path, "")?;
        Ok(path)
    }

    fn untitled_destination(
        &self,
        rule: &str,
        current: Option<&str>,
        lang: UiLanguage,
    ) -> Result<String> {
        if self.root.as_os_str().is_empty() {
            return Err("Сначала откройте папку".into());
        }
        let prefix = self.new_note_prefix(rule, current)?;
        let name = lang.text("Без названия", "Untitled");
        for n in 0..10000 {
            let path = if n == 0 {
                format!("{prefix}{name}.md")
            } else {
                format!("{prefix}{name} {n}.md")
            };
            if !self.paths.contains(&path) && self.recovery_name_free(&path)? {
                return Ok(path);
            }
        }
        Err("Нет свободного имени".into())
    }
}

impl Vault {
    /// Only start with documents that have a tab. Opening other attachments
    /// would play audio, obscure the workspace or launch the file manager.
    pub fn startup_document(&self, workspace: &Workspace) -> Option<&str> {
        self.paths
            .first()
            .or_else(|| {
                let board = self.canvases.first().filter(|_| workspace.canvas);
                let base = self.bases.first().filter(|_| workspace.bases);
                board.into_iter().chain(base).min()
            })
            .or_else(|| {
                self.assets
                    .iter()
                    .find(|p| p.to_ascii_lowercase().ends_with(".pdf"))
            })
            .map(String::as_str)
    }
    /// Directories end with a slash, including empty ones.
    pub fn tree(&self, collapsed: &BTreeSet<String>, offset: usize) -> Vec<String> {
        self.visible_paths(collapsed)
            .skip(offset)
            .take(200)
            .cloned()
            .collect()
    }
    /// Ordered tree entries for virtualized clients, with collapsed descendants omitted.
    pub fn visible_paths<'a>(
        &'a self,
        collapsed: &'a BTreeSet<String>,
    ) -> impl Iterator<Item = &'a String> {
        let mut notes = self.folders.union(&self.paths).peekable();
        let mut boards = self.canvases.union(&self.assets).peekable();
        std::iter::from_fn(move || match (notes.peek(), boards.peek()) {
            (Some(a), Some(b)) if a < b => notes.next(),
            (_, Some(_)) => boards.next(),
            _ => notes.next(),
        })
        .filter(move |path| {
            !path
                .match_indices('/')
                .any(|(i, _)| i + 1 < path.len() && collapsed.contains(&path[..=i]))
        })
    }
    /// Immediate file children only. Folder rows never imply selection of a subtree.
    pub fn folder_files(&self, folder: &str, notes_only: bool) -> BTreeSet<String> {
        self.explorer_folder_files(folder, notes_only, false)
    }

    pub fn visible_file(&self, path: &str, collapsed: &BTreeSet<String>) -> bool {
        (self.paths.contains(path) || self.assets.contains(path) || self.canvases.contains(path))
            && !path
                .match_indices('/')
                .any(|(i, _)| collapsed.contains(&path[..=i]))
    }
    pub fn tree_range(&self, first: &str, last: &str, collapsed: &BTreeSet<String>) -> Vec<String> {
        let (lo, hi) = if first <= last {
            (first, last)
        } else {
            (last, first)
        };
        if !self.visible_file(lo, collapsed) || !self.visible_file(hi, collapsed) {
            return vec![];
        }
        self.visible_paths(collapsed)
            .skip_while(|p| p.as_str() < lo)
            .take_while(|p| p.as_str() <= hi)
            .filter(|p| !p.ends_with('/'))
            .cloned()
            .collect()
    }
    pub fn path_suggestions(&self, query: &str, folders: bool) -> Vec<String> {
        let needle = query.to_lowercase();
        let entries = if folders { &self.folders } else { &self.paths };
        entries
            .iter()
            .map(|p| p.trim_end_matches('/'))
            .filter(|p| p.to_lowercase().contains(&needle))
            .take(8)
            .map(str::to_string)
            .collect()
    }
    pub fn new_folder_path(&self, folder: &str) -> Result<String> {
        if folder.is_empty() || folder.ends_with('/') {
            return Err("Введите название папки".into());
        }
        self.available_document_path(folder.to_owned())
    }

    pub fn create_folder(&mut self, folder: &str) -> Result<()> {
        let folder = self.new_folder_path(folder)?;
        fs::create_dir(self.root.join(&folder)).map_err(err)?;
        self.index_folders(&format!("{folder}/"));
        Ok(())
    }
    fn index_folders(&mut self, path: &str) {
        for (i, _) in path.match_indices('/') {
            self.folders.insert(path[..=i].to_owned());
        }
    }
}
