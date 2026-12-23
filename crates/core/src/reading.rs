use super::*;
use std::collections::BTreeMap;
use std::rc::Rc;
#[path = "reading_live.rs"]
mod live_cards;
pub use live_cards::{LiveAsset, LiveCard, LiveLink, LiveNotes, LiveRow};

#[derive(Default)]
pub struct ReadingSources {
    revisions: BTreeMap<String, Option<String>>,
    drafts: std::collections::BTreeSet<String>,
}

// Capture cheap immutable snapshots. Only expand the text of notes that
// were actually reached via an unambiguous link in this vault.
#[derive(Default)]
pub struct ReadingBuffers(BTreeMap<String, Buffer>);
struct Buffer {
    bom: bool,
    crlf: bool,
    saved: String,
    text: Box<dyn Fn() -> String + Send + Sync>,
}
impl ReadingBuffers {
    pub fn insert(&mut self, note: &Note, text: impl Fn() -> String + Send + Sync + 'static) {
        self.0.insert(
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
        let b = self.0.get(path)?;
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

pub struct ReadingPage {
    pub lines: Vec<ReadingLine>,
    pub sources: ReadingSources,
    pub root_revision: String,
    pub changed_tags: Vec<(String, tags::NoteTags)>,
}

impl ReadingSources {
    pub fn is_empty(&self) -> bool {
        self.revisions.is_empty()
    }
    pub fn contains(&self, path: &str) -> bool {
        self.revisions.contains_key(path)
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
                if let Some(note) = self.buffers.draft(v, path) {
                    self.drafts.insert(path.to_owned());
                    note.ok().map(Rc::new)
                } else {
                    v.read(path).ok().map(Rc::new)
                }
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
#[derive(Default)]
pub struct ReadingLine {
    pub table: Option<ReadingRow>,
    pub embed_warning: bool,
    pub base: Option<crate::bases::Embed>,
    pub pdf: Option<PdfTarget>,
    pub picture: Option<Picture>,
    pub parent_callout: Option<usize>,
    pub callout: Option<Callout>,
    pub code: Option<CodeLine>,
    pub source_row: u32,
    pub text: String,
    pub spans: Vec<(std::ops::Range<usize>, Inline)>,
    pub task: Option<Task>,
    pub depth: usize,
    pub formats: Vec<(std::ops::Range<usize>, Format)>,
    pub heading: bool,
    pub heading_level: usize,
}

fn append_block(
    from: &str,
    rows: &mut Vec<ReadingLine>,
    block: references::Block,
    depth: usize,
    diagram: Option<Figure>,
) {
    let mut header = Some(CodeHeader {
        diagram,
        source_row: block.start as u32,
        language: block.language,
        contents: block.text.as_str().into(),
    });
    let mut lines = block.text.lines().peekable();
    let mut row = if block.text.is_empty() {
        block.start
    } else {
        block.content_start
    };
    loop {
        if rows.len() >= 5000 {
            truncate_page(rows, row, depth);
            return;
        }
        let text = lines.next().unwrap_or("").to_string();
        let last = lines.peek().is_none();
        rows.push(ReadingLine {
            source_row: row as u32,
            text,
            base: header.as_ref().filter(|h| h.language == "base").map(|h| {
                crate::bases::Embed::Block {
                    from: from.into(),
                    source: h.contents.clone(),
                }
            }),
            code: Some(CodeLine {
                header: header.take(),
                last,
            }),
            depth,
            ..Default::default()
        });
        if last {
            break;
        }
        row += 1;
    }
}

fn truncate_page(rows: &mut Vec<ReadingLine>, row: usize, depth: usize) {
    if rows.len() == 5000 {
        rows.push(ReadingLine {
            source_row: row as u32,
            text: "Продолжение доступно в исходнике".into(),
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
fn checkbox(line: &str) -> Option<(usize, bool)> {
    static TASK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*(?:>\s*)*(?:[-*+]|\d+[.)])\s+\[([ xX])\](?:\s|$)").unwrap()
    });
    let m = TASK.captures(line)?.get(1)?;
    Some((m.start(), m.as_str() != " "))
}
pub(super) fn tasks(text: &str) -> BTreeMap<usize, (usize, bool)> {
    visible_tasks(text, &references::mask_code(text))
}
pub(super) fn visible_tasks(text: &str, filtered: &str) -> BTreeMap<usize, (usize, bool)> {
    let mut out = BTreeMap::new();
    for (row, (line, visible)) in text
        .lines()
        .zip(filtered.lines())
        .enumerate()
        .skip(yaml_end(text))
    {
        if let Some(mark) = checkbox(line)
            && checkbox(visible) == Some(mark)
        {
            out.insert(row, mark);
        }
    }
    out
}
impl Vault {
    pub fn toggle_task(&self, task: &Task) -> Result<Task> {
        let mut n = self.read(&task.path)?;
        if n.rev != task.rev {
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
        let rev = self.save(&n.path, &task.rev, &n.text)?;
        Ok(Task {
            rev,
            done: !done,
            ..task.clone()
        })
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
    pub(crate) fn preview_lines(&self, note: Note) -> Vec<ReadingLine> {
        let n = Rc::new(note);
        let buffers = ReadingBuffers::default();
        let mut documents = Documents::new(n.clone(), &buffers);
        documents.expand_embeds = false;
        let mut rows = vec![];
        self.render_note(&n, 0..usize::MAX, &mut vec![], &mut rows, &mut documents);
        for line in &mut rows {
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
        stack.push((n.path.clone(), range.start, range.end));
        let mut blocks = Vec::new();
        let visible = references::scan_code(&n.text, Some(&mut blocks));
        let mut blocks = blocks.into_iter().peekable();
        let mut block_end = 0;
        let mut renders = figures(&n.text).into_iter().peekable();
        let mut tables = markdown_rows(&n.text).into_iter().peekable();
        let mut quotes = callouts::Quotes::default();
        let marks = visible_tasks(&n.text, &visible);
        let body_start = n.text.len() - properties::body(&n.text).len();
        let mut tags = tags::visible_tags(&n.text, &visible)
            .into_iter()
            .filter(|t| t.span.start >= body_start)
            .peekable();
        let mut links = graph::visible_links(&n.text, &visible)
            .filter(|(r, _, _)| r.start >= body_start)
            .peekable();
        let mut markup = markup::Markup::parse(&n.text[body_start..], body_start);
        let notes = if depth == 0 {
            crate::footnotes::parse(&n.text, &visible)
        } else {
            vec![]
        };
        let mut markers = BTreeMap::new();
        let mut hidden = std::collections::BTreeSet::new();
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
        let headings = outline(&n.text);
        let mut titles = headings.iter().peekable();
        for (row, (line, masked)) in n.text.lines().zip(visible.lines()).enumerate() {
            let start = line.as_ptr() as usize - n.text.as_ptr() as usize;
            if row >= range.end {
                break;
            }
            if start < body_start {
                continue;
            }
            while tables.peek().is_some_and(|t| t.row < row) {
                tables.next();
            }
            let mut tokens = markers.remove(&(row as u32)).unwrap_or_default();
            while let Some((r, _, raw)) = links.next_if(|(r, _, _)| r.start < start + line.len()) {
                if documents.expand_embeds && n.text[..r.start].ends_with('!') {
                    let span = r.start - 1..r.end;
                    if !n.text[..span.start].ends_with('\\')
                        && visible.get(span.clone()) == Some(&n.text[span.clone()])
                        && let Some(Ok(path)) = self.audio_target(&n.path, raw)
                    {
                        tokens.push((
                            span,
                            format!("▶  {path}"),
                            Inline::Link {
                                from: n.path.clone(),
                                target: raw.to_owned(),
                            },
                        ));
                        continue;
                    }
                    if !n.text[..span.start].ends_with('\\')
                        && visible.get(span.clone()) == Some(&n.text[span.clone()])
                        && let Some(Ok(picture)) = self.picture_at(
                            &n.path,
                            &n.text[span.clone()],
                            &span,
                            tables.peek().filter(|t| t.row == row),
                        )
                    {
                        tokens.push((span, "\u{fffc}".into(), Inline::Picture(picture)));
                    }
                    continue;
                }
                if (raw.contains("://") && crate::web::address(raw).is_err())
                    || raw.starts_with("mailto:")
                {
                    continue;
                }
                let label = graph::inline_label(&n.text[r.clone()], raw);
                if !label.is_empty() {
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
                    n.text[t.span].to_owned(),
                    Inline::Tag(t.name),
                ));
            }
            while blocks.peek().is_some_and(|b| b.end <= row) {
                blocks.next();
            }
            if row < range.start || row < block_end || hidden.contains(&(row as u32)) {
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
                truncate_page(rows, row, depth);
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
                    n.text[f.range].to_owned(),
                    Inline::Formula(f.figure),
                ));
            }
            if let Some(f) = formula_block {
                block_end = f.last + 1;
                let text = n.text[f.range].to_owned();
                rows.push(ReadingLine {
                    source_row: row as u32,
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
                append_block(&n.path, rows, block, depth, diagram);
                for l in &mut rows[first..] {
                    l.parent_callout = quote.parent
                }
                continue;
            }
            if let Some(table) = tables.next_if(|t| t.row == row) {
                if !table.divider() {
                    rows.push(markdown_rows::render(&n.text, table, depth, tokens));
                }
                continue;
            }
            if documents.expand_embeds
                && quote.header.is_none()
                && masked == line
                && let Some(embed) = line[quote.prefix..].trim().strip_prefix('!')
                && let Some((span, _, target)) = graph::visible_links(embed, embed).next()
                && span == (0..embed.len())
                && let Some(base) = crate::bases::Embed::file(&n.path, target)
            {
                rows.push(ReadingLine {
                    base: Some(base),
                    text: line[quote.prefix..].trim().into(),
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
                && let Some(embed) = line[quote.prefix..].trim().strip_prefix('!')
                && let Some((span, _, target)) = graph::visible_links(embed, embed).next()
                && span == (0..embed.len())
                && let Some(result) = self.pdf_target(&n.path, target)
            {
                let (pdf, text) = match result {
                    Ok(p) => (Some(p), String::new()),
                    Err(e) => (None, e),
                };
                rows.push(ReadingLine {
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
                && let Some(result) = self.picture(&n.path, line[quote.prefix..].trim())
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
                && let Some(embed) = masked[quote.prefix..].trim().strip_prefix('!')
                && let Some((span, _, target)) = graph::visible_links(embed, embed).next()
                && span == (0..embed.len())
                && !target.contains(['[', ']'])
                && let candidates = self.link_targets(&n.path, target)
                && let Some(p) = candidates.first().cloned()
            {
                let short = target.split('|').next().unwrap();
                if candidates.len() > 1 {
                    let text = format!("Несколько заметок · {short}");
                    rows.push(ReadingLine {
                        base: None,
                        pdf: None,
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
                let selection = if fragment {
                    child
                        .as_ref()
                        .and_then(|c| references::fragment_range(&c.text, target))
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
                    format!("Не удалось прочитать · {label}")
                } else if selection.is_none() {
                    format!("Фрагмент не найден · {label}")
                } else {
                    label
                };
                rows.push(ReadingLine {
                    base: None,
                    pdf: None,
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
            let line = if let Some(id) = references::block_id(masked)
                && let Some(prefix) = line.trim_end().strip_suffix(id)
                && prefix.trim_end().len() >= cursor
            {
                prefix.trim_end()
            } else {
                line
            };
            let output = markup.render(&line[cursor..], start + cursor, prefix, tokens);
            rows.push(ReadingLine {
                base: None,
                pdf: None,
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
            })
        }
        for (i, note) in notes.into_iter().enumerate() {
            if note.uses.is_empty() || rows.len() >= 5000 {
                break;
            }
            let mut text = format!(
                "{}. {}",
                i + 1,
                n.text[note.body]
                    .lines()
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            let mut spans = vec![];
            for (index, (row, _)) in note.uses.iter().enumerate() {
                text.push_str("  ");
                let start = text.len();
                text.push('↩');
                if note.uses.len() > 1 {
                    text.push_str(&(index + 1).to_string())
                }
                spans.push((start..text.len(), Inline::Return(i, *row)));
            }
            rows.push(ReadingLine {
                source_row: note.row,
                text,
                spans,
                ..Default::default()
            });
        }
        stack.pop();
    }
}
