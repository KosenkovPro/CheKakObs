mod access;
mod note_lock;
use note_lock::{Claims, NoteLock, take_claim};
mod attachments;
mod audio;
pub mod comparison;
mod media_tracks;
pub mod proposal;
pub use media_tracks::mixed_container;
mod media_time;
pub use media_time::MediaTime;
mod playback;
#[cfg(test)]
mod profile_race;
pub mod quick;
pub use audio::{PreparedRecording, Recording, audio_embed, recording_embed};
pub use playback::{AudioVersion, Playback};
pub mod bases;
pub mod board;
mod callouts;
mod counts;
pub use callouts::{kind as callout_kind, Callout, CalloutContext, callout_context, callout_icon, edit_callouts, wrap_callout};
mod trash;
pub use counts::Counts;
pub use trash::Deleted;
pub mod graph;
mod layout;
mod pdf;
mod pdf_outline;
pub use pdf_outline::{PdfSection, pdf_outline, pdf_page_count};
mod pdf_text;
pub use pdf::{PdfAnnotation, PdfGeometry, PdfLink, PdfRegion, PdfTarget, PdfTextSelection};
pub use pdf_text::{PdfHit, PdfSearch, PdfText, pdf_matches, pdf_text, pdf_text_page};
mod paste_picture;
mod pictures;
mod file_link;
pub use file_link::{FileKind, FileTarget};
pub use paste_picture::PreparedPicture;
mod bookmarks;
mod mark_order;
pub use mark_order::{MarkChange, MarkItem, MarkRow, mark_parent};
mod preferences;
pub mod shortcut_import;
pub mod editor_import;
pub mod theme_colors;
pub mod journal_import;
pub use bookmarks::{Bookmark, GraphBookmark};
pub use pictures::{LocalMedia, Picture};
pub mod properties;
pub mod tags;
mod templates;
pub use layout::{
    PageState,
    DetachedReading, ReadingFolds, EditorFolds, BaseState, BlankWindow, BoardState, EmptySlots, FileView, GraphState, GraphWindowState, GroupGrid, Layout, LinkedSizes,
    Layouts, MainPanel, MainSearch, MediaWindowState, OutgoingPosition, OutlineFilter, OutlineState, PdfState,
    Placement, QuickTab, ReadingSearch, RightTab, Split, View, Visit, WindowBacklinks, WindowOutline, WindowPanel,
    WindowSearch, WindowTags,
};
pub use templates::{DateLocale, Journal, TemplateInsertion, check_body_position, check_insertion};
mod defined_links;
mod formatting;
mod occurrences;
pub use occurrences::{Occurrence, select_occurrences, word_at};
mod link_edit;
mod web_links;
pub use defined_links::{definition_use_count, reference_embeds};
pub use link_edit::{ImageSize, LinkEdit, cursor_link, edit_link, paste_note_text, web_destination};
mod delimiters;
pub use delimiters::{code_language, insert_math, insert_mermaid, insert_base_block, base_markdown, insert_query, query_markdown, toggle_code_blocks, toggle_comments};
mod lines;
mod list_edit;
mod indent_folds;
pub use indent_folds::{IndentRow, indent_rows};
pub use list_edit::{LineAction, ListKey, copy_lines, list_edit, list_key_edit, paste_lines, reorder_lines};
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
pub use live_code::{CodeSection, EditorCode, code_sections, selected_code_sections, source_code_blocks};
pub use live::{
    list_bullet,
    LiveFold, LiveListItem, editor_with_lists, LiveStyle, cursor_tag, live_embeds, live_model, live_editor_model, live_projection, live_properties, live_yaml_end,
    horizontal_rules, live_spans, source_editor_model, source_navigation,
};
mod figures;
pub use figures::{Figure, FigureKind, FigureSpan, figures};
mod markdown_rows;
mod table_edit;
pub use table_edit::{
    CellSelection, TableAction, TableCopy, append_tsv_cell, copy_cells, copy_table_part, edit_table, in_cell,
    is_cell_rectangle, paste_cell_text, rectangle_origin, replace_cells, selected_cells,
    table_from_tsv, table_selection, table_selection_bounds,
};
mod preview;
pub use markdown_rows::{
    ColumnAlignment, MarkdownRow, ReadingRow, adjacent_cell, adjacent_cell_range, cell_content, markdown_rows,
    table_spans,
};
mod reading;
mod reading_layout;
pub use preview::{Excerpt, PreviewTarget};
pub use reading_layout::{ListMarker, ReadingLayout};
mod footnotes;
pub use footnotes::{Footnote, footnotes, insert_footnote};
mod link_format;
pub mod mentions;
mod recovery;
mod retention;
pub use retention::{HistoryPlan, Retention};
mod references;
pub use link_format::{LinkFormat, LinkPath};
pub mod block_links;
mod sections;
pub mod suggest;
pub use sections::{
    SectionAction, SectionMove, SectionOrder, SectionReorder, edit_section, edit_section_with_order,
    outline_digest, plan_section_move,
};
mod composer;
mod rename;
mod undo_plan;
pub use undo_plan::{UndoPlan, UndoFile, UndoState};
pub use composer::{ComposeRequest, Composition, PlacementMode, Replacement};
mod exclusions;
mod index;
mod tree_order;
pub use tree_order::{TreeDates, TreeOrder};
mod reader;
mod search;
pub use exclusions::Exclusions;
pub use index::{QueryWatch, SearchIndex, SearchStats};
pub use preferences::{Folding, Appearance, CanvasOptions, DefaultView, Destination, PropertyDisplay, UiLanguage, Workspace};
pub use reader::{BodyEditor, VaultReader};
pub use reading::{
    CodeHeader, CodeLine, Inline, LiveAsset, LiveCard, LiveCode, LiveLink, LiveMarker, LiveMarkerKind, LiveNotes, LiveRow, MediaEmbed,
    ReadingBuffers, ReadingLine, ReadingOrigin, ReadingPage, ReadingSeed, ReadingSources, Task,
    visit_tasks,
};
pub use recovery::{
    Draft, HistoryQuery, RecoveryCatalog, RecoveryListing, RecoveryPreview, RecoveryVersion,
    Snapshot, SnapshotDay, SnapshotPreview,
};
pub use references::{SectionFold, section_folds, Backlink, BlockMarker, block_markers, Heading, Outgoing, FragmentResolution, resolve_fragment, fragment_row, heading_fragment_parts, link_label, outgoing, outline};
pub use rename::{LinkPolicy, RecoveryLinks, RenamePlan, relocated};
pub use search::{
    CanvasMatch, Group as SearchGroup, Hit as SearchHit, NoteQuery, Results, SearchCopy, SearchOrder,
    SearchPosition, SearchPreferences, SearchRequest, selected_query,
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
#[derive(Clone, Copy, PartialEq)]
enum DocumentKind {
    Note,
    Base,
    Canvas,
    RestoreCanvas,
    RestoreBase,
}
#[derive(Default, Clone)]
pub struct Vault {
    folders: BTreeSet<String>,
    root: PathBuf,
    paths: BTreeSet<String>,
    canvases: BTreeSet<String>,
    bases: BTreeSet<String>,
    assets: BTreeSet<String>,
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
        || (cfg!(windows) && matches!(e.raw_os_error(), Some(39 | 112 | 1295)))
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
    fn open_interruptible(root: &Path, check: impl Fn() -> Result<()>) -> Result<Self> {
        check()?;
        let root = root.canonicalize().map_err(err)?;
        if !root.is_dir()
            || root
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
        {
            return Err("Недоступная папка".into());
        }
        let mut paths = BTreeSet::new();
        let mut folders = BTreeSet::new();
        let mut canvases = BTreeSet::new();
        let mut assets = BTreeSet::new();
        let mut other_files = BTreeSet::new();
        for entry in walkdir::WalkDir::new(&root).into_iter().filter_entry(|e| {
            e.depth() == 0
                || (!e.file_name().to_string_lossy().starts_with('.') && !e.path_is_symlink())
        }) {
            check()?;
            let e = entry.map_err(err)?;
            if e.depth() > 0
                && e.file_type().is_dir()
                && let Ok(p) = e.path().strip_prefix(&root)
                && let Some(s) = p.to_str()
            {
                folders.insert(format!("{}/", s.replace('\\', "/")));
            }
            if e.file_type().is_file()
                && let Ok(p) = e.path().strip_prefix(&root)
                && let Some(s) = p.to_str()
            {
                let ext = p.extension().unwrap_or_default();
                if ext.eq_ignore_ascii_case("md") {
                    paths.insert(s.replace('\\', "/"));
                } else if ext.eq_ignore_ascii_case("canvas") {
                    canvases.insert(s.replace('\\', "/"));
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
                    assets.insert(s.replace('\\', "/"));
                } else {
                    other_files.insert(s.replace('\\', "/"));
                }
            }
        }
        let bases = assets
            .iter()
            .filter(|p| p.to_ascii_lowercase().ends_with(".base"))
            .cloned()
            .collect();
        Ok(Self {
            bases,
            folders,
            root,
            paths,
            canvases,
            assets,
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
        next.missing = open
            .iter()
            .filter(|p| {
                !next.paths.contains(*p) && (self.paths.contains(*p) || self.missing.contains(*p))
            })
            .cloned()
            .collect();
        Ok(Some(next))
    }
    pub fn duplicate(&mut self, path: &str, rev: &str) -> Result<String> {
        let raw = fs::read_to_string(self.checked(path)?).map_err(err)?;
        if self.revision(path, raw.as_bytes()) != rev {
            return Err("Заметка изменилась".into());
        }
        self.copy_as_new(path, &raw)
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
        let decoded = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
        if raw.is_empty() || decoded.contains('/') || raw.contains('/') {
            return vec![first];
        }
        let mut paths = vec![first.clone()];
        let name = first.rsplit('/').next();
        paths.extend(
            self.paths
                .iter()
                .filter(|p| **p != first && p.rsplit('/').next() == name)
                .cloned(),
        );
        paths
    }
    pub fn resolve(&self, from: &str, link: &str) -> Option<String> {
        if link.starts_with('#') && self.paths.contains(from) {
            return Some(from.into());
        }
        let target = crate::references::path_part(link);
        if target.is_empty() {
            return None;
        }
        // Literal percent sequences in wiki names may also identify real files.
        self.resolve_path(from, target).or_else(|| {
            if !target.contains('%') {
                return None;
            }
            let decoded = percent_encoding::percent_decode_str(target)
                .decode_utf8()
                .ok()?;
            if decoded == target {
                return None;
            }
            self.resolve_path(from, &decoded)
        })
    }
    fn resolve_path(&self, from: &str, raw: &str) -> Option<String> {
        let name = if raw.to_lowercase().ends_with(".md") {
            raw.to_owned()
        } else {
            format!("{raw}.md")
        };
        let mut dir = from.split('/').collect::<Vec<_>>();
        dir.pop();
        for part in name.split('/') {
            match part {
                ".." => {
                    dir.pop()?;
                }
                "." => {}
                s => dir.push(s),
            }
        }
        let local = dir.join("/");
        if self.paths.contains(&local) {
            return Some(local);
        }
        if self.paths.contains(&name) {
            return Some(name);
        }
        if name.contains('/') {
            return None;
        }
        let suffix = format!("/{name}");
        self.paths.iter().find(|p| p.ends_with(&suffix)).cloned()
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
        let bytes = fs::read(self.checked(path)?).map_err(err)?;
        let current = self.revision(path, &bytes);
        if current == rev {
            return Ok(None);
        }
        let raw = std::str::from_utf8(&bytes).map_err(err)?;
        Self::decode_note(path, raw, current).map(Some)
    }
    pub fn changed(&self, path: &str, rev: &str) -> bool {
        self.checked(path)
            .and_then(|p| fs::read(p).map_err(err))
            .ok()
            .is_none_or(|b| self.revision(path, &b) != rev)
    }
    // An open note may have reappeared since the last rescan. Only conflict
    // comparison can probe this path. Ordinary reads and writes stay indexed.
    fn review_bytes(&self, path: &str) -> Result<Vec<u8>> {
        let file = if self.missing.contains(path) {
            self.canonical_file(path)?
        } else {
            self.checked(path)?
        };
        fs::read(file).map_err(err)
    }
    pub fn review_revision(&self, path: &str) -> Result<String> {
        self.review_bytes(path)
            .map(|bytes| self.revision(path, &bytes))
    }
    /// Fingerprint the same bytes we decode, including unsupported formats.
    pub fn review_source(&self, path: &str) -> (Result<String>, Result<Note>) {
        let bytes = match self.review_bytes(path) {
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
        let raw = fs::read_to_string(self.checked(path)?).map_err(err)?;
        Self::decode_note(path, &raw, self.revision(path, raw.as_bytes()))
    }
    fn decode_note(path: &str, raw: &str, rev: String) -> Result<Note> {
        if raw.contains('\0') {
            return Err("Требуется UTF-8".into());
        }
        let text = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(raw)
            .replace("\r\n", "\n");
        if text.contains('\r')
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Смешанные окончания строк".into());
        }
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
        kind: DocumentKind,
        prepare: impl FnOnce(&str) -> Result<String>,
    ) -> Result<String> {
        let structured = kind != DocumentKind::Note;
        let (section, extension, limit) = match kind {
            DocumentKind::Note => ("history", "md", 0),
            DocumentKind::Base | DocumentKind::RestoreBase => ("base-history", "base", 1_048_576),
            DocumentKind::Canvas | DocumentKind::RestoreCanvas => {
                ("canvas-history", "canvas", 8_388_608)
            }
        };
        let resolve = || {
            if (matches!(kind, DocumentKind::Base | DocumentKind::RestoreBase) && self.is_base(path))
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
                return fs::read_to_string(&p).map_err(err);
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
        let data = prepare(&old)?;
        if old == data {
            return Ok(rev.into());
        }
        let original = access::writable(&p)?;
        let permissions = original.metadata().map_err(err)?.permissions();
        let mut tmp = tempfile::NamedTempFile::new_in(p.parent().unwrap())
            .map_err(|e| storage_error(NOTE, e))?;
        access::compatible(&original, tmp.as_file())?;
        drop(original);
        write_data(tmp.as_file_mut(), data.as_bytes()).map_err(|e| storage_error(NOTE, e))?;
        tmp.as_file().set_permissions(permissions).map_err(err)?;
        sync_data(tmp.as_file()).map_err(|e| storage_error(NOTE, e))?;
        if fs::read(tmp.path()).map_err(err)? != data.as_bytes() {
            return Err("Ошибка записи".into());
        }
        if matches!(kind, DocumentKind::RestoreCanvas | DocumentKind::RestoreBase) || self.snapshots_enabled() {
            let mut copy = tempfile::Builder::new()
                .prefix(&format!("{rev}-"))
                .suffix(".part")
                .tempfile_in(&history)
                .map_err(|e| storage_error(HISTORY, e))?;
            write_data(copy.as_file_mut(), old.as_bytes())
                .and_then(|_| sync_data(copy.as_file()))
                .map_err(|e| storage_error(HISTORY, e))?;
            if fs::read(copy.path()).map_err(err)? != old.as_bytes() {
                return Err("Ошибка записи истории".into());
            }
            let snapshot = copy.path().with_extension(extension);
            copy.persist_noclobber(snapshot)
                .map_err(|e| storage_error(HISTORY, e.error))?;
            if !structured {
                // A missing search hint must never prevent an otherwise safe save.
                let _ = self.index_history_path(path);
            }
        }
        let changed = if structured {
            resolve()? != p || read()? != old
        } else {
            self.changed(path, rev)
        };
        if changed {
            return Err(conflict());
        }
        access::compatible(&access::writable(&p)?, tmp.as_file())?;
        #[cfg(test)]
        trash::interrupt("before-save");
        // Keep both identities claimed across replacement. Batch operations
        // must continue protecting the new file until their journal is complete.
        let replacement = claim
            .as_ref()
            .map(|_| NoteLock::acquire(tmp.path()))
            .transpose()?;
        note_lock.verify(&p)?;
        tmp.persist(p).map_err(|e| storage_error(NOTE, e.error))?;
        if let (Some(slot), Some(next)) = (claim, replacement) {
            *slot = next;
        }
        #[cfg(test)]
        trash::interrupt("after-save");
        Ok(self.revision(path, data.as_bytes()))
    }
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
        let needle = q.trim().to_lowercase();
        let by_name = |p: &String| needle.is_empty() || p.to_lowercase().contains(&needle);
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
                    .any(|a| a.to_lowercase().contains(&needle))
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

    fn new_note_prefix(&self, rule: &str, current: Option<&str>) -> Result<String> {
        let folder = match rule {
            "/" => return Ok(String::new()),
            "./" => match current.and_then(|p| p.rsplit_once('/')) {
                Some((parent, _)) => parent,
                None => return Ok(String::new()),
            },
            other => other,
        };
        self.check_new_note_folder(folder)?;
        Ok(format!("{folder}/"))
    }

    pub fn new_note_path(&self, name: &str, rule: &str, current: Option<&str>) -> Result<String> {
        let name = name.trim().replace('\\', "/");
        if name.is_empty() || name.ends_with('/') {
            return Err("Введите название заметки".into());
        }
        let mut path = if name.contains('/') {
            name.strip_prefix("./").unwrap_or(&name).to_owned()
        } else {
            format!("{}{name}", self.new_note_prefix(rule, current)?)
        };
        if !path.to_ascii_lowercase().ends_with(".md") {
            path.push_str(".md");
        }
        self.destination(&path)?;
        Ok(path)
    }

    pub fn untitled(&mut self) -> Result<String> {
        self.untitled_in("/", None)
    }

    pub fn untitled_in(&mut self, rule: &str, current: Option<&str>) -> Result<String> {
        if self.root.as_os_str().is_empty() {
            return Err("Сначала откройте папку".into());
        }
        let prefix = self.new_note_prefix(rule, current)?;
        for n in 0..10000 {
            let path = if n == 0 {
                format!("{prefix}Без названия.md")
            } else {
                format!("{prefix}Без названия {n}.md")
            };
            if !self.root.join(&path).try_exists().map_err(err)? {
                self.create(&path, "")?;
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
    pub fn create_folder(&mut self, folder: &str) -> Result<()> {
        self.validate_note_path(&format!("{folder}/note.md"))?;
        let path = self.root.join(folder);
        let parent = path.parent().ok_or("Нет родительской папки")?;
        if !parent.starts_with(&self.root) || parent.canonicalize().map_err(err)? != parent {
            return Err("Недоступная родительская папка".into());
        }
        fs::create_dir(path).map_err(err)?;
        self.index_folders(&format!("{folder}/"));
        Ok(())
    }
    fn index_folders(&mut self, path: &str) {
        for (i, _) in path.match_indices('/') {
            self.folders.insert(path[..=i].to_owned());
        }
    }
}
