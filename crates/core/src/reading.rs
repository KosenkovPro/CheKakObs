use super::*;
use std::collections::BTreeMap;
use std::rc::Rc;
#[path = "reading_live.rs"]
mod live_cards;
mod projection;
pub use live_cards::{
    LiveAsset, LiveCard, LiveCode, LiveLink, LiveMarker, LiveMarkerKind, LiveNotes, LiveRow,
};

#[derive(Clone, Default)]
pub struct ReadingSources {
    pub folding: Folding,
    pub strict_line_breaks: bool,
    revisions: BTreeMap<String, Option<String>>,
    base_paths: BTreeMap<usize, Vec<String>>,
    drafts: std::collections::BTreeSet<String>,
}

// Capture cheap immutable snapshots. Only expand the text of notes that
// were actually reached via an unambiguous link in this vault.
#[derive(Default)]
pub struct ReadingBuffers {
    folding: Folding,
    drafts: BTreeMap<String, Buffer>,
    presentation: Option<crate::UiLanguage>,
    strict_line_breaks: bool,
}
struct Buffer {
    bom: bool,
    crlf: bool,
    saved: String,
    text: Box<dyn Fn() -> String + Send + Sync>,
}
impl ReadingBuffers {
    pub(crate) fn for_slides(language: crate::UiLanguage) -> Self {
        Self {
            presentation: Some(language),
            ..Self::default()
        }
    }

    fn paragraphs(&self, rows: Vec<ReadingLine>) -> Vec<ReadingLine> {
        if self.strict_line_breaks || rows.iter().any(|r| r.layout.code_break.is_some()) {
            crate::reading_layout::paragraphs(rows, |_, _, _| {})
        } else {
            rows
        }
    }

    pub fn with_folding(mut self, folding: Folding) -> Self {
        self.folding = folding;
        self
    }

    pub fn with_strict_line_breaks(mut self, enabled: bool) -> Self {
        self.strict_line_breaks = enabled;
        self
    }

    pub fn insert(&mut self, note: &Note, text: impl Fn() -> String + Send + Sync + 'static) {
        self.drafts.insert(
            note.path.clone(),
            Buffer {
                bom: note.bom,
                crlf: note.crlf,
                saved: note.rev.clone(),
                text: Box::new(text),
            },
        );
    }
    pub(crate) fn draft(&self, v: &Vault, path: &str) -> Option<Result<Note>> {
        let b = self.drafts.get(path)?;
        let text = (b.text)();
        let data = match encode(&text, b.bom, b.crlf) {
            Ok(raw) => raw,
            Err(e) => return Some(Err(e)),
        };
        let rev = v.revision(path, data.as_bytes());
        if rev == b.saved {
            return None;
        }
        Some(Ok(Note {
            path: path.to_owned(),
            text: text.replace("\r\n", "\n"),
            rev,
            links: vec![],
            bom: b.bom,
            crlf: b.crlf,
        }))
    }
}

/// Only the file identity and encoding cross the UI boundary. The worker
/// receives a snapshot of the editor separately, without cloning old links.
pub struct ReadingSeed {
    path: String,
    bom: bool,
    crlf: bool,
}
impl Note {
    pub fn reading_seed(&self) -> ReadingSeed {
        ReadingSeed {
            path: self.path.clone(),
            bom: self.bom,
            crlf: self.crlf,
        }
    }
}
impl ReadingSeed {
    pub fn render(
        self,
        vault: &Vault,
        text: String,
        buffers: &ReadingBuffers,
    ) -> Result<ReadingPage> {
        let note = Note {
            path: self.path,
            bom: self.bom,
            crlf: self.crlf,
            text: String::new(),
            rev: String::new(),
            links: Vec::new(),
        };
        vault.reading_with_buffers(note, text, None, buffers)
    }
}

pub struct ReadingPage {
    pub lines: Vec<ReadingLine>,
    pub sources: ReadingSources,
    pub root_revision: String,
    pub changed_tags: Vec<(String, tags::NoteTags)>,
}

impl ReadingSources {
    pub fn fold_digest(&self, revision: &str, rows: &[ReadingLine]) -> [u8; 32] {
        let mut hash = blake3::Hasher::new();
        hash.update(b"reading-folds-v1");
        let mut field = |s: &str| {
            hash.update(&(s.len() as u64).to_le_bytes());
            hash.update(s.as_bytes());
        };
        field(revision);
        for (path, rev) in &self.revisions {
            field(path);
            field(rev.as_deref().unwrap_or_default());
        }
        hash.update(&(rows.len() as u64).to_le_bytes());
        for (i, row) in rows.iter().enumerate() {
            let callout = row.callout.as_ref().is_some_and(|c| c.fold.is_some());
            if row.layout.fold_end.is_none() && !callout {
                continue;
            }
            for n in [
                i,
                row.depth,
                row.source_row as usize,
                row.layout.fold_end.unwrap_or(0),
                row.parent_callout.map_or(0, |p| p + 1),
            ] {
                hash.update(&(n as u64).to_le_bytes());
            }
            hash.update(&[
                callout as u8,
                row.heading_level as u8,
                row.code.is_some() as u8,
            ]);
            if let Some(origin) = &row.origin {
                hash.update(origin.path.as_bytes());
                hash.update(&[0]);
                hash.update(origin.revision.as_bytes());
            }
            hash.update(&[0]);
        }
        *hash.finalize().as_bytes()
    }

    /// Preserve the particular route to a block even for repeated excerpts.
    pub fn base_route(
        &self,
        row: usize,
        root: &str,
        rev: &str,
        origin: &str,
    ) -> Option<Vec<(String, String)>> {
        let path = self.base_paths.get(&row)?;
        if path.first()? != root || path.last()? != origin {
            return None;
        }
        path.iter()
            .map(|p| {
                let revision = if p == root {
                    rev
                } else {
                    self.revisions.get(p)?.as_deref()?
                };
                Some((p.clone(), revision.to_owned()))
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.revisions.is_empty()
    }
    pub fn contains(&self, path: &str) -> bool {
        self.revisions.contains_key(path)
    }
    /// Once the editors are flushed, a previously unsaved embed may now
    /// be on disk at precisely the revision displayed by the reader.
    pub fn saved_sources_changed(&self, vault: &Vault) -> bool {
        self.revisions.iter().any(|(path, rev)| match rev {
            Some(rev) => vault.changed(path, rev),
            None => vault.read(path).is_ok(),
        })
    }
    /// Keep the inputs for immediate undo while a live card is rerendering.
    pub fn after_task(&self, inverse: &Task) -> Self {
        let mut next = self.clone();
        if let Some(rev) = next.revisions.get_mut(&inverse.path) {
            *rev = Some(inverse.rev.clone());
            next.drafts.remove(&inverse.path);
        }
        next
    }

    /// A draft that autosave just committed still represents the same page.
    /// Check the visible bytes without flushing unrelated open editors.
    /// A link originates in one rendered note. An unrelated embed changing
    /// should not prevent navigation. Writes still validate the full input set.
    pub fn matches_origin(&self, path: &str, vault: &Vault, buffers: &ReadingBuffers) -> bool {
        let Some(Some(expected)) = self.revisions.get(path) else {
            return false;
        };
        match buffers.draft(vault, path) {
            Some(local) => local.is_ok_and(|note| note.rev == *expected),
            None => !vault.changed(path, expected),
        }
    }

    pub fn matches_inputs(&self, vault: &Vault, buffers: &ReadingBuffers) -> bool {
        self.revisions.iter().all(|(path, rev)| {
            if let Some(local) = buffers.draft(vault, path) {
                return local.is_ok_and(|note| Some(&note.rev) == rev.as_ref());
            }
            match rev {
                Some(rev) => !vault.changed(path, rev),
                None => vault.read(path).is_err(),
            }
        })
    }

    pub fn changed(&self, vault: &Vault) -> bool {
        self.changed_with_buffers(vault, &ReadingBuffers::default())
    }
    pub fn changed_with_buffers(&self, vault: &Vault, buffers: &ReadingBuffers) -> bool {
        self.revisions.iter().any(|(path, rev)| {
            if let Some(local) = buffers.draft(vault, path) {
                return !self.drafts.contains(path) || local.ok().map(|n| n.rev) != *rev;
            }
            self.drafts.contains(path)
                || match rev {
                    Some(rev) => vault.changed(path, rev),
                    None => vault.read(path).is_ok(),
                }
        })
    }
}

// Each document supplies a single revision, even if embedded in several places.
struct Documents<'a> {
    expand_embeds: bool,
    notes: BTreeMap<String, Option<Rc<Note>>>,
    buffers: &'a ReadingBuffers,
    drafts: std::collections::BTreeSet<String>,
}
impl<'a> Documents<'a> {
    fn new(root: Rc<Note>, buffers: &'a ReadingBuffers) -> Self {
        Self {
            expand_embeds: true,
            notes: BTreeMap::from([(root.path.clone(), Some(root))]),
            buffers,
            drafts: Default::default(),
        }
    }
    fn child(&mut self, v: &Vault, path: &str) -> Option<Rc<Note>> {
        self.notes
            .entry(path.to_owned())
            .or_insert_with(|| {
                let mut note = if let Some(note) = self.buffers.draft(v, path) {
                    self.drafts.insert(path.to_owned());
                    note.ok()?
                } else {
                    v.read(path).ok()?
                };
                if self.buffers.presentation.is_some() {
                    note.text = crate::slides::embedded_source(note.text);
                    note.links.clear();
                }
                Some(Rc::new(note))
            })
            .clone()
    }
}

#[derive(Clone, Debug)]
pub struct Task {
    pub path: String,
    pub row: u32,
    pub done: bool,
    rev: String,
    checked_mark: char,
}
impl Task {
    pub fn file_revision(&self) -> &str {
        &self.rev
    }

    pub(crate) fn for_card(
        note: &Note,
        start: usize,
        blocks: &[crate::board::CardBlock],
    ) -> Vec<(usize, Self)> {
        use crate::board::CardStyle;
        if !blocks
            .iter()
            .any(|b| matches!(b.style, CardStyle::Task { .. }))
        {
            return Vec::new();
        }
        let (source, _) = crate::delimiters::project(&note.text);
        let visible = references::mask_code(&source);
        let mut desired = blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                if let CardStyle::Task { line, done } = b.style {
                    Some((start + line - 1, i, done))
                } else {
                    None
                }
            })
            .peekable();
        let mut result = Vec::new();
        for (row, line, offset, status) in task_rows(&source, &visible) {
            while desired.next_if(|(r, ..)| *r < row).is_some() {}
            if desired.peek().is_none() {
                break;
            }
            if let Some((_, index, done)) = desired.next_if(|(r, ..)| *r == row)
                && matches!(status, ' ' | 'x' | 'X')
                && done == (status != ' ')
                && note
                    .text
                    .as_bytes()
                    .get(line.as_ptr() as usize - source.as_ptr() as usize + offset)
                    == Some(&(status as u8))
            {
                result.push((
                    index,
                    Self {
                        path: note.path.clone(),
                        rev: note.rev.clone(),
                        row: row as u32,
                        done,
                        checked_mark: status,
                    },
                ));
            }
        }
        result
    }

    // The undo entry remembers the original x/X even after unchecking.
    // The rendered unchecked row only contains a space in that position.
    pub fn same_snapshot(&self, other: &Self) -> bool {
        self.path == other.path
            && self.row == other.row
            && self.rev == other.rev
            && self.done == other.done
    }
}
#[derive(Clone, Debug)]
pub enum Inline {
    Formula(Figure),
    Tag(String),
    Footnote(usize),
    Return(usize, u32),
    Link { from: String, target: String },
    Picture(Picture),
}
pub struct CodeLine {
    pub info: LiveCode,
    pub header: Option<CodeHeader>,
    pub last: bool,
}
pub struct CodeHeader {
    pub diagram: Option<Figure>,
    pub source_row: u32,
    pub language: String,
    pub contents: std::sync::Arc<str>,
}

impl CodeHeader {
    pub fn query(&self) -> Option<Result<&str>> {
        if self.language != "query" {
            return None;
        }
        let term = self.contents.trim();
        Some(if term.is_empty() {
            Err("Пустой запрос".into())
        } else if term.len() > 4096 {
            Err("Запрос длиннее 4096 байт".into())
        } else {
            Ok(term)
        })
    }
}
#[derive(Debug)]
pub struct ReadingOrigin {
    pub base_path: Option<Vec<String>>,
    pub path: String,
    pub revision: String,
}
pub struct MediaEmbed {
    pub path: String,
    pub time: crate::MediaTime,
    pub explicit_time: bool,
    pub caption: Option<String>,
    pub size: Option<(u32, Option<u32>)>,
}
impl MediaEmbed {
    pub fn new(path: String, time: crate::MediaTime, source: &str, target: &str) -> Self {
        let label = if source.starts_with("[[") {
            target
                .split_once('|')
                .map_or(String::new(), |(_, caption)| caption.to_owned())
        } else {
            graph::inline_label(source, target)
        };
        let label = references::logical(&label);
        let (prefix, last) = label.rsplit_once('|').unwrap_or(("", label.as_str()));
        let size = crate::pictures::dimensions(last.trim());
        let title = if size.is_some() { prefix } else { &label }.trim();
        let caption = (!title.is_empty()).then(|| title.to_owned());
        Self {
            path,
            time,
            explicit_time: crate::MediaTime::has_fragment(target),
            caption,
            size,
        }
    }
}
#[derive(Default)]
pub struct ReadingLine {
    pub origin: Option<std::sync::Arc<ReadingOrigin>>,
    pub layout: ReadingLayout,
    pub table: Option<ReadingRow>,
    pub embed_warning: bool,
    pub base: Option<crate::bases::Embed>,
    pub canvas: Option<Picture>,
    pub media: Option<MediaEmbed>,
    pub pdf: Option<PdfTarget>,
    /// Original link page, independent of temporary navigation in this occurrence.
    pub pdf_initial: Option<u32>,
    pub picture: Option<Picture>,
    pub parent_callout: Option<usize>,
    pub callout: Option<Callout>,
    pub code: Option<CodeLine>,
    pub source_row: u32,
    pub text: String,
    /// Unchanged UTF-8 runs in display order and their offsets in the owning note.
    pub source_map: Vec<(std::ops::Range<usize>, usize)>,
    pub spans: Vec<(std::ops::Range<usize>, Inline)>,
    pub task: Option<Task>,
    pub depth: usize,
    pub formats: Vec<(std::ops::Range<usize>, Format)>,
    pub heading: bool,
    pub heading_level: usize,
}

impl ReadingLine {
    /// A match crossing removed markup or a synthetic paragraph space has
    /// no single literal source range. Leave it to the row-based fallback.
    pub fn literal_source(&self, range: std::ops::Range<usize>) -> Option<std::ops::Range<usize>> {
        if range.is_empty() || self.text.get(range.clone()).is_none() {
            return None;
        }
        let i = self
            .source_map
            .partition_point(|(r, _)| r.end <= range.start);
        let (span, at) = self.source_map.get(i)?;
        if range.start < span.start || range.end > span.end {
            return None;
        }
        let start = at + (range.start - span.start);
        Some(start..start + range.len())
    }
}

fn append_block(
    from: &str,
    source: &str,
    block_start: usize,
    rows: &mut Vec<ReadingLine>,
    block: references::Block,
    depth: usize,
    diagram: Option<Figure>,
) -> Option<usize> {
    let mut info = LiveCode::from_block(&block, 0, diagram.is_some(), true);
    let mut header = Some(CodeHeader {
        diagram,
        source_row: block.start as u32,
        language: block.language,
        contents: info.contents.clone(),
    });
    let mut original = source[block_start..]
        .lines()
        .skip(block.content_start.saturating_sub(block.start));
    let mut lines = block.text.lines().peekable();
    let mut row = if block.text.is_empty() {
        block.start
    } else {
        block.content_start
    };
    loop {
        if rows.len() >= 5000 {
            return Some(row);
        }
        let raw = lines.next().unwrap_or_default();
        info.offset = if raw.is_empty() {
            0
        } else {
            raw.as_ptr() as usize - block.text.as_ptr() as usize
        };
        let text = raw.to_string();
        let source_map = original
            .next()
            .filter(|s| !raw.is_empty() && s.ends_with(raw))
            .map(|s| {
                let start = s.as_ptr() as usize - source.as_ptr() as usize + s.len() - raw.len();
                vec![(0..raw.len(), start)]
            })
            .unwrap_or_default();
        let last = lines.peek().is_none();
        info.last = last;
        rows.push(ReadingLine {
            source_row: row as u32,
            source_map,
            text,
            base: header.as_ref().filter(|h| h.language == "base").map(|h| {
                crate::bases::Embed::Block {
                    from: from.into(),
                    source: h.contents.clone(),
                }
            }),
            code: Some(CodeLine {
                info: info.clone(),
                header: header.take(),
                last,
            }),
            depth,
            ..Default::default()
        });
        if last {
            break;
        }
        info.first = false;
        row += 1;
    }
    None
}

fn truncate_page(rows: &mut Vec<ReadingLine>, row: usize, depth: usize, lang: crate::UiLanguage) {
    if rows.len() == 5000 {
        rows.push(ReadingLine {
            source_row: row as u32,
            layout: crate::ReadingLayout {
                truncated: true,
                ..Default::default()
            },
            text: lang
                .text(
                    "Продолжение доступно в исходнике",
                    "Continue in the source note",
                )
                .into(),
            depth,
            ..Default::default()
        })
    }
}

fn yaml_end(text: &str) -> usize {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return 0;
    }
    lines
        .position(|s| matches!(s, "---" | "..."))
        .map_or(text.lines().count(), |n| n + 2)
}
pub(crate) fn checkbox(line: &str) -> Option<(usize, char)> {
    static TASK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*(?:>\s*)*(?:[-*+]|[0-9]{1,9}[.)])\s+\[([^\[\]\p{Cc}])\](?:\s|$)")
            .unwrap()
    });
    let m = TASK.captures(line)?.get(1)?;
    Some((m.start(), m.as_str().chars().next()?))
}

pub(super) fn task_rows<'a>(
    text: &'a str,
    filtered: &'a str,
) -> impl Iterator<Item = (usize, &'a str, usize, char)> {
    let base = text.len() - crate::properties::body(text).len();
    let comments = crate::delimiters::comments(filtered, base);
    let html = references::html_comments(filtered, base);
    text.lines()
        .zip(filtered.lines())
        .enumerate()
        .skip(yaml_end(text))
        .filter_map(move |(row, (line, visible))| {
            let (offset, status) = checkbox(line)?;
            let at = line.as_ptr() as usize - text.as_ptr() as usize + offset;
            if [&comments, &html].into_iter().any(|ranges| {
                ranges
                    .get(ranges.partition_point(|r| r.end <= at))
                    .is_some_and(|r| r.contains(&at))
            }) {
                return None;
            }
            (checkbox(visible) == Some((offset, status))).then_some((row, line, offset, status))
        })
}

/// Read-only task inventory, including custom statuses. Line numbers start at one.
pub fn visit_tasks<E>(
    text: &str,
    mut visit: impl FnMut(usize, char, &str) -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    for (row, line, offset, status) in task_rows(text, &references::mask_code(text)) {
        let body = &line[offset + status.len_utf8() + 1..];
        visit(row + 1, status, body.trim_start())?;
    }
    Ok(())
}

pub(super) fn tasks(text: &str) -> BTreeMap<usize, (usize, bool)> {
    visible_tasks(text, &references::mask_code(text))
}
pub(super) fn visible_tasks(text: &str, filtered: &str) -> BTreeMap<usize, (usize, bool)> {
    // Only the standard, single-byte markers support reversible checkbox edits.
    task_rows(text, filtered)
        .filter(|(_, _, _, status)| matches!(status, ' ' | 'x' | 'X'))
        .map(|(row, _, offset, status)| (row, (offset, status != ' ')))
        .collect()
}
impl Vault {
    pub fn toggle_task(&self, task: &Task) -> Result<Task> {
        self.toggle_task_note(task, None)
            .map(|(inverse, _)| inverse)
    }

    /// Return the exact committed note alongside its inverse operation.
    /// An editor snapshot must match both its saved base and the displayed
    /// task. Commit the buffer and marker together in one checked write.
    pub fn toggle_task_note(
        &self,
        task: &Task,
        editor: Option<(&str, &str)>,
    ) -> Result<(Task, Note)> {
        let mut n = self.read(&task.path)?;
        if let Some((base, text)) = editor {
            if n.rev != base || self.buffer_revision(&n, text)? != task.rev {
                return Err("Исходная заметка изменилась. Обновите просмотр".into());
            }
            n.text = text.replace("\r\n", "\n");
        } else if n.rev != task.rev {
            return Err("Задача изменилась. Обновите просмотр".into());
        }
        let row = task.row as usize;
        let (col, done) = tasks(&n.text).remove(&row).ok_or("Задача не найдена")?;
        if done != task.done {
            return Err("Состояние задачи изменилось".into());
        }
        let pos = n
            .text
            .split_inclusive('\n')
            .take(row)
            .map(str::len)
            .sum::<usize>()
            + col;
        n.text.replace_range(
            pos..pos + 1,
            if done {
                " "
            } else if task.checked_mark == 'X' {
                "X"
            } else {
                "x"
            },
        );
        n.rev = if editor.is_some() {
            self.save(&n.path, &n.rev, &n.text)?
        } else {
            // A checkbox in an embed may point at a closed note with a
            // pending recovery draft. No editor owns that draft here.
            let check = || -> Result<()> {
                if self.recovery_draft_exists(&n.path)? {
                    return Err(format!("Проверьте черновик · {}", n.path));
                }
                Ok(())
            };
            check()?;
            self.write_document_guarded(
                &n.path,
                &n.rev,
                None,
                crate::DocumentKind::Note,
                |old| crate::encode(&n.text, old.starts_with('\u{feff}'), old.contains("\r\n")),
                |_| check(),
            )?
        };
        n.links = crate::links(&n.text);
        Ok((
            Task {
                rev: n.rev.clone(),
                done: !done,
                ..task.clone()
            },
            n,
        ))
    }
    pub fn reading(&self, path: &str) -> Result<Vec<ReadingLine>> {
        Ok(self.reading_page(path, None)?.lines)
    }
    pub fn reading_page(
        &self,
        path: &str,
        previous: Option<&ReadingSources>,
    ) -> Result<ReadingPage> {
        self.render_page(self.read(path)?, previous, &ReadingBuffers::default())
    }

    /// Render a draft without saving it. Any task carries the revision of the
    /// exact encoded draft, so a click cannot modify a different disk version.
    pub fn reading_buffer(&self, note: Note, text: String) -> Result<ReadingPage> {
        self.reading_buffer_with_sources(note, text, None)
    }

    /// Keep the open editor as the root while refreshing transclusions from disk.
    pub fn reading_buffer_with_sources(
        &self,
        note: Note,
        text: String,
        previous: Option<&ReadingSources>,
    ) -> Result<ReadingPage> {
        self.reading_with_buffers(note, text, previous, &ReadingBuffers::default())
    }
    pub fn reading_with_buffers(
        &self,
        mut note: Note,
        text: String,
        previous: Option<&ReadingSources>,
        buffers: &ReadingBuffers,
    ) -> Result<ReadingPage> {
        let encoded = note.encoded(&text)?;
        note.rev = self.revision(&note.path, encoded.as_bytes());
        note.text = text.replace("\r\n", "\n");
        self.render_page(note, previous, buffers)
    }

    // Only the bounded excerpt enters the parser. Never resolve dependencies
    // or expose a task operation against a row relative to the excerpt.
    pub(crate) fn preview_lines(&self, note: Note, buffers: &ReadingBuffers) -> Vec<ReadingLine> {
        let n = Rc::new(note);
        let mut documents = Documents::new(n.clone(), buffers);
        documents.expand_embeds = false;
        let mut rows = vec![];
        self.render_note(&n, 0..usize::MAX, &mut vec![], &mut rows, &mut documents);
        // Excerpt offsets must never become editable source coordinates.
        // Give the paragraph pass a single temporary identity, then remove it.
        if buffers.strict_line_breaks || rows.iter().any(|r| r.layout.code_break.is_some()) {
            let origin = std::sync::Arc::new(ReadingOrigin {
                path: n.path.clone(),
                revision: n.rev.clone(),
                base_path: None,
            });
            for line in &mut rows {
                line.origin = Some(origin.clone());
            }
        }
        let mut rows = buffers.paragraphs(rows);
        for line in &mut rows {
            line.origin = None;
            line.task = None;
            line.base = None;
        }
        rows
    }

    fn render_page(
        &self,
        n: Note,
        previous: Option<&ReadingSources>,
        buffers: &ReadingBuffers,
    ) -> Result<ReadingPage> {
        let n = Rc::new(n);
        let path = n.path.as_str();
        let mut documents = Documents::new(n.clone(), buffers);
        let mut rows = vec![];
        self.render_note(&n, 0..usize::MAX, &mut vec![], &mut rows, &mut documents);
        documents.notes.remove(path);
        let mut sources = ReadingSources::default();
        let mut changed_tags = Vec::new();
        sources.drafts = documents.drafts;
        sources.strict_line_breaks = buffers.strict_line_breaks;
        sources.folding = buffers.folding;
        let rows = buffers.paragraphs(rows);
        for (row, line) in rows.iter().enumerate() {
            if line.base.is_some()
                && let Some(path) = line.origin.as_ref().and_then(|o| o.base_path.as_ref())
            {
                sources.base_paths.insert(row, path.clone());
            }
        }
        for (name, doc) in documents.notes {
            let rev = doc.as_ref().map(|n| n.rev.clone());
            if !sources.drafts.contains(&name)
                && previous.is_some_and(|p| {
                    p.drafts.contains(&name) || p.revisions.get(&name) != Some(&rev)
                })
            {
                let tags = doc
                    .as_ref()
                    .map(|n| tags::NoteTags::parse(&n.text))
                    .unwrap_or_default();
                changed_tags.push((name.clone(), tags));
            }
            sources.revisions.insert(name, rev);
        }
        Ok(ReadingPage {
            lines: rows,
            sources,
            root_revision: n.rev.clone(),
            changed_tags,
        })
    }
    fn render_note(
        &self,
        n: &Note,
        range: std::ops::Range<usize>,
        stack: &mut Vec<(String, usize, usize)>,
        rows: &mut Vec<ReadingLine>,
        documents: &mut Documents<'_>,
    ) {
        let depth = stack.len();
        let lang = documents.buffers.presentation.unwrap_or_default();
        let first_row = rows.len();
        stack.push((n.path.clone(), range.start, range.end));
        let (source, comments) = crate::delimiters::project(&n.text);
        let mut blocks = Vec::new();
        let visible = references::scan_code(&source, Some(&mut blocks));
        let mut blocks = blocks.into_iter().peekable();
        let mut block_end = 0;
        let mut renders = figures(&source).into_iter().peekable();
        let mut tables = markdown_rows(&source).into_iter().peekable();
        let mut quotes = callouts::Quotes::default();
        let marks = visible_tasks(&n.text, &visible);
        let body_start = source.len() - properties::body(&source).len();
        let mut tags = tags::visible_tags(&source, &visible)
            .into_iter()
            .filter(|t| t.span.start >= body_start)
            .peekable();
        let defined = crate::defined_links::Defined::parse(&source);
        let links = crate::web_links::clickable(&source, &visible, &defined);
        let headings = references::outline_projected(&source, &comments, Some(links.as_slice()));
        let mut structure =
            crate::reading_layout::Structure::new(documents.buffers.strict_line_breaks);
        let mut markup = markup::Markup::parse_with_structure(
            &source[body_start..],
            body_start,
            Some(&mut structure),
        );
        markup.continued_links(&source, body_start, &n.path, links.as_slice());
        let mut links = links
            .filter(|(r, _, _)| r.start >= body_start && !source[r.clone()].contains('\n'))
            .peekable();
        // Definitions may live outside a selected heading or block. Number only
        // uses inside this particular transclusion, in first-appearance order.
        let mut notes = crate::footnotes::parse(&source, &visible);
        if depth != 0 {
            for note in &mut notes {
                note.uses
                    .retain(|(row, _)| range.contains(&(*row as usize)));
            }
            notes.retain(|note| !note.uses.is_empty());
            notes.sort_by_key(|note| note.uses[0].1.start);
        }
        let mut markers = BTreeMap::new();
        let mut hidden = std::collections::BTreeSet::new();
        if !comments.is_empty() {
            markup.hide_comments(&source, &comments);
            let mut start = 0;
            for (row, line) in source.split_inclusive('\n').enumerate() {
                let next = start + line.len();
                if line.trim().is_empty()
                    && comments
                        .get(comments.partition_point(|r| r.end <= start))
                        .is_some_and(|r| r.start < next)
                {
                    hidden.insert(row as u32);
                }
                start = next;
            }
        }
        for (i, note) in notes.iter().enumerate() {
            if !note.inline && !note.uses.is_empty() {
                hidden.extend(note.row..=note.end_row);
            }
            for (row, r) in &note.uses {
                markers.entry(*row).or_insert_with(Vec::new).push((
                    r.clone(),
                    format!("[{}]", i + 1),
                    Inline::Footnote(i),
                ));
            }
        }
        let mut titles = headings.iter().peekable();
        let html = references::block_html_comments(&visible, body_start);
        for (row, (line, masked)) in source.lines().zip(visible.lines()).enumerate() {
            let start = line.as_ptr() as usize - source.as_ptr() as usize;
            if row >= range.end {
                break;
            }
            if start < body_start {
                continue;
            }
            while tables.peek().is_some_and(|t| t.row < row) {
                tables.next();
            }
            let mut media_embed = None;
            let mut inline_pdfs = Vec::new();
            let mut tokens = markers.remove(&(row as u32)).unwrap_or_default();
            while let Some((r, _, raw)) = links.next_if(|(r, _, _)| r.start < start + line.len()) {
                if documents.expand_embeds && source[..r.start].ends_with('!') {
                    let span = r.start - 1..r.end;
                    let unescaped = source[..span.start]
                        .bytes()
                        .rev()
                        .take_while(|&b| b == b'\\')
                        .count()
                        % 2
                        == 0;
                    if !unescaped || visible.get(span.clone()) != Some(&source[span.clone()]) {
                        continue;
                    }
                    let resolved = defined.embed(span.start, &source[span.clone()]);
                    let embed = resolved.as_deref().unwrap_or(&source[span.clone()]);
                    let table = tables.peek().filter(|t| t.row == row);
                    if let Some(result) = self.pdf_embed_at(&n.path, embed, &span, table) {
                        let label = graph::inline_label(&source[r.clone()], raw);
                        tokens.push((
                            span,
                            label,
                            Inline::Link {
                                from: n.path.clone(),
                                target: if table.is_some() {
                                    references::logical(raw)
                                } else {
                                    raw.to_owned()
                                },
                            },
                        ));
                        inline_pdfs.push(result);
                        continue;
                    }
                    if let Some(result) =
                        self.audio_target(&n.path, raw)
                            .map(|p| (p, ""))
                            .or_else(|| {
                                self.video_target(&n.path, raw)
                                    .map(|p| (p, lang.text("Видео · ", "Video · ")))
                            })
                    {
                        let (file, kind) = result;
                        let label =
                            match file.and_then(|path| Ok((path, crate::MediaTime::parse(raw)?))) {
                                Ok((path, time)) => {
                                    let label = format!("▶  {kind}{path}{}", time.fragment());
                                    media_embed = Some((
                                        span.clone(),
                                        MediaEmbed::new(path, time, &source[r.clone()], raw),
                                    ));
                                    label
                                }
                                Err(message) => message,
                            };
                        tokens.push((
                            span,
                            label,
                            Inline::Link {
                                from: n.path.clone(),
                                target: raw.to_owned(),
                            },
                        ));
                        continue;
                    }
                    if let Some(Ok(picture)) = self
                        .picture_at(&n.path, embed, &span, table)
                        .or_else(|| self.canvas_picture_at(&n.path, embed, &span, table))
                    {
                        tokens.push((span, "\u{fffc}".into(), Inline::Picture(picture)));
                    }
                    continue;
                }
                if let Some(label) = markup::link_caption(&source[r.clone()], raw) {
                    if documents.expand_embeds && source[r.clone()].contains("![") {
                        for (image, picture) in self.caption_pictures(
                            &n.path,
                            &source[r.clone()],
                            raw,
                            |at, image| defined.embed(at, image),
                            &r,
                            tables.peek().filter(|t| t.row == row),
                        ) {
                            if visible.get(image.clone()) == Some(&source[image.clone()]) {
                                tokens.push((image, "\u{fffc}".into(), Inline::Picture(picture)));
                            }
                        }
                    }
                    tokens.push((
                        r,
                        label,
                        Inline::Link {
                            from: n.path.clone(),
                            target: raw.to_owned(),
                        },
                    ));
                }
            }
            while let Some(t) = tags.next_if(|t| t.span.start < start + line.len()) {
                tokens.push((
                    t.span.clone(),
                    source[t.span].to_owned(),
                    Inline::Tag(t.name),
                ));
            }
            while blocks.peek().is_some_and(|b| b.end <= row) {
                blocks.next();
            }
            if row < range.start
                || row < block_end
                || hidden.contains(&(row as u32))
                || defined.overlaps(&(start..start + line.len()))
            {
                continue;
            }
            while titles
                .peek()
                .is_some_and(|h| h.underline.unwrap_or(h.row) < row)
            {
                titles.next();
            }
            let title = titles.peek().filter(|h| h.row <= row);
            if title.is_some_and(|h| h.underline == Some(row)) {
                continue;
            }
            if rows.len() >= 5000 {
                truncate_page(rows, row, depth, lang);
                break;
            }
            let block = blocks.next_if(|b| b.start == row && b.end <= range.end);
            let quote = quotes.parse(line, rows.len(), block.is_some());
            while renders.peek().is_some_and(|f| f.first < row) {
                renders.next();
            }
            let mut diagram = None;
            let mut formula_block = None;
            while let Some(f) = renders.next_if(|f| f.first == row) {
                if f.last >= range.end {
                    continue;
                }
                if f.figure.kind == FigureKind::Mermaid {
                    diagram = Some(f.figure);
                    continue;
                }
                if f.last > row {
                    formula_block = Some(f);
                    break;
                }
                tokens.push((
                    f.range.clone(),
                    source[f.range].to_owned(),
                    Inline::Formula(f.figure),
                ));
            }
            if let Some(f) = formula_block {
                block_end = f.last + 1;
                let text = source[f.range.clone()].to_owned();
                rows.push(ReadingLine {
                    source_row: row as u32,
                    source_map: vec![(0..text.len(), f.range.start)],
                    spans: vec![(0..text.len(), Inline::Formula(f.figure))],
                    text,
                    depth,
                    parent_callout: quote.parent,
                    ..Default::default()
                });
                continue;
            }
            if let Some(block) = block {
                block_end = block.end;
                let first = rows.len();
                if let Some(at) = append_block(&n.path, &source, start, rows, block, depth, diagram)
                {
                    truncate_page(rows, at, depth, lang);
                }
                for l in &mut rows[first..] {
                    l.parent_callout = quote.parent
                }
                continue;
            }
            // Preserve surrounding text and source offsets. A standalone PDF
            // takes the existing single-card path below and never runs this closure.
            let parent = quote.parent;
            let append_pdfs = |rows: &mut Vec<ReadingLine>| {
                for result in inline_pdfs {
                    if rows.len() >= 5000 {
                        truncate_page(rows, row, depth, lang);
                        break;
                    }
                    let (pdf, text) = match result {
                        Ok(pdf) => (Some(pdf), String::new()),
                        Err(message) => (None, message),
                    };
                    rows.push(ReadingLine {
                        pdf_initial: pdf.as_ref().map(|p| p.page),
                        pdf,
                        text,
                        source_row: row as u32,
                        depth,
                        parent_callout: parent,
                        ..Default::default()
                    });
                }
            };
            if let Some(table) = tables.next_if(|t| t.row == row) {
                if !table.divider() {
                    let mut rendered = markdown_rows::render(&source, table, depth, tokens);
                    rendered.parent_callout = quote.parent;
                    rows.push(rendered);
                    append_pdfs(rows);
                }
                continue;
            }
            // Recognize a standalone embed before rendering its block ID.
            // Keep the full source for tasks, title offsets and source mapping.
            let suffix =
                references::block_suffix(&n.text[start..start + line.len()], masked, start, &html);
            let content_end = suffix
                .as_ref()
                .map_or(line.len(), |r| r.start.max(quote.prefix));
            let original = line[quote.prefix..content_end].trim();
            let at = start + line.len() - line[quote.prefix..].trim_start().len();
            let projected_embed = defined.embed(at, original);
            let standalone = projected_embed.as_deref().unwrap_or(original);
            if documents.expand_embeds
                && quote.header.is_none()
                && masked == line
                && let Some(embed) = standalone.strip_prefix('!')
                && let Some((span, _, target)) = graph::visible_links(embed, embed).next()
                && span == (0..embed.len())
                && let Some(base) = crate::bases::Embed::file(&n.path, target)
            {
                rows.push(ReadingLine {
                    base: Some(base),
                    text: original.into(),
                    source_row: row as u32,
                    depth,
                    parent_callout: quote.parent,
                    ..Default::default()
                });
                continue;
            }
            if documents.expand_embeds
                && quote.header.is_none()
                && masked == line
                && let Some(embed) = standalone.strip_prefix('!')
                && let Some((span, _, target)) = graph::visible_links(embed, embed).next()
                && span == (0..embed.len())
                && let Some(result) = self.canvas_picture(&n.path, embed, target)
            {
                let (canvas, text) = match result {
                    Ok(pic) => (Some(pic), original.to_owned()),
                    Err(error) => (None, error),
                };
                rows.push(ReadingLine {
                    canvas,
                    spans: vec![(
                        0..text.len(),
                        Inline::Link {
                            from: n.path.clone(),
                            target: target.to_owned(),
                        },
                    )],
                    text,
                    source_row: row as u32,
                    depth,
                    parent_callout: quote.parent,
                    ..Default::default()
                });
                continue;
            }
            if documents.expand_embeds
                && quote.header.is_none()
                && masked == line
                && let Some(result) = self.pdf_embed(&n.path, standalone)
            {
                let (pdf, text) = match result {
                    Ok(p) => (Some(p), String::new()),
                    Err(e) => (None, e),
                };
                rows.push(ReadingLine {
                    pdf_initial: pdf.as_ref().map(|t| t.page),
                    pdf,
                    text,
                    source_row: row as u32,
                    depth,
                    parent_callout: quote.parent,
                    ..Default::default()
                });
                continue;
            }
            if documents.expand_embeds
                && quote.header.is_none()
                && masked == line
                && let Some(result) = self.picture(&n.path, standalone)
            {
                let (picture, text) = match result {
                    Ok(p) => (Some(p), String::new()),
                    Err(e) => (None, e),
                };
                rows.push(ReadingLine {
                    picture,
                    text,
                    source_row: row as u32,
                    depth,
                    parent_callout: quote.parent,
                    ..Default::default()
                });
                continue;
            }
            if documents.expand_embeds
                && quote.header.is_none()
                && let Some(embed) = projected_embed
                    .as_deref()
                    .unwrap_or_else(|| masked[quote.prefix..content_end].trim())
                    .strip_prefix('!')
                && let Some((span, _, target)) = graph::visible_links(embed, embed).next()
                && span == (0..embed.len())
                && !target.contains(['[', ']'])
                && let candidates = self.link_targets(&n.path, target)
                && let Some(p) = candidates.first().cloned()
            {
                let short = target.split('|').next().unwrap();
                if candidates.len() > 1 {
                    let text = format!(
                        "{} · {short}",
                        lang.text("Несколько заметок", "Multiple notes")
                    );
                    rows.push(ReadingLine {
                        origin: None,
                        source_map: Vec::new(),
                        layout: Default::default(),
                        canvas: None,
                        base: None,
                        media: None,
                        pdf: None,
                        pdf_initial: None,
                        picture: None,
                        parent_callout: quote.parent,
                        callout: None,
                        code: None,
                        table: None,
                        source_row: row as u32,
                        spans: vec![(
                            0..text.len(),
                            Inline::Link {
                                from: n.path.clone(),
                                target: target.to_owned(),
                            },
                        )],
                        text,
                        task: None,
                        depth,
                        formats: vec![],
                        heading: false,
                        embed_warning: true,
                        heading_level: 0,
                    });
                    continue;
                }
                let fragment = short.contains('#');
                let child = documents.child(self, &p);
                let mut fragment_error = None;
                let selection = if fragment {
                    child.as_ref().and_then(|c| {
                        match crate::resolve_fragment(&c.text, target).into_range(lang) {
                            Ok(rows) => Some(rows),
                            Err(reason) => {
                                fragment_error = Some(reason);
                                None
                            }
                        }
                    })
                } else {
                    Some(0..usize::MAX)
                };
                let recursive = depth >= 6
                    || selection.as_ref().is_some_and(|r| {
                        stack.iter().any(|(path, start, end)| {
                            path == &p && *start == r.start && *end == r.end
                        })
                    });
                let label = graph::inline_label(embed, target);
                let label = if label.is_empty() {
                    link_label(target)
                } else {
                    label
                };
                let text = if recursive {
                    format!("↻ {label}")
                } else if child.is_none() {
                    format!(
                        "{} · {label}",
                        lang.text("Не удалось прочитать", "Could not read")
                    )
                } else if let Some(reason) = fragment_error {
                    format!("{reason} · {label}")
                } else {
                    label
                };
                rows.push(ReadingLine {
                    origin: None,
                    source_map: Vec::new(),
                    layout: Default::default(),
                    canvas: None,
                    base: None,
                    media: None,
                    pdf: None,
                    pdf_initial: None,
                    picture: None,
                    parent_callout: quote.parent,
                    callout: None,
                    code: None,
                    table: None,
                    source_row: row as u32,
                    spans: vec![(
                        0..text.len(),
                        Inline::Link {
                            from: n.path.clone(),
                            target: target.to_owned(),
                        },
                    )],
                    text,
                    task: None,
                    depth,
                    formats: vec![],
                    heading: false,
                    heading_level: 0,
                    embed_warning: recursive || child.is_none() || selection.is_none(),
                });
                if !recursive && let (Some(child), Some(selection)) = (child, selection) {
                    let first = rows.len();
                    self.render_note(&child, selection, stack, rows, documents);
                    for l in &mut rows[first..] {
                        if l.parent_callout.is_none() {
                            l.parent_callout = quote.parent
                        }
                    }
                }
                continue;
            }
            let task = marks.get(&row).map(|&(_, done)| Task {
                path: n.path.clone(),
                rev: n.rev.clone(),
                checked_mark: line.as_bytes()[marks[&row].0] as char,
                row: row as u32,
                done,
            });
            let heading_level = title.map_or(0, |h| h.level);
            let heading = heading_level > 0;
            let blank = line.trim().is_empty();
            let atx = title.filter(|h| h.underline.is_none());
            let (prefix, cursor) = if let Some(&(col, done)) = marks.get(&row) {
                (
                    if done { "☑  " } else { "☐  " }.to_owned(),
                    line.len() - line[col + 2..].trim_start().len(),
                )
            } else if atx.is_some() {
                (
                    String::new(),
                    line.len() - line.trim_start().trim_start_matches('#').trim_start().len(),
                )
            } else {
                (quote.fallback, quote.prefix)
            };
            let line = if let Some(h) = atx {
                line.get(..cursor + h.source_title.len()).unwrap_or(line)
            } else {
                line
            };
            let line = if let Some(id) = suffix
                && id.end <= line.len()
                && id.start >= cursor
            {
                &line[..line[..id.start].trim_end().len().max(cursor)]
            } else {
                line
            };
            let media = media_embed.and_then(|(span, path)| {
                let body = &line[cursor..];
                let first = start + cursor + body.len() - body.trim_start().len();
                (quote.header.is_none()
                    && !heading
                    && task.is_none()
                    && span.start == first
                    && span.end == first + body.trim().len())
                .then_some(path)
            });
            let output = markup.render(&line[cursor..], start + cursor, prefix, tokens);
            rows.push(ReadingLine {
                origin: None,
                source_map: output.source_map,
                layout: crate::ReadingLayout {
                    paragraph_gap_rows: u32::from(blank),
                    link_break: markup.link_continues(start + line.len()),
                    heading_rows: title
                        .map(|h| (h.row as u32, (h.underline.unwrap_or(h.row) + 1) as u32)),
                    ..Default::default()
                },
                canvas: None,
                base: None,
                media,
                pdf: None,
                pdf_initial: None,
                picture: None,
                parent_callout: quote.parent,
                callout: quote.header,
                code: None,
                table: None,
                source_row: row as u32,
                text: output.text,
                spans: output.spans,
                formats: output.formats,
                task,
                depth,
                heading,
                heading_level,
                embed_warning: false,
            });
            append_pdfs(rows);
        }
        structure.apply(&source, rows, first_row, depth);
        let folding = documents.buffers.folding;
        if folding.indents {
            let indents = crate::indent_folds::projected(&source, &n.text, folding.tab_size);
            crate::reading_layout::plain_indents(rows, first_row, depth, &indents);
        }
        crate::reading_layout::paragraph_gaps(&mut rows[first_row..], depth);
        if folding.headings {
            crate::reading_layout::sections(rows, first_row, depth);
        }
        if !folding.indents {
            for line in &mut rows[first_row..] {
                if line.depth == depth && line.layout.list_depth > 0 && line.code.is_none() {
                    line.layout.fold_end = None;
                }
            }
        }
        // Some syntactically valid uses are consumed by a block renderer.
        // Never offer a return link to a row with no rendered reference.
        let mut rendered = vec![Vec::new(); notes.len()];
        if !notes.is_empty() {
            for line in rows[first_row..].iter().filter(|r| r.depth == depth) {
                for (_, action) in &line.spans {
                    if let Inline::Footnote(i) = action {
                        rendered[*i].push(line.source_row);
                    }
                }
            }
        }
        for (i, note) in notes.into_iter().enumerate() {
            if rows.len() >= 5000 {
                break;
            }
            let uses = &rendered[i];
            if uses.is_empty() {
                continue;
            }
            crate::footnotes::Explanation {
                from: &n.path,
                source: &source,
                document: &defined,
                depth,
            }
            .append(rows, &note, i, uses);
        }
        // Children stamp their own source first, including recursively
        // embedded fragments. Excerpts do not carry actionable row numbers.
        if documents.expand_embeds && rows.len() > first_row {
            // The Arc identity distinguishes repeated instances of the same revision.
            let origin = std::sync::Arc::new(ReadingOrigin {
                path: n.path.clone(),
                revision: n.rev.clone(),
                base_path: rows[first_row..]
                    .iter()
                    .any(|r| r.origin.is_none() && r.base.is_some())
                    .then(|| stack.iter().map(|(p, _, _)| p.clone()).collect()),
            });
            for row in &mut rows[first_row..] {
                if row.origin.is_none() {
                    row.origin = Some(origin.clone())
                }
            }
        }
        stack.pop();
    }
}
