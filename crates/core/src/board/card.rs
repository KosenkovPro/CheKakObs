use crate::{Format, Inline, ReadingLine, graph, markup::Markup, reading, references};

use std::{
    ops::{Deref, Range},
    sync::Arc,
};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteExcerpt {
    pub depth: usize,
    pub path: String,
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_block: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    /// Insert the excerpt before this document slot in the same row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_slot: Option<usize>,
    pub start_byte: usize,
    pub end_byte: usize,
    pub truncated: bool,
}

pub(super) struct CellPosition {
    pub column: usize,
    pub before_slot: usize,
}

pub(super) type Request = (usize, String, String, Option<CellPosition>);

pub struct CardPreview {
    pub line: ReadingLine,
    pub embedded_note: Option<String>,
    pub excerpts: Vec<NoteExcerpt>,
    pub(super) requested: Vec<Request>,
    pub truncated: bool,
    pub blocks: Vec<CardBlock>,
    pub tasks: super::CardTasks,
    pub note_tasks: Vec<(usize, crate::Task)>,
    pub fold_source: Option<[u8; 32]>,
}
impl CardPreview {
    /// Excerpts are ordered by opening offset, parents before children.
    pub fn excerpt_at(&self, range: &Range<usize>) -> Option<&NoteExcerpt> {
        self.excerpts
            .iter()
            .rev()
            .find(|e| e.start_byte <= range.start && range.end <= e.end_byte)
    }

    pub fn cell_at(&self, range: &Range<usize>) -> Option<&NoteExcerpt> {
        self.excerpts.iter().rev().find(|e| {
            e.table_block.is_some() && e.start_byte <= range.start && range.end <= e.end_byte
        })
    }

    /// Keep original block indices so nested folds and actions remain stable.
    pub fn visible_blocks(&self) -> impl Iterator<Item = (usize, &CardBlock)> {
        let mut hidden = None;
        let mut until = 0;
        self.blocks.iter().enumerate().filter(move |(i, block)| {
            if *i < until {
                return false;
            }
            if let Some(root) = hidden
                && block.parent.is_some_and(|p| p >= root)
            {
                return false;
            }
            if block.range_folded {
                until = block.fold_end;
            }
            hidden =
                matches!(&block.style,CardStyle::Callout(c) if c.fold==Some(true)).then_some(*i);
            true
        })
    }

    pub fn visible_spans(&self) -> impl Iterator<Item = (&Range<usize>, &Inline)> {
        self.visible_objects(Some)
    }

    fn visible_objects<'a, T: 'a>(
        &'a self,
        select: impl Fn(&'a Inline) -> Option<&'a T> + 'a,
    ) -> impl Iterator<Item = (&'a Range<usize>, &'a T)> {
        let mut blocks = self.visible_blocks().peekable();
        self.spans.iter().filter_map(move |(range, action)| {
            let value = select(action)?;
            if self.blocks.is_empty() {
                return Some((range, value));
            }
            while blocks.next_if(|(_, b)| b.text.end <= range.start).is_some() {}
            blocks
                .peek()
                .is_some_and(|(_, b)| b.text.contains(&range.start))
                .then_some((range, value))
        })
    }

    pub fn visible_figures(&self) -> impl Iterator<Item = (&Range<usize>, &crate::Figure)> {
        self.visible_objects(|action| match action {
            Inline::Formula(f) => Some(f),
            _ => None,
        })
    }

    pub fn visible_picture_spans(&self) -> impl Iterator<Item = (&Range<usize>, &crate::Picture)> {
        self.visible_objects(|action| match action {
            Inline::Picture(pic) => Some(pic),
            _ => None,
        })
    }

    pub fn visible_pictures(&self) -> impl Iterator<Item = &crate::Picture> {
        self.visible_picture_spans().map(|(_, pic)| pic)
    }
}
impl Deref for CardPreview {
    type Target = ReadingLine;
    fn deref(&self) -> &ReadingLine {
        &self.line
    }
}
impl From<ReadingLine> for CardPreview {
    fn from(line: ReadingLine) -> Self {
        Self {
            line,
            embedded_note: None,
            excerpts: Vec::new(),
            requested: Vec::new(),
            truncated: false,
            blocks: vec![],
            note_tasks: Vec::new(),
            tasks: Default::default(),
            fold_source: None,
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub enum CardObject {
    Pdf(crate::PdfTarget),
    Base(crate::bases::Embed),
    InlineBase {
        definition: crate::bases::Embed,
        revision: String,
    },
}

impl CardObject {
    pub fn base_definition(&self) -> Option<&crate::bases::Embed> {
        match self {
            Self::Pdf(_) => None,
            Self::Base(def)
            | Self::InlineBase {
                definition: def, ..
            } => Some(def),
        }
    }
}

// Use the same complete-fence rules as Live Preview. Only attach a query
// when the actual rendered code and the parsed definition agree verbatim.
pub(super) fn render_sourced(
    vault: &crate::Vault,
    from: &str,
    raw: &str,
    truncated: bool,
    revision: Option<&str>,
) -> CardPreview {
    let mut preview = render_with(Some(vault), from, raw, truncated);
    let Some(revision) = revision.filter(|r| !r.is_empty()) else {
        return preview;
    };
    if !preview.blocks.iter().any(|b| matches!(&b.style, CardStyle::Code(c) if c.info.language.as_ref()=="base" && !c.partial)) {
        return preview;
    }
    let blocks = crate::bases::live_bases(raw);
    for block in &mut preview.blocks {
        let CardStyle::Code(code) = &mut block.style else {
            continue;
        };
        if code.partial || !code.info.fenced || code.info.language.as_ref() != "base" {
            continue;
        }
        let Some(base) = blocks
            .iter()
            .find(|b| b.first == code.info.start as usize && b.is_inline())
        else {
            continue;
        };
        let definition = base.bind(from);
        if matches!(&definition, crate::bases::Embed::Block { source, .. } if source == &code.info.contents)
        {
            code.base_source = Some(false);
            block.objects.push(CardObject::InlineBase {
                definition,
                revision: revision.to_owned(),
            });
        }
    }
    preview
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardFold {
    List,
    Heading(usize),
    Callout(Arc<str>),
}

pub struct CardBlock {
    pub objects: Vec<CardObject>,
    pub text: Range<usize>,
    pub style: CardStyle,
    pub parent: Option<usize>,
    /// Bytes reserved for text-only markers in the searchable preview.
    pub marker: usize,
    /// Ordinary quotes use themed borders. Callouts own their frame instead.
    pub quote_depth: usize,
    pub list_depth: usize,
    pub list_marker: Option<crate::ListMarker>,
    /// Exclusive end in blocks, zero for leaf items and other rows.
    pub(super) fold_end: usize,
    pub(super) range_folded: bool,
}
pub struct CardCode {
    pub info: crate::LiveCode,
    pub folded: bool,
    pub partial: bool,
    /// Some only for complete, revision-bound Bases fences.
    pub base_source: Option<bool>,
}
impl CardCode {
    pub fn foldable(&self) -> bool {
        !self.info.diagram && self.info.contents.trim_end_matches('\n').contains('\n')
    }
}
impl CardBlock {
    pub fn visible_objects(&self) -> &[CardObject] {
        if matches!(&self.style, CardStyle::Callout(c) if c.fold == Some(true))
            || matches!(&self.style, CardStyle::Code(c) if c.folded || c.base_source == Some(true))
        {
            &[]
        } else {
            &self.objects
        }
    }

    pub fn displayed<'a>(&self, text: &'a str) -> &'a str {
        let body = &text[self.text.clone()];
        if matches!(&self.style,CardStyle::Code(c) if c.folded) {
            body.lines().next().unwrap_or("")
        } else {
            body
        }
    }
    pub fn list_fold(&self) -> Option<bool> {
        (self.fold_end != 0 && self.list_depth > 0).then_some(self.range_folded)
    }

    pub fn fold_control(&self) -> Option<(CardFold, bool)> {
        if let Some(closed) = self.list_fold() {
            return Some((CardFold::List, closed));
        }
        match &self.style {
            CardStyle::Heading(level) if self.fold_end != 0 => {
                Some((CardFold::Heading(*level), self.range_folded))
            }
            CardStyle::Callout(c) => Some((CardFold::Callout(c.identifier.clone()), c.fold?)),
            _ => None,
        }
    }

    pub fn hides_later_block(&self, index: usize) -> bool {
        self.range_folded && index < self.fold_end
    }

    pub fn set_fold(&mut self, closed: bool) -> bool {
        match &mut self.style {
            CardStyle::Code(c) if c.foldable() => c.folded = closed,
            CardStyle::Callout(c) if c.fold.is_some() => c.fold = Some(closed),
            _ if self.fold_end != 0 => self.range_folded = closed,
            _ => return false,
        }
        true
    }
}
pub enum CardStyle {
    Paragraph,
    Illustrated,
    Callout(crate::Callout),
    Task {
        line: usize,
        done: bool,
    },
    Heading(usize),
    Code(Box<CardCode>),
    Table {
        header: bool,
        alternate: bool,
        align: Arc<[crate::ColumnAlignment]>,
        cells: Vec<Range<usize>>,
        object_columns: Vec<usize>,
    },
}

fn finish_ranges(
    pending: &mut Vec<(usize, usize)>,
    at: usize,
    blocks: &mut [CardBlock],
    text: &str,
) {
    while pending.last().is_some_and(|(_, until)| *until <= at) {
        let (index, _) = pending.pop().unwrap();
        let mut end = blocks.len();
        while end > index + 1 && text[blocks[end - 1].text.clone()].trim().is_empty() {
            end -= 1;
        }
        if end > index + 1 {
            blocks[index].fold_end = end;
        }
    }
}

fn push_block(
    blocks: &mut Vec<CardBlock>,
    text: Range<usize>,
    style: CardStyle,
    parent: Option<usize>,
    marker: usize,
    quote_depth: usize,
    list: (usize, Option<crate::ListMarker>),
) {
    if list.0 == 0
        && quote_depth == 0
        && parent.is_none()
        && matches!(style, CardStyle::Paragraph)
        && let Some(CardBlock {
            text: previous,
            style: CardStyle::Paragraph,
            parent: None,
            quote_depth: 0,
            list_depth: 0,
            ..
        }) = blocks.last_mut()
    {
        previous.end = text.end;
    } else {
        blocks.push(CardBlock {
            objects: Vec::new(),
            text,
            style,
            parent,
            marker,
            quote_depth,
            list_depth: list.0,
            list_marker: list.1,
            fold_end: 0,
            range_folded: false,
        });
    }
}

// Keep ranges in the displayed UTF-8 string. A card is a read-only excerpt:
// no task revision, transclusion, query execution or file access here.
#[cfg(test)]
fn render(from: &str, raw: &str) -> CardPreview {
    render_with(None, from, raw, false)
}

enum Embedded {
    Note,
    Object(CardObject),
    Label,
}

/// Resolve mixed embeds without opening any file or starting a decoder.
/// Keep the original address for the same navigation as an ordinary link.
fn attachment_label(
    v: &crate::Vault,
    from: &str,
    source: &str,
    target: &str,
) -> Option<(String, Embedded)> {
    use crate::FileTarget;
    let address = references::address(target);
    if address.starts_with("//") || references::path_part(target).contains(':') {
        return None;
    }
    let Some(file) = v.file_target(from, target) else {
        // Keep note embeds as links. Reading another note here would bypass
        // the board's file and fragment budgets and the file-card watcher.
        let path = v.resolve(from, target)?;
        let caption = graph::inline_label(source, target);
        let title = if caption.trim().is_empty() {
            path.rsplit('/').next().unwrap_or(&path)
        } else {
            caption.trim()
        };
        return Some((format!("↳ {title}"), Embedded::Note));
    };
    let (path, prefix, embedded) = match file.ok()? {
        FileTarget::Base(path) => {
            let name = crate::bases::view_fragment(target).ok()?;
            let def = crate::bases::Embed::File {
                from: from.into(),
                link: target.into(),
            };
            (
                path,
                name.map_or_else(|| "Bases".into(), |view| format!("Bases · {view}")),
                Embedded::Object(CardObject::Base(def)),
            )
        }
        FileTarget::Pdf(pdf) => (
            pdf.path.clone(),
            format!("PDF · {}", pdf.page),
            Embedded::Object(CardObject::Pdf(pdf)),
        ),
        FileTarget::Audio(path, time) | FileTarget::Video(path, time) => {
            if let Some((_, part)) = address.split_once('#')
                && !part.is_empty()
                && (!part.starts_with("t=") || part.contains(['#', '&']))
            {
                return None;
            }
            let prefix = if address.contains("#t=") {
                format!("▶ {}", time.segment_label())
            } else {
                "▶".to_owned()
            };
            (path, prefix, Embedded::Label)
        }
        _ => return None,
    };
    let caption = crate::MediaEmbed::new(path, Default::default(), source, target);
    let name = caption
        .caption
        .as_deref()
        .unwrap_or_else(|| caption.path.rsplit('/').next().unwrap_or(&caption.path));
    Some((format!("{prefix} · {name}"), embedded))
}

pub(super) fn render_with(
    vault: Option<&crate::Vault>,
    from: &str,
    raw: &str,
    truncated: bool,
) -> CardPreview {
    if !raw.contains([
        '^', '$', ':', '%', '*', '_', '~', '[', '=', '`', '#', '>', '-', '+', '\n', '\r',
    ]) {
        return ReadingLine {
            text: raw.to_owned(),
            ..Default::default()
        }
        .into();
    }
    let original = raw;
    let (projected, comments) = crate::delimiters::project(raw);
    let raw = projected.as_ref();
    let mut result = ReadingLine::default();
    let mut layout = Vec::new();
    let mut tables = crate::markdown_rows(raw).into_iter().peekable();
    let mut blocks = Vec::new();
    let mut structure = crate::reading_layout::Structure::default();
    let visible = references::scan_code_and_lists(raw, Some(&mut blocks), Some(&mut structure));
    let mut list_at = structure.card_lists();
    let mut pending_lists = Vec::<(usize, usize)>::new();
    let tasks = reading::visible_tasks(raw, &visible);
    let html = references::block_html_comments(&visible, 0);
    let mut quotes = crate::callouts::Quotes::default();
    let mut tags = Vec::new();
    crate::tags::inline_tags(raw, &visible, 0, &mut tags);
    let mut tags = tags.into_iter().peekable();
    let mut underlines = std::collections::BTreeSet::new();
    let mut titles = std::collections::BTreeMap::new();
    let mut sections = std::collections::BTreeMap::new();
    let mut pending_sections = Vec::new();
    for h in references::section_folds(original) {
        if h.body_row > h.header_row + 1 {
            underlines.insert(h.body_row - 1);
            titles.extend((h.row..=h.header_row).map(|i| (i, h.level)));
        }
        if h.end > h.body_row {
            sections.insert(h.header_row, h.end);
        }
    }
    let defined = crate::defined_links::Defined::parse(raw);
    let mut links = crate::web_links::clickable(raw, &visible, &defined).peekable();
    let mut figures = crate::figures(raw).into_iter().peekable();
    let total_rows = raw.lines().count();
    let mut code = blocks.into_iter().peekable();
    let mut embed_budget = 128usize;
    let mut requested = Vec::new();
    let mut skip = 0;
    let mut first = true;
    for (row, line) in raw.lines().enumerate() {
        let start = line.as_ptr() as usize - raw.as_ptr() as usize;
        let end = start + line.len();
        finish_ranges(&mut pending_lists, start, &mut layout, &result.text);
        finish_ranges(&mut pending_sections, row, &mut layout, &result.text);
        let (list_depth, item) = list_at(start..end);
        let mut list_marker = item.map(|(marker, _)| marker);
        let table = tables.next_if(|t| t.row == row);
        if row < skip
            || table.as_ref().is_some_and(|t| t.divider())
            || underlines.contains(&row)
            || defined.overlaps(&(start..end))
            || (line.trim().is_empty()
                && comments
                    .get(comments.partition_point(|r| r.end <= start))
                    .is_some_and(|r| r.start < end))
        {
            continue;
        }
        // Use the physical source to distinguish real suffixes from masked text.
        // Never treat a partial last line as a complete marker.
        let suffix = if table.is_none() && !(truncated && end == raw.len()) {
            references::block_suffix(&original[start..end], &visible[start..end], start, &html)
        } else {
            None
        };
        if suffix
            .as_ref()
            .is_some_and(|id| line[..id.start].trim().is_empty())
        {
            quotes.parse(line, layout.len(), false);
            continue;
        }
        if !first {
            result.text.push('\n')
        }
        first = false;
        let base = result.text.len();
        while figures.next_if(|f| f.first < row).is_some() {}
        while code.next_if(|b| b.start < row).is_some() {}
        let in_code = code.peek().is_some_and(|b| b.start == row);
        let quote = quotes.parse(line, layout.len(), in_code);
        if let Some(f) = figures.next_if(|f| {
            f.first == row && f.last > row && f.figure.kind == crate::FigureKind::Display
        }) {
            skip = f.last + 1;
            result.text.push_str(&raw[f.range]);
            let range = base..result.text.len();
            result
                .spans
                .push((range.clone(), Inline::Formula(f.figure)));
            push_block(
                &mut layout,
                range,
                CardStyle::Illustrated,
                quote.parent,
                0,
                0,
                (list_depth, None),
            );
            continue;
        }
        if in_code {
            let block = code.next().unwrap();
            skip = block.end;
            result.text.push_str(block.text.trim_end_matches('\n'));
            if base < result.text.len() {
                let range = base..result.text.len();
                let diagram = figures.next_if(|f| {
                    f.first == row
                        && f.figure.kind == crate::FigureKind::Mermaid
                        && f.last + 1 == block.end
                });
                let info = crate::LiveCode::from_block(&block, 0, diagram.is_some(), false);
                if let Some(f) = diagram {
                    result
                        .spans
                        .push((range.clone(), Inline::Formula(f.figure)));
                }
                result.formats.push((range, Format::Code));
                push_block(
                    &mut layout,
                    base..result.text.len(),
                    CardStyle::Code(Box::new(CardCode {
                        info,
                        folded: false,
                        partial: truncated && block.end >= total_rows,
                        base_source: None,
                    })),
                    quote.parent,
                    0,
                    0,
                    (list_depth, None),
                );
            }
            continue;
        }
        let mut rest = line.trim_start();
        let mut prefix = String::new();
        while let Some(tail) = rest.strip_prefix('>') {
            prefix.push_str("│ ");
            rest = tail.trim_start();
        }
        let quote_depth = if quote.parent.is_none() && quote.header.is_none() && table.is_none() {
            prefix.len() / "│ ".len()
        } else {
            0
        };
        let mut marker = quote_depth * "│ ".len();
        let mut task = None;
        let mut heading = titles.get(&row).copied();
        let body = if table.is_some() {
            prefix.clear();
            line
        } else if let Some(header) = &quote.header {
            prefix = format!(
                "{} {}",
                crate::callouts::callout_icon(header.kind),
                quote.fallback
            );
            marker = prefix.len() - quote.fallback.len();
            &line[quote.prefix..]
        } else if let Some(&(col, done)) = tasks.get(&row) {
            list_marker = None;
            prefix.push_str(if done { "☑ " } else { "☐ " });
            marker = prefix.len();
            task = Some(done);
            line[col + 2..].trim_start()
        } else if let Some(kind) = list_marker {
            let tail = match kind {
                crate::ListMarker::Bullet => rest.strip_prefix(['-', '*', '+']),
                crate::ListMarker::Number(_) => rest
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .strip_prefix(['.', ')']),
            };
            if let Some(tail) = tail.filter(|s| s.is_empty() || s.starts_with([' ', '\t'])) {
                let body = tail.trim_start_matches([' ', '\t']);
                if prefix.is_empty() {
                    prefix.push_str(&line[..line.len() - rest.len()]);
                }
                match kind {
                    crate::ListMarker::Bullet => prefix.push_str("• "),
                    crate::ListMarker::Number(_) => {
                        prefix.push_str(&rest[..rest.len() - body.len()])
                    }
                }
                marker = prefix.len();
                body
            } else {
                list_marker = None;
                rest
            }
        } else if let Some((level, title)) = references::heading(rest) {
            heading = Some(level);
            references::atx_title(title)
        } else if ["- ", "* ", "+ "].iter().any(|p| rest.starts_with(p)) {
            if prefix.is_empty() {
                prefix.push_str(&line[..line.len() - rest.len()])
            }
            prefix.push_str("• ");
            &rest[2..]
        } else if !prefix.is_empty() {
            rest
        } else {
            line
        };
        if quote.parent.is_some()
            && quote.header.is_none()
            && task.is_none()
            && list_marker.is_none()
        {
            marker = prefix.strip_prefix("│ ").map_or(0, |_| "│ ".len());
        }
        let body = if list_depth > 0
            && list_marker.is_none()
            && task.is_none()
            && quote.header.is_none()
            && heading.is_none()
            && table.is_none()
        {
            let trimmed = body.trim_start_matches([' ', '\t']);
            let whitespace = &body[..body.len() - trimmed.len()];
            prefix.push_str(whitespace);
            marker += whitespace.len();
            trimmed
        } else {
            body
        };
        // ATX closers can shorten both ends. Keep token coordinates in the
        // original buffer until we know the exact title slice.
        let offset = body.as_ptr() as usize - raw.as_ptr() as usize;
        let body = if let Some(id) = suffix
            && start + id.start >= offset
            && start + id.end <= offset + body.len()
        {
            body[..start + id.start - offset].trim_end()
        } else {
            body
        };
        let end = offset + body.len();
        let mut tokens = Vec::new();
        let mut cell_embeds = Vec::new();
        let mut notes = Vec::new();
        let mut objects = Vec::new();
        while let Some(f) = figures.next_if(|f| f.first == row) {
            if f.last == row
                && f.range.start >= offset
                && f.range.end <= end
                && table.as_ref().is_none_or(|t| t.contains_span(&f.range))
            {
                tokens.push((
                    f.range.start - offset..f.range.end - offset,
                    raw[f.range].to_owned(),
                    Inline::Formula(f.figure),
                ));
            }
        }
        while let Some((r, _, target)) = links.next_if(|(r, ..)| r.start < end) {
            if r.start < offset || r.end > end || target.is_empty() {
                continue;
            }
            if raw[..r.start].ends_with('!') {
                let span = r.start - 1..r.end;
                if let Some(v) = vault
                    && embed_budget > 0
                    && span.start >= offset
                    && !crate::delimiters::escaped(raw, span.start)
                    && visible.get(span.clone()) == Some(&raw[span.clone()])
                    && table.as_ref().is_none_or(|t| t.contains_span(&span))
                {
                    // Unresolved short names can also require a vault-wide lookup.
                    embed_budget -= 1;
                    let resolved = defined.embed(span.start, &raw[span.clone()]);
                    let embed = resolved.as_deref().unwrap_or(&raw[span.clone()]);
                    let picture = v
                        .picture_at(from, embed, &span, table.as_ref())
                        .or_else(|| v.canvas_picture_at(from, embed, &span, table.as_ref()));
                    let (label, action) = if let Some(Ok(mut pic)) = picture {
                        // A Canvas tile already opens the file. Only wrapped images
                        // need a second action for the enclosing link.
                        if v.is_board(&pic.path) {
                            pic.link = None;
                        }
                        let label = pic.path.rsplit('/').next().unwrap_or(&pic.path).to_owned();
                        (label, Inline::Picture(pic))
                    } else {
                        let target = references::logical(target);
                        let Some((label, embedded)) =
                            attachment_label(v, from, &embed[1..], &target)
                        else {
                            continue;
                        };
                        if !(truncated && end == raw.len()) {
                            if let Some(row) = &table {
                                if let Some(col) = row.cells.iter().position(|cell| {
                                    cell.start <= span.start && span.end <= cell.end
                                }) {
                                    cell_embeds.push((col, target.clone(), embedded));
                                }
                            } else {
                                match embedded {
                                    Embedded::Note => notes.push(target.clone()),
                                    Embedded::Object(obj) => objects.push((target.clone(), obj)),
                                    Embedded::Label => {}
                                }
                            }
                        }
                        (
                            label,
                            Inline::Link {
                                from: from.to_owned(),
                                target,
                            },
                        )
                    };
                    tokens.push((span.start - offset..span.end - offset, label, action));
                }
                continue;
            }
            if (target.contains(':') || target.starts_with("//"))
                && crate::web::address(target).is_err()
            {
                continue;
            }
            if let Some(v) = vault
                && embed_budget > 0
                && raw[r.clone()].contains("![")
            {
                for (span, pic) in v
                    .caption_pictures(
                        from,
                        &raw[r.clone()],
                        target,
                        |at, image| defined.embed(at, image),
                        &r,
                        table.as_ref(),
                    )
                    .into_iter()
                    .take(embed_budget)
                {
                    if visible.get(span.clone()) == Some(&raw[span.clone()]) {
                        embed_budget -= 1;
                        tokens.push((
                            span.start - offset..span.end - offset,
                            pic.path.rsplit('/').next().unwrap_or(&pic.path).to_owned(),
                            Inline::Picture(pic),
                        ));
                    }
                }
            }
            let range = r.start - offset..r.end - offset;
            let label = if raw[r.clone()].starts_with('[') {
                graph::inline_label(&raw[r], target)
            } else {
                target.to_owned()
            };
            if label.is_empty() {
                continue;
            }
            tokens.push((
                range,
                label,
                Inline::Link {
                    from: from.to_owned(),
                    target: references::logical(target),
                },
            ));
        }
        while let Some(tag) = tags.next_if(|t| t.span.start < end) {
            if tag.span.start < offset || tag.span.end > end {
                continue;
            }
            let r = tag.span.start - offset..tag.span.end - offset;
            if !tokens
                .iter()
                .any(|(link, _, _)| link.start < r.end && link.end > r.start)
            {
                tokens.push((r.clone(), body[r].to_owned(), Inline::Tag(tag.name)));
            }
        }
        tokens.sort_by_key(|(r, _, _)| r.start);
        if let Some(table) = table {
            for (span, _, _) in &mut tokens {
                span.start += offset;
                span.end += offset;
            }
            let out = crate::markdown_rows::render(raw, table, 0, tokens);
            let mut documents = Vec::new();
            let mut object_columns = Vec::new();
            if let Some(row) = &out.table {
                for (col, name, embedded) in cell_embeds {
                    let Some(cell) = row.cells.get(col) else {
                        continue;
                    };
                    if !out.spans.iter().any(|(r, action)| {
                        cell.start <= r.start
                            && r.end <= cell.end
                            && matches!(action, Inline::Link { target, .. } if target == &name)
                    }) {
                        continue;
                    }
                    match embedded {
                        Embedded::Note => requested.push((
                            layout.len(),
                            from.to_owned(),
                            name,
                            Some(CellPosition {
                                column: col,
                                before_slot: documents.len(),
                            }),
                        )),
                        Embedded::Object(obj) => {
                            documents.push(obj);
                            object_columns.push(col);
                        }
                        Embedded::Label => {}
                    }
                }
            }
            let shift = |r: Range<usize>| base + r.start..base + r.end;
            result.text.push_str(&out.text);
            result
                .spans
                .extend(out.spans.into_iter().map(|(r, a)| (shift(r), a)));
            result
                .formats
                .extend(out.formats.into_iter().map(|(r, f)| (shift(r), f)));
            if let Some(t) = out.table {
                let style = CardStyle::Table {
                    header: t.original.header == t.original.row,
                    alternate: (t.original.row - t.original.header) % 2 == 1,
                    align: t.original.align,
                    cells: t.cells.into_iter().map(shift).collect(),
                    object_columns,
                };
                push_block(
                    &mut layout,
                    base..result.text.len(),
                    style,
                    quote.parent,
                    0,
                    0,
                    (list_depth, None),
                );
                if let Some(block) = layout.last_mut() {
                    block.objects = documents;
                }
            }
            continue;
        }
        let mut markup = Markup::parse(body, 0);
        if !comments.is_empty() {
            let spans: Vec<_> = comments[comments.partition_point(|r| r.end <= offset)..]
                .iter()
                .take_while(|r| r.start < end)
                .map(|r| r.start.max(offset) - offset..r.end.min(end) - offset)
                .collect();
            markup.hide_comments(body, &spans);
        }
        let out = markup.render(body, 0, prefix, tokens);
        notes.retain(|name| {
            out.spans
                .iter()
                .any(|(_, action)| matches!(action, Inline::Link { target, .. } if target == name))
        });
        let objects = objects
            .into_iter()
            .filter_map(|(name, obj)| {
                out.spans.iter().any(|(_, action)| {
                matches!(action, Inline::Link { target, .. } if target == &name)
            }).then_some(obj)
            })
            .collect::<Vec<_>>();
        let has_notes = !notes.is_empty();
        let standalone =
            notes.len() == 1 && out.spans.len() == 1 && out.spans[0].0 == (0..out.text.len());
        requested.extend(
            notes
                .into_iter()
                .map(|name| (layout.len(), from.to_owned(), name, None)),
        );
        result.text.push_str(&out.text);
        if let Some((_, until)) = item
            && (task.is_some() || list_marker.is_some())
            && quote.header.is_none()
        {
            pending_lists.push((layout.len(), until));
        } else if heading.is_some()
            && list_depth == 0
            && quote.parent.is_none()
            && quote.header.is_none()
            && task.is_none()
            && let Some(&until) = sections.get(&row)
        {
            // The final Setext title row owns the control. Earlier title
            // rows and embedded captions cannot start a second section.
            pending_sections.push((layout.len(), until));
        }
        push_block(
            &mut layout,
            base..result.text.len(),
            if let Some(header) = &quote.header {
                CardStyle::Callout(header.clone())
            } else if let Some(done) = task {
                CardStyle::Task {
                    line: row + 1,
                    done,
                }
            } else {
                heading.map_or_else(
                    || {
                        if standalone {
                            CardStyle::Heading(4)
                        } else if has_notes
                            || !objects.is_empty()
                            || out
                                .spans
                                .iter()
                                .any(|(_, a)| matches!(a, Inline::Picture(_) | Inline::Formula(_)))
                        {
                            CardStyle::Illustrated
                        } else {
                            CardStyle::Paragraph
                        }
                    },
                    CardStyle::Heading,
                )
            },
            quote.parent,
            marker,
            quote_depth,
            (list_depth, list_marker),
        );
        if !objects.is_empty()
            && let Some(block) = layout.last_mut()
        {
            block.objects = objects;
        }
        if (heading.is_some() || quote.header.is_some()) && !out.text.is_empty() {
            result
                .formats
                .push((base..result.text.len(), Format::Strong));
        }
        result.formats.extend(
            out.formats
                .into_iter()
                .map(|(r, f)| (base + r.start..base + r.end, f)),
        );
        result.spans.extend(
            out.spans
                .into_iter()
                .map(|(r, a)| (base + r.start..base + r.end, a)),
        );
    }
    finish_ranges(&mut pending_lists, usize::MAX, &mut layout, &result.text);
    finish_ranges(&mut pending_sections, usize::MAX, &mut layout, &result.text);
    if layout.iter().all(|block| {
        block.quote_depth == 0
            && block.list_depth == 0
            && matches!(block.style, CardStyle::Paragraph)
    }) {
        layout.clear()
    }
    let fold_source = layout
        .iter()
        .any(|b| {
            b.fold_end != 0
                || matches!(&b.style, CardStyle::Callout(c) if c.fold.is_some())
                || matches!(&b.style,CardStyle::Code(c) if c.foldable())
        })
        .then(|| {
            let mut hash = blake3::Hasher::new();
            hash.update(from.as_bytes())
                .update(&[0])
                .update(original.as_bytes());
            *hash.finalize().as_bytes()
        });
    CardPreview {
        note_tasks: Vec::new(),
        tasks: Default::default(),
        fold_source,
        line: result,
        embedded_note: None,
        excerpts: Vec::new(),
        requested,
        truncated: false,
        blocks: layout,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_embeds_keep_destinations_and_display_ranges() {
        let root = tempfile::tempdir().unwrap();
        for name in [
            "Tape.wav",
            "Film.mp4",
            "Report.pdf",
            "Sky.png",
            "Map.canvas",
            "Tasks.base",
            "Log.md",
        ] {
            std::fs::write(root.path().join(name), b"").unwrap();
        }
        let v = crate::Vault::open(root.path()).unwrap();
        let line = render_with(
            Some(&v),
            "Demo.canvas",
            concat!(
                "До ![[Tape.wav#t=1,3|Голос]] и ![Кадр](Film.mp4#t=2) ",
                "![[Report.pdf#page=4|Лист]] ![[Sky.png]] ![[Map.canvas|120]] ",
                "![[Tasks.base#Today|Дела]] ![[Log#^entry|День]]"
            ),
            false,
        );
        let links = line
            .spans
            .iter()
            .filter_map(|(r, a)| match a {
                Inline::Link { from, target } => {
                    assert_eq!(from, "Demo.canvas");
                    Some((&line.text[r.clone()], target.as_str()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            links,
            [
                ("▶ 0:01.000 – 0:03.000 · Голос", "Tape.wav#t=1,3|Голос"),
                ("▶ 0:02.000 → · Кадр", "Film.mp4#t=2"),
                ("PDF · 4 · Лист", "Report.pdf#page=4|Лист"),
                ("Bases · Today · Дела", "Tasks.base#Today|Дела"),
                ("↳ День", "Log#^entry|День"),
            ]
        );
        let objects = line
            .visible_blocks()
            .flat_map(|(_, b)| b.visible_objects())
            .collect::<Vec<_>>();
        assert_eq!(objects.len(), 2);
        assert!(matches!(objects[0], CardObject::Pdf(t) if t.page == 4 && t.path == "Report.pdf"));
        assert!(
            matches!(objects[1], CardObject::Base(crate::bases::Embed::File { from, link })
            if from == "Demo.canvas" && link == "Tasks.base#Today|Дела")
        );
        let folded = render_with(
            Some(&v),
            "Demo.canvas",
            "> [!note]- Docs\n> ![[Report.pdf#page=4]]\n> ![[Tasks.base]]",
            false,
        );
        assert!(
            folded
                .visible_blocks()
                .all(|(_, b)| b.visible_objects().is_empty())
        );
        assert_eq!(
            folded.blocks.iter().map(|b| b.objects.len()).sum::<usize>(),
            2
        );
        let pictures = line.visible_pictures().collect::<Vec<_>>();
        assert_eq!(pictures.len(), 2);
        assert_eq!(pictures[1].path, "Map.canvas");
        assert!(pictures[1].size.is_some() && pictures[1].link.is_none());
        let ignored = render_with(
            Some(&v),
            "Demo.canvas",
            concat!(
                "%% ![[Tape.wav]] %% ![[Tape.wav#t=5,1]] ",
                "![](https://example.org/Film.mp4) \\![[Report.pdf]]"
            ),
            false,
        );
        assert!(ignored.spans.is_empty());
    }

    #[test]
    fn visible_actions_include_plain_paragraphs_and_skip_closed_bodies() {
        let plain = render("A.canvas", "Ссылка [[Дом]]");
        assert_eq!(plain.visible_spans().count(), 1);
        let card = render("A.canvas", "> [!note]- Дом\n> [[Скрыто]]\n\n[[Видно]]");
        let labels = card
            .visible_spans()
            .map(|(r, _)| &card.text[r.clone()])
            .collect::<Vec<_>>();
        assert_eq!(labels, ["Видно"]);
    }

    #[test]
    fn section_folds_preserve_title_rows_and_nested_selection() {
        let mut card = render(
            "A.canvas",
            "First\nTitle\n=====\n## Sub\n- Parent\n  - [[Hidden]]\n# Next\n[[Visible]]",
        );
        assert!(card.blocks[0].fold_control().is_none());
        assert_eq!(
            card.blocks[1].fold_control(),
            Some((CardFold::Heading(1), false))
        );
        assert_eq!(
            card.blocks[2].fold_control(),
            Some((CardFold::Heading(2), false))
        );
        assert_eq!(card.blocks[3].fold_control(), Some((CardFold::List, false)));
        assert!(card.blocks[3].set_fold(true));
        assert!(card.blocks[2].set_fold(true));
        assert!(card.blocks[1].set_fold(true));
        assert_eq!(
            card.visible_blocks().map(|(i, _)| i).collect::<Vec<_>>(),
            [0, 1, 5, 6]
        );
        assert_eq!(
            card.visible_spans()
                .map(|(r, _)| &card.text[r.clone()])
                .collect::<Vec<_>>(),
            ["Visible"]
        );
        assert!(card.blocks[1].set_fold(false));
        assert_eq!(
            card.blocks[2].fold_control(),
            Some((CardFold::Heading(2), true))
        );
        assert!(card.blocks[2].set_fold(false));
        assert_eq!(card.visible_spans().count(), 1);
        assert!(card.blocks[3].set_fold(false));
        assert_eq!(card.visible_spans().count(), 2);
    }

    #[test]
    fn quoted_titles_and_standalone_embeds_do_not_end_sections() {
        let mut card = render(
            "A.canvas",
            "# Section\n> # Quote\n![[Inner]]\n[[Child]]\n# Empty\n# Last",
        );
        assert_eq!(
            card.blocks
                .iter()
                .filter(|b| b.fold_control().is_some())
                .count(),
            1
        );
        assert!(card.blocks[0].set_fold(true));
        let titles = card
            .visible_blocks()
            .map(|(_, b)| b.displayed(&card.text))
            .collect::<Vec<_>>();
        assert_eq!(titles, ["Section", "Empty", "Last"]);
    }

    #[test]
    fn list_folds_keep_nested_state_and_hide_inline_actions() {
        let mut card = render(
            "A.canvas",
            "- Parent\n  - [ ] Child\n    - [[Hidden]]\n  - [[Sibling]]\n- [[Other]]",
        );
        assert!(card.fold_source.is_some());
        assert_eq!(card.blocks[0].list_fold(), Some(false));
        assert_eq!(card.blocks[1].list_fold(), Some(false));
        assert!(!card.blocks[2].set_fold(true));
        assert!(card.blocks[1].set_fold(true));
        assert!(card.blocks[0].set_fold(true));
        assert_eq!(
            card.visible_blocks().map(|(i, _)| i).collect::<Vec<_>>(),
            [0, 4]
        );
        assert_eq!(card.visible_spans().count(), 1);
        assert!(card.blocks[0].set_fold(false));
        assert_eq!(
            card.visible_blocks().map(|(i, _)| i).collect::<Vec<_>>(),
            [0, 1, 3, 4]
        );
        assert_eq!(card.visible_spans().count(), 2);
        assert!(card.blocks[1].set_fold(false));
        assert_eq!(card.visible_spans().count(), 3);
    }

    #[test]
    fn card_list_numbers_depth_and_continuation_keep_link_ranges() {
        use crate::ListMarker::{Bullet, Number};
        let card = render(
            "A.canvas",
            "3. First\n   - [[Port|Берег]]\n     see [[Bay]]\n   - [x] Done\n1. Last",
        );
        assert_eq!(
            card.blocks
                .iter()
                .map(|b| (b.list_depth, b.list_marker))
                .collect::<Vec<_>>(),
            [
                (1, Some(Number(3))),
                (2, Some(Bullet)),
                (2, None),
                (2, None),
                (1, Some(Number(4)))
            ]
        );
        let captions = card
            .blocks
            .iter()
            .map(|b| &card.text[b.text.start + b.marker..b.text.end])
            .collect::<Vec<_>>();
        assert_eq!(captions, ["First", "Берег", "see Bay", "Done", "Last"]);
        assert!(matches!(
            card.blocks[3].style,
            CardStyle::Task {
                line: 4,
                done: true
            }
        ));
        assert_eq!(&card.text[card.spans[1].0.clone()], "Bay");
        let quoted = render("A.canvas", "> - item\n>   - child\n\n```\n- code\n```");
        assert_eq!(
            (quoted.blocks[1].quote_depth, quoted.blocks[1].list_depth),
            (1, 2)
        );
        assert_eq!(quoted.blocks.last().unwrap().list_depth, 0);
    }

    #[test]
    fn nested_quote_markers_do_not_shift_card_links_or_merge_neighbors() {
        let card = render("A.canvas", "Before\n> Outer\n> > [[Port|Берег]]\nAfter");
        assert_eq!(
            card.blocks
                .iter()
                .map(|b| b.quote_depth)
                .collect::<Vec<_>>(),
            [0, 1, 2, 0]
        );
        let nested = &card.blocks[2];
        assert_eq!(
            &card.text[nested.text.start + nested.marker..nested.text.end],
            "Берег"
        );
        assert_eq!(&card.text[card.spans[0].0.clone()], "Берег");
        let quote = render("A.canvas", "> Only");
        assert_eq!(quote.blocks[0].quote_depth, 1);
    }

    #[test]
    fn styled_alias_ranges_are_display_bytes() {
        let line = render("A.canvas", "# _Порт_\n🎯 **[[Б|Волна]]**");
        assert_eq!(line.text, "Порт\n🎯 Волна");
        let (r, _) = &line.spans[0];
        assert_eq!(&line.text[r.clone()], "Волна");
        assert!(line.formats.contains(&(r.clone(), Format::Strong)));
        assert!(line.formats.contains(&(0.."Порт".len(), Format::Emphasis)));
        assert!(line.formats.contains(&(0.."Порт".len(), Format::Strong)));
    }
    #[test]
    fn markdown_in_canvas_is_inert_except_for_explicit_links() {
        let line = render(
            "Порт/A.canvas",
            "# Маяк\r\n- [x] **Готово**\r\n- _волна_ ~~мель~~ ==свет==\r\n> [[Б|Берег]] и [там](C.md)\r\n`[[Код]]`\r\n```query\r\n[[Запрос]]\r\n```",
        );
        assert_eq!(
            line.text,
            "Маяк\n☑ Готово\n• волна мель свет\n│ Берег и там\n[[Код]]\n[[Запрос]]"
        );
        assert_eq!(line.spans.len(), 2);
        for ((r, action), (label, dest)) in line
            .spans
            .iter()
            .zip([("Берег", "Б|Берег"), ("там", "C.md")])
        {
            assert_eq!(&line.text[r.clone()], label);
            assert!(
                matches!(action,Inline::Link{from,target} if from=="Порт/A.canvas" && target==dest)
            );
        }
        assert_eq!(
            line.formats
                .iter()
                .map(|(r, f)| (&line.text[r.clone()], *f))
                .collect::<Vec<_>>(),
            [
                ("Маяк", Format::Strong),
                ("Готово", Format::Strong),
                ("волна", Format::Emphasis),
                ("мель", Format::Strike),
                ("свет", Format::Highlight),
                ("[[Код]]", Format::Code),
                ("[[Запрос]]", Format::Code)
            ]
        );
        assert!(line.task.is_none());
    }
}
