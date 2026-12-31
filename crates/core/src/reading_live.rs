use super::*;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone)]
pub struct LiveCallout {
    pub identifier: Arc<str>,
    pub kind: &'static str,
    pub level: usize,
    pub header: bool,
    id: usize,
    parent: Option<usize>,
    initial: Option<bool>,
}

impl LiveCallout {
    pub fn same_block(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[derive(Clone)]
pub struct LiveNotes {
    pub sources: ReadingSources,
    pub cards: Vec<Arc<LiveCard>>,
}
#[derive(Clone)]
pub struct LiveCard {
    pub line: usize,
    pub range: Range<usize>,
    pub rows: Vec<Arc<LiveRow>>,
    all: Arc<[Arc<LiveRow>]>,
    folds: BTreeMap<usize, bool>,
    starts: Vec<usize>,
}
impl LiveCard {
    pub const PAGE_SIZE: usize = 16;
    const PAGE_TEXT: usize = 4096;

    pub fn code_blocks(&self) -> impl Iterator<Item = &LiveCode> {
        let rows = if self.all.is_empty() {
            self.rows.as_slice()
        } else {
            &self.all
        };
        rows.iter()
            .filter_map(|row| row.code.as_ref())
            .filter(|code| code.first)
    }

    pub fn page_count(&self) -> usize {
        self.starts.len()
    }

    pub fn page_start(&self, page: usize) -> usize {
        self.starts.get(page).copied().unwrap_or(self.rows.len())
    }

    pub fn row_page(&self, row: usize) -> Option<usize> {
        (row < self.rows.len()).then(|| self.starts.partition_point(|start| *start <= row) - 1)
    }

    pub fn page_rows(&self, page: usize) -> &[Arc<LiveRow>] {
        &self.rows[self.page_start(page)..self.page_start(page.saturating_add(1))]
    }

    /// Follow the first visible source line across a paragraph reflow. The
    /// same note can be embedded multiple times inside one card.
    pub fn reflow_page(&self, previous: &Self, page: usize) -> Option<usize> {
        let start = previous.page_start(page);
        let offset = previous
            .page_rows(page)
            .iter()
            .position(|row| row.source.is_some())?;
        let anchor = start + offset;
        let (origin, line) = previous.rows[anchor].source.as_ref()?;
        let contains = |row: &LiveRow| {
            row.source.as_ref().is_some_and(|(source, first)| {
                source.path == origin.path
                    && source.revision == origin.revision
                    && *first <= *line
                    && *line <= row.layout.last_source_row.unwrap_or(*first)
            })
        };
        let begins = |card: &Self, i: usize| {
            let row = &card.rows[i];
            contains(row) && (i == 0 || !row.continuation || !contains(&card.rows[i - 1]))
        };
        let mut starts = (0..=anchor).filter(|&i| begins(previous, i));
        let offset = anchor - starts.next_back()?;
        let index = (0..self.rows.len())
            .filter(|&i| begins(self, i))
            .nth(starts.count())?;
        let extra = self.rows[index + 1..]
            .iter()
            .take(offset)
            .take_while(|r| r.continuation && contains(r))
            .count();
        self.row_page(index + extra)
    }

    pub fn collapsed(&self, row: usize) -> Option<bool> {
        let r = self.rows.get(row)?;
        if r.continuation {
            return None;
        }
        self.folds.get(&r.render_index).copied()
    }

    fn headers(&self) -> impl Iterator<Item = (usize, (&str, u32, &str, usize, &str, bool))> {
        self.all.iter().filter_map(|row| {
            if row.continuation || !self.folds.contains_key(&row.render_index) {
                return None;
            }
            let (origin, number) = row.source.as_ref()?;
            let (kind, level, initial) = if row.layout.fold_end.is_some() {
                if row.heading {
                    ("heading", row.heading_level, false)
                } else if let Some(columns) = row.layout.indent_columns {
                    ("indent", columns, false)
                } else {
                    ("list", row.layout.list_depth, false)
                }
            } else {
                let c = row.callout.as_ref()?;
                (c.identifier.as_ref(), c.level, c.initial?)
            };
            Some((
                row.render_index,
                (
                    origin.path.as_str(),
                    *number,
                    kind,
                    level,
                    row.text.as_str(),
                    initial,
                ),
            ))
        })
    }

    fn project(&mut self) {
        let mut hidden = std::collections::BTreeSet::new();
        self.rows.clear();
        let mut folded = None;
        for row in self.all.iter() {
            if folded
                .is_some_and(|(header, end)| row.render_index > header && row.render_index < end)
            {
                continue;
            }
            if let Some(panel) = &row.callout {
                if panel.parent.is_some_and(|id| hidden.contains(&id)) {
                    if panel.header {
                        hidden.insert(panel.id);
                    }
                    continue;
                }
                if panel.header && self.folds.get(&panel.id) == Some(&true) {
                    hidden.insert(panel.id);
                }
            }
            if let Some(end) = row.layout.fold_end
                && self.folds.get(&row.render_index) == Some(&true)
            {
                folded = Some((row.render_index, end));
            }
            self.rows.push(row.clone());
        }
        self.paginate();
    }

    fn paginate(&mut self) {
        self.starts.clear();
        use unicode_segmentation::UnicodeSegmentation;
        let mut used = 0;
        for (index, row) in self.rows.iter().enumerate() {
            let size = row.text.graphemes(true).count();
            if row.continuation
                || used + size > Self::PAGE_TEXT
                || self
                    .starts
                    .last()
                    .is_none_or(|&start| index - start >= Self::PAGE_SIZE)
            {
                self.starts.push(index);
                used = 0;
            }
            used += size;
        }
    }

    fn append(&mut self, mut row: LiveRow, mut joined: Vec<(usize, u32)>) {
        // Render quote and list markers in their own gutter. Rebase all
        // interactive UTF-8 ranges before pagination splits the display text.
        let skip = std::mem::take(&mut row.layout.prefix_bytes);
        if skip > 0
            && row.text.is_char_boundary(skip)
            && row.links.iter().all(|l| l.range.start >= skip)
            && row.markers.iter().all(|m| m.range.start >= skip)
            && row.assets.iter().all(|(r, _)| r.start >= skip)
            && row.formats.iter().all(|(r, _)| r.start >= skip)
        {
            row.text.drain(..skip);
            row.source_map.retain_mut(|(span, source)| {
                if span.end <= skip {
                    return false;
                }
                *source += skip.saturating_sub(span.start);
                span.start = span.start.saturating_sub(skip);
                span.end -= skip;
                true
            });
            for (byte, _) in &mut joined {
                *byte = byte.saturating_sub(skip);
            }
            for range in row
                .links
                .iter_mut()
                .map(|l| &mut l.range)
                .chain(row.markers.iter_mut().map(|m| &mut m.range))
                .chain(row.assets.iter_mut().map(|(r, _)| r))
                .chain(row.formats.iter_mut().map(|(r, _)| r))
            {
                range.start -= skip;
                range.end -= skip;
            }
        }
        if row.layout.fold_end.is_some() {
            self.folds.insert(row.render_index, false);
        }
        self.rows
            .extend(Self::split(row, &joined).into_iter().map(Arc::new));
    }

    fn split(mut row: LiveRow, joined: &[(usize, u32)]) -> Vec<LiveRow> {
        // The Markdown reader already bounds table rows to 8192 source bytes.
        // Splitting one would invalidate cell offsets and column alignment.
        if row.table.is_some() {
            return vec![row];
        }
        let starts = row.parts();
        if starts.len() == 1 {
            return vec![row];
        }
        let mut parts = Vec::with_capacity(starts.len());
        for (i, &start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(row.text.len());
            // A page may start midway through a joined paragraph. Keep source
            // actions anchored to the first physical line on this fragment.
            let source_at = |byte: usize| {
                let n = joined.partition_point(|(start, _)| *start <= byte);
                n.checked_sub(1).map(|i| joined[i].1)
            };
            let mut layout = row.layout;
            if !joined.is_empty() {
                layout.last_source_row = source_at(end.saturating_sub(1));
            }
            parts.push(LiveRow {
                table: None,
                render_index: row.render_index,
                heading_level: row.heading_level,
                layout: if i == 0 {
                    layout
                } else {
                    ReadingLayout {
                        marker: None,
                        fold_end: None,
                        ..layout
                    }
                },
                text: row.text[start..end].to_owned(),
                source_map: Vec::new(),
                source: row
                    .source
                    .as_ref()
                    .map(|(origin, first)| (origin.clone(), source_at(start).unwrap_or(*first))),
                code: row.code.clone().map(|mut code| {
                    code.offset += start;
                    code.first &= i == 0;
                    code.last &= i + 1 == starts.len();
                    code
                }),
                callout: row.callout.clone(),
                continuation: i != 0,
                task: row.task.take(),
                heading: row.heading,
                depth: row.depth,
                assets: vec![],
                formats: vec![],
                links: vec![],
                markers: vec![],
            });
        }
        let index = |byte: usize| starts.partition_point(|s| *s <= byte) - 1;
        let text_len = row.text.len();
        let rebase = |range: &mut Range<usize>| {
            let i = index(range.start);
            range.start -= starts[i];
            range.end -= starts[i];
            debug_assert!(range.end <= starts.get(i + 1).copied().unwrap_or(text_len) - starts[i]);
            i
        };
        for mut link in row.links {
            let i = rebase(&mut link.range);
            parts[i].links.push(link);
        }
        for mut marker in row.markers {
            let i = rebase(&mut marker.range);
            parts[i].markers.push(marker);
        }
        for (mut range, asset) in row.assets {
            let i = rebase(&mut range);
            parts[i].assets.push((range, asset));
        }
        for (span, source) in row.source_map {
            for i in index(span.start)..parts.len() {
                let base = starts[i];
                if base >= span.end {
                    break;
                }
                let left = span.start.max(base);
                let right = span.end.min(base + parts[i].text.len());
                if left < right {
                    parts[i]
                        .source_map
                        .push((left - base..right - base, source + (left - span.start)));
                }
            }
        }
        // Formatting may span pages. Never duplicate a task or an interactive span.
        for (range, style) in row.formats {
            for i in index(range.start)..starts.len() {
                let start = starts[i];
                if start >= range.end {
                    break;
                }
                let local =
                    range.start.saturating_sub(start)..(range.end - start).min(parts[i].text.len());
                parts[i].formats.push((local, style));
            }
        }
        parts
    }
}

impl LiveNotes {
    /// Keep a user's open panels when a checkbox or other body content changes.
    /// The render indices can shift when earlier embeds change size.
    pub fn restore_folds(&mut self, previous: &Self) {
        for next in &mut self.cards {
            if next.folds.is_empty() {
                continue;
            }
            let Some(old) = previous.cards.iter().find(|c| c.range == next.range) else {
                continue;
            };
            if next.folds.len() != old.folds.len() {
                continue;
            }
            let changes = next
                .headers()
                .zip(old.headers())
                .filter_map(|((id, key), (prior, other))| {
                    if key != other {
                        return None;
                    }
                    let state = *old.folds.get(&prior)?;
                    (next.folds.get(&id) != Some(&state)).then_some((id, state))
                })
                .collect::<Vec<_>>();
            if !changes.is_empty() {
                let card = Arc::make_mut(next);
                card.folds.extend(changes);
                card.project();
            }
        }
    }

    /// A fold only changes presentation. The resulting page gets a new identity.
    pub fn fold_block(
        &self,
        index: usize,
        row: usize,
        collapsed: bool,
        nested: bool,
    ) -> Option<Self> {
        let card = self.cards.get(index)?;
        card.collapsed(row)?;
        let header = &card.rows[row];
        let id = header.render_index;
        let end = header.layout.fold_end;
        let mut next = self.clone();
        let card = Arc::make_mut(&mut next.cards[index]);
        card.folds.insert(id, collapsed);
        if nested {
            let mut parents = std::collections::BTreeSet::from([id]);
            for line in card
                .all
                .iter()
                .filter(|l| l.render_index > id && !l.continuation)
            {
                if let Some(end) = end {
                    if line.render_index >= end {
                        continue;
                    }
                } else {
                    let Some(panel) = &line.callout else { continue };
                    if !panel.parent.is_some_and(|p| parents.contains(&p)) {
                        continue;
                    }
                    if panel.header {
                        parents.insert(panel.id);
                    }
                }
                // Fixed callouts pass on ancestry but never become foldable.
                if let Some(state) = card.folds.get_mut(&line.render_index) {
                    *state = collapsed;
                }
            }
        }
        card.project();
        Some(next)
    }
}

impl LiveRow {
    /// Literal positions never cross Markdown delimiters or synthetic spaces.
    pub fn literal_cursor(&self, byte: usize) -> Option<(usize, char)> {
        use unicode_segmentation::UnicodeSegmentation;
        if !self.text.is_char_boundary(byte) || byte == self.text.len() {
            return None;
        }
        let start = self
            .text
            .grapheme_indices(true)
            .take_while(|(at, _)| *at <= byte)
            .last()?
            .0;
        let i = self
            .source_map
            .partition_point(|(range, _)| range.end <= start);
        let (range, source) = self.source_map.get(i)?;
        if !range.contains(&start) || !range.contains(&byte) {
            return None;
        }
        Some((
            source + (start - range.start),
            self.text[start..].chars().next()?,
        ))
    }

    // All offsets remain UTF-8 bytes. Page size is a soft limit for atomic captions
    // and figures, including graphemes crossing the end of a formatted span.
    fn parts(&self) -> Vec<usize> {
        use unicode_segmentation::UnicodeSegmentation;
        let mut starts = vec![0];
        let limit = LiveCard::PAGE_TEXT;
        if self.text.len() <= limit {
            return starts;
        }
        let mut atomic = self
            .links
            .iter()
            .map(|l| &l.range)
            .chain(self.markers.iter().map(|m| &m.range))
            .chain(self.assets.iter().map(|(r, _)| r))
            .collect::<Vec<_>>();
        atomic.sort_unstable_by_key(|r| r.start);
        let mut intervals = atomic.into_iter().peekable();
        let mut protected_until = 0;
        let mut base = 0;
        let mut space = None;
        for (n, (byte, g)) in self.text.grapheme_indices(true).enumerate() {
            while let Some(range) = intervals.next_if(|r| r.start < byte) {
                protected_until = protected_until.max(range.end);
            }
            if byte >= protected_until && n - base >= limit {
                let (count, at) = space
                    .take()
                    .filter(|(count, _)| n - count <= limit / 4)
                    .unwrap_or((n, byte));
                starts.push(at);
                base = count;
            }
            if g.chars().next().is_some_and(char::is_whitespace) {
                let end = byte + g.len();
                while let Some(range) = intervals.next_if(|r| r.start < end) {
                    protected_until = protected_until.max(range.end);
                }
                if end >= protected_until {
                    space = Some((n + 1, end))
                }
            }
        }
        starts
    }
}
#[derive(Clone)]
pub struct LiveLink {
    pub range: Range<usize>,
    pub from: String,
    pub target: String,
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum LiveAsset {
    Formula(Figure),
    Picture(Picture),
}
#[derive(Clone)]
pub struct LiveMarker {
    pub range: Range<usize>,
    pub origin: std::sync::Arc<ReadingOrigin>,
    pub kind: LiveMarkerKind,
}
#[derive(Clone)]
pub enum LiveMarkerKind {
    Tag(String),
    Footnote { number: usize, row: u32, back: bool },
}
#[derive(Clone)]
pub struct LiveCode {
    pub language: Arc<str>,
    pub contents: Arc<str>,
    pub identity: Arc<()>,
    /// UTF-8 start of this rendered line or continuation in the complete code block.
    pub offset: usize,
    pub editable_language: bool,
    pub start: u32,
    pub first: bool,
    pub last: bool,
    pub fenced: bool,
    pub diagram: bool,
}

impl LiveCode {
    pub(crate) fn from_block(
        block: &references::Block,
        offset: u32,
        diagram: bool,
        editable: bool,
    ) -> Self {
        let fenced = block.content_start > block.start;
        Self {
            language: Arc::from(block.language.as_str()),
            contents: Arc::from(block.text.as_str()),
            identity: Arc::new(()),
            offset: 0,
            start: offset + block.start as u32,
            first: true,
            last: false,
            fenced,
            editable_language: editable && fenced,
            diagram,
        }
    }
}

#[derive(Default)]
pub struct LiveRow {
    /// UTF-8 ranges copied literally from the owning note, relative to this page.
    pub source_map: Vec<(Range<usize>, usize)>,
    pub table: Option<Arc<ReadingRow>>,
    /// Index in the unfiltered reading projection, shared by continuations.
    pub render_index: usize,
    pub layout: ReadingLayout,
    pub heading_level: usize,
    pub code: Option<LiveCode>,
    pub callout: Option<LiveCallout>,
    /// First physical Markdown line. The final row of a joined paragraph is in layout.last_source_row.
    pub source: Option<(std::sync::Arc<ReadingOrigin>, u32)>,
    pub continuation: bool,
    pub markers: Vec<LiveMarker>,
    pub assets: Vec<(Range<usize>, LiveAsset)>,
    pub formats: Vec<(Range<usize>, Format)>,
    pub links: Vec<LiveLink>,
    pub task: Option<Task>,
    pub text: String,
    pub heading: bool,
    pub depth: usize,
}

impl Vault {
    /// Render each visible embed as a standalone line while keeping the real
    /// source in the document map for references back into the open buffer.
    pub fn live_notes(
        &self,
        path: &str,
        text: String,
        embeds: &[(usize, Range<usize>, String)],
    ) -> LiveNotes {
        self.live_notes_with_buffers(path, text, embeds, &ReadingBuffers::default())
    }
    pub fn live_notes_with_buffers(
        &self,
        path: &str,
        text: String,
        embeds: &[(usize, Range<usize>, String)],
        buffers: &ReadingBuffers,
    ) -> LiveNotes {
        let mut anchors = vec![];
        let mut input = String::new();
        let defined = crate::defined_links::Defined::parse(&text);
        for (line, range, raw) in embeds {
            if text.get(range.clone()) != Some(raw.as_str()) || raw.contains(['\n', '\r']) {
                continue;
            }
            let inline = defined.embed(range.start, raw);
            let raw = inline.as_deref().unwrap_or(raw);
            let Some(source) = raw.strip_prefix('!') else {
                continue;
            };
            let Some((r, _, target)) = graph::visible_links(source, source).next() else {
                continue;
            };
            if r != (0..source.len())
                || self.picture(path, raw).is_some()
                || self.board_target(path, target).is_some()
                || self.resolve(path, target).is_none()
            {
                continue;
            }
            anchors.push((*line, range.clone()));
            input.push_str(raw);
            input.push('\n');
            if anchors.len() == 64 {
                break;
            }
        }
        let mut sources = ReadingSources {
            strict_line_breaks: buffers.strict_line_breaks,
            folding: buffers.folding,
            ..Default::default()
        };
        let mut cards = Vec::<LiveCard>::new();
        if anchors.is_empty() {
            return LiveNotes {
                sources,
                cards: vec![],
            };
        }
        let root = Note {
            path: path.to_owned(),
            text,
            links: vec![],
            rev: String::new(),
            bom: false,
            crlf: false,
        };
        let proxy = Note {
            text: input,
            path: path.to_owned(),
            links: vec![],
            rev: String::new(),
            bom: false,
            crlf: false,
        };
        let mut documents = Documents::new(Rc::new(root), buffers);
        let mut rows = vec![];
        self.render_note(
            &proxy,
            0..usize::MAX,
            &mut vec![],
            &mut rows,
            &mut documents,
        );
        let mut joined = BTreeMap::<usize, Vec<(usize, u32)>>::new();
        let rows =
            if buffers.strict_line_breaks || rows.iter().any(|r| r.layout.code_break.is_some()) {
                crate::reading_layout::paragraphs(rows, |index, byte, line| {
                    joined.entry(index).or_default().push((byte, line));
                })
            } else {
                rows
            };
        documents.notes.remove(path);
        sources.drafts = documents.drafts;
        for (p, n) in documents.notes {
            sources.revisions.insert(p, n.map(|n| n.rev.clone()));
        }
        // Resolve definitions before trimming cards. Repeated embeds have distinct
        // origins even when the path, revision and footnote number are identical.
        let definitions = rows
            .iter()
            .filter_map(|line| {
                let origin = line.origin.as_ref()?;
                Some((
                    (std::sync::Arc::as_ptr(origin), line.layout.footnote_start?),
                    line.source_row,
                ))
            })
            .collect::<BTreeMap<_, _>>();
        let mut diagram_body = false;
        let mut panels = BTreeMap::<usize, LiveCallout>::new();
        for (id, row) in rows.into_iter().enumerate() {
            if diagram_body
                && let Some(code) = &row.code
                && code.header.is_none()
            {
                diagram_body = !code.last;
                continue;
            }
            let diagram = row
                .code
                .as_ref()
                .and_then(|code| code.header.as_ref()?.diagram.clone());
            diagram_body = diagram.is_some() && row.code.as_ref().is_some_and(|c| !c.last);
            if row.depth == 0 {
                let Some((line, range)) = anchors.get(row.source_row as usize) else {
                    break;
                };
                cards.push(LiveCard {
                    line: *line,
                    range: range.clone(),
                    rows: vec![],
                    starts: vec![],
                    all: Arc::default(),
                    folds: BTreeMap::new(),
                });
                if !row.embed_warning {
                    continue;
                }
            }
            let Some(card) = cards.last_mut() else {
                continue;
            };
            let code = row.code.as_ref().map(|line| {
                let mut code = line.info.clone();
                code.last = line.last || code.diagram;
                code
            });
            let value = if let Some(f) = &diagram {
                f.source.to_string()
            } else if code.is_some() {
                row.text
            } else if let Some(pic) = &row.picture {
                format!("▧ {}", pic.path)
            } else {
                row.text.replace('\u{fffc}', "▧")
            };
            if value.trim().is_empty()
                && code.is_none()
                && !row.layout.rule
                && row.layout.marker.is_none()
                && row.table.is_none()
            {
                continue;
            }
            // The replacement for U+FFFC above has the same UTF-8 length.
            let mut assets = vec![];
            let source_map = if diagram.is_none()
                && row.picture.is_none()
                && row.canvas.is_none()
                && row.table.is_none()
            {
                row.source_map
            } else {
                Vec::new()
            };
            if let Some(pic) = row.picture.or(row.canvas) {
                assets.push((0..value.len(), LiveAsset::Picture(pic)));
            }
            if let Some(f) = diagram {
                assets.push((0..value.len(), LiveAsset::Formula(f)));
            }
            let mut links = vec![];
            let mut markers = vec![];
            let mut last = 0;
            for (range, span) in row.spans {
                if range.is_empty() || value.get(range.clone()).is_none() {
                    continue;
                }
                match span {
                    Inline::Picture(pic) => {
                        if let Some((from, target)) = &pic.link {
                            links.push(LiveLink {
                                range: range.clone(),
                                from: from.clone(),
                                target: target.clone(),
                            });
                        }
                        assets.push((range, LiveAsset::Picture(pic)));
                        continue;
                    }
                    Inline::Formula(f) => {
                        assets.push((range, LiveAsset::Formula(f)));
                        continue;
                    }
                    _ => {}
                }
                if range.start < last {
                    continue;
                }
                last = range.end;
                if let Inline::Link { from, target } = span {
                    links.push(LiveLink {
                        range,
                        from,
                        target,
                    });
                    continue;
                }
                let Some(origin) = &row.origin else { continue };
                let kind = match span {
                    Inline::Tag(name) => LiveMarkerKind::Tag(name),
                    Inline::Footnote(number) => {
                        let Some(&row) = definitions.get(&(std::sync::Arc::as_ptr(origin), number))
                        else {
                            continue;
                        };
                        LiveMarkerKind::Footnote {
                            number,
                            row,
                            back: false,
                        }
                    }
                    Inline::Return(number, row) => LiveMarkerKind::Footnote {
                        number,
                        row,
                        back: true,
                    },
                    _ => continue,
                };
                markers.push(LiveMarker {
                    range,
                    origin: origin.clone(),
                    kind,
                });
            }
            let formats = row
                .formats
                .into_iter()
                .filter(|(r, _)| !r.is_empty() && value.get(r.clone()).is_some())
                .collect();
            let parent = row.parent_callout.and_then(|p| panels.get(&p).cloned());
            let callout = if let Some(header) = row.callout {
                if let Some(collapsed) = header.fold {
                    card.folds.insert(id, collapsed);
                }
                let panel = LiveCallout {
                    kind: header.kind,
                    identifier: header.identifier,
                    initial: header.fold,
                    level: parent.as_ref().map_or(0, |p| p.level + 1),
                    header: true,
                    id,
                    parent: parent.map(|p| p.id),
                };
                panels.insert(id, panel.clone());
                Some(panel)
            } else {
                parent.map(|p| LiveCallout {
                    header: false,
                    parent: Some(p.id),
                    ..p
                })
            };
            card.append(
                LiveRow {
                    render_index: id,
                    source_map,
                    table: row.table.map(Arc::new),
                    heading_level: row.heading_level,
                    layout: row.layout,
                    code,
                    callout,
                    source: if row.embed_warning || row.depth == 0 {
                        None
                    } else {
                        row.origin.map(|origin| (origin, row.source_row))
                    },
                    continuation: false,
                    markers,
                    assets,
                    formats,
                    links,
                    task: row.task,
                    text: value,
                    heading: row.heading,
                    depth: row.depth.saturating_sub(1),
                },
                joined.remove(&id).unwrap_or_default(),
            );
        }
        cards.retain(|c| !c.rows.is_empty());
        for card in &mut cards {
            if card.folds.is_empty() {
                card.paginate()
            } else {
                card.all = std::mem::take(&mut card.rows).into();
                card.project();
            }
        }
        LiveNotes {
            sources,
            cards: cards.into_iter().map(Arc::new).collect(),
        }
    }
}

#[test]
fn literal_card_offsets_follow_markdown_and_continuations() {
    let dir = tempfile::tempdir().unwrap();
    let root = "![[B]]";
    let source = format!(
        "# Начало\n\n> **Же\u{301}**\n\n{}\n\n~~~rust\nlet имя = 1;\n~~~",
        "я".repeat(LiveCard::PAGE_TEXT + 2)
    );
    std::fs::write(dir.path().join("A.md"), root).unwrap();
    std::fs::write(dir.path().join("B.md"), &source).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let notes = v.live_notes("A.md", root.into(), &[(0, 0..root.len(), root.into())]);
    let rows = &notes.cards[0].rows;
    let quote = rows.iter().find(|r| r.text.contains('Ж')).unwrap();
    let accent = quote.text.find('\u{301}').unwrap();
    assert_eq!(
        quote.literal_cursor(accent),
        Some((source.find("е\u{301}").unwrap(), 'е'))
    );
    assert_eq!(quote.literal_cursor(accent + 1), None);
    assert_eq!(quote.literal_cursor(quote.text.len()), None);
    let code = rows.iter().find(|r| r.text.contains("имя")).unwrap();
    assert_eq!(
        code.literal_cursor(code.text.find("имя").unwrap()),
        Some((source.find("имя").unwrap(), 'и'))
    );
    let mut offset = source.find("яя").unwrap();
    let mut parts = 0;
    for row in rows.iter().filter(|r| r.text.starts_with("яя")) {
        assert_eq!(row.literal_cursor(0), Some((offset, 'я')));
        offset += row.text.len();
        parts += 1;
    }
    assert!(parts > 1);
    assert_eq!(
        offset,
        source.find("яя").unwrap() + (LiveCard::PAGE_TEXT + 2) * "я".len()
    );
}

#[test]
fn nested_card_figures_links_and_long_rows() {
    let dir = tempfile::tempdir().unwrap();
    let root = "![[B]]";
    let child = format!(
        "Ж $x$ и [[B|ссылка]]\n\n$$\ny^2\n$$\n\n~~~mermaid\nflowchart LR\nA-->B\n~~~\n\n{} $z$\nИтог",
        "а".repeat(511)
    );
    for (p, t) in [("A.md", root), ("B.md", "![[C]]"), ("C.md", &child)] {
        std::fs::write(dir.path().join(p), t).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let result = vault.live_notes("A.md", root.into(), &[(0, 0..root.len(), root.into())]);
    let rows = &result.cards[0].rows;
    let figures = rows
        .iter()
        .flat_map(|r| &r.assets)
        .filter_map(|(_, f)| {
            if let LiveAsset::Formula(f) = f {
                Some(f.kind)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        figures,
        [
            FigureKind::Inline,
            FigureKind::Display,
            FigureKind::Mermaid,
            FigureKind::Inline
        ]
    );
    let r = rows.iter().find(|r| r.text.starts_with("Ж ")).unwrap();
    assert_eq!(&r.text[r.assets[0].0.clone()], "$x$");
    assert_eq!(&r.text[r.links[0].range.clone()], "ссылка");
    assert_eq!(rows.last().unwrap().text, "Итог");
    assert!(!result.sources.changed(&vault));
}

#[test]
fn preview_fragments_cycles_and_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let root = "![[B#Глава]] и ![[B#^id]]\n![[B#Нет]]\n![[C]]\n![[#Здесь]]\n# Здесь\nЛокально";
    for (p, t) in [
        ("A.md", root),
        (
            "B.md",
            "# Глава\n- [ ] Тест\n## Внутри\nДетали\n# Иное\nОтдельно ^id",
        ),
        ("C.md", "![[A]]"),
    ] {
        std::fs::write(dir.path().join(p), t).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let embeds = live_embeds(root, &live_spans(root))
        .into_iter()
        .map(|(i, r)| (i, r.clone(), root[r].to_owned()))
        .collect::<Vec<_>>();
    let result = vault.live_notes("A.md", root.into(), &embeds);
    let cards = &result.cards;
    assert_eq!(cards.len(), 5);
    assert_eq!(cards[0].line, cards[1].line);
    assert!(cards[0].rows[0].heading);
    assert!(cards[0].rows.iter().any(|r| r.text.contains("☐")));
    assert!(cards[0].rows.iter().any(|r| r.text == "Детали"));
    assert!(!cards[0].rows.iter().any(|r| r.text.contains("Иное")));
    assert_eq!(cards[1].rows.len(), 1);
    assert_eq!(cards[1].rows[0].text, "Отдельно");
    assert!(cards[2].rows[0].text.starts_with("Фрагмент не найден"));
    assert!(cards[3].rows[0].text.starts_with("↻"));
    assert!(cards[4].rows.iter().any(|r| r.text == "Локально"));
    assert!(!result.sources.changed(&vault));
    let task = cards[0].rows.iter().find_map(|r| r.task.as_ref()).unwrap();
    assert_eq!(task.path, "B.md");
    let checked = vault.toggle_task(task).unwrap();
    assert!(checked.done);
    assert!(vault.toggle_task(task).is_err());
    let undone = vault.toggle_task(&checked).unwrap();
    assert!(!undone.done);
    assert!(!result.sources.changed(&vault));
    std::fs::write(dir.path().join("B.md"), "Изменено").unwrap();
    assert!(result.sources.changed(&vault));
    assert!(vault.toggle_task(&undone).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("B.md")).unwrap(),
        "Изменено"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("A.md")).unwrap(),
        root
    );
}

#[test]
fn nested_links_retain_origin_visible_bytes_and_fragments() {
    let dir = tempfile::tempdir().unwrap();
    let root = "![[D/B]]";
    std::fs::create_dir(dir.path().join("D")).unwrap();
    for (p, t) in [
        ("A.md", root),
        ("D/B.md", "![[./C]]"),
        (
            "D/C.md",
            "- [ ] Ж [[./Цель#^id|метка]] и [ёж](./Два%20слова.md)\n[[#Часть]]",
        ),
        ("Цель.md", "другая"),
        ("D/Цель.md", "правильно ^id"),
    ] {
        std::fs::write(dir.path().join(p), t).unwrap();
    }
    let long = format!("{}[[./Цель|переход]]", "Я".repeat(4094));
    std::fs::write(dir.path().join("D/B.md"), format!("![[./C]]\n{long}")).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let notes = v.live_notes("A.md", root.into(), &[(0, 0..root.len(), root.into())]);
    let rows = &notes.cards[0].rows;
    let r = rows.iter().find(|r| r.task.is_some()).unwrap();
    assert_eq!(r.links.len(), 2);
    let wiki = &r.links[0];
    assert_eq!(&r.text[wiki.range.clone()], "метка");
    assert_eq!(wiki.from, "D/C.md");
    assert_eq!(wiki.target, "./Цель#^id|метка");
    assert_eq!(
        v.resolve(&wiki.from, &wiki.target).as_deref(),
        Some("D/Цель.md")
    );
    assert_eq!(&r.text[r.links[1].range.clone()], "ёж");
    assert_eq!(r.links[1].target, "./Два%20слова.md");
    assert!(rows.iter().any(|r| {
        r.links
            .iter()
            .any(|l| l.target == "#Часть" && l.from == "D/C.md")
    }));
    let last = rows.last().unwrap();
    let link = last.links.last().unwrap();
    assert_eq!(&last.text[link.range.clone()], "переход");
    assert_eq!(link.from, "D/B.md");
}

#[test]
fn live_formats_cover_full_utf8_across_card_pages() {
    let dir = tempfile::tempdir().unwrap();
    let root = "![[B]]";
    let source = format!(
        "**Ж *ёж* [[A|цель]]** ~~нет~~ ==да== `код`\n=={}==\n{}",
        "🦀".repeat(513),
        "**ряд**\n".repeat(16)
    );
    std::fs::write(dir.path().join("A.md"), root).unwrap();
    std::fs::write(dir.path().join("B.md"), &source).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let notes = v.live_notes("A.md", root.into(), &[(0, 0..root.len(), root.into())]);
    let rows = &notes.cards[0].rows;
    let r = &rows[0];
    assert_eq!(r.text, "Ж ёж цель нет да код");
    for (label, style) in [
        ("ёж", Format::Strong),
        ("ёж", Format::Emphasis),
        ("цель", Format::Strong),
        ("нет", Format::Strike),
        ("да", Format::Highlight),
        ("код", Format::Code),
    ] {
        assert!(
            r.formats
                .iter()
                .any(|(range, f)| *f == style && &r.text[range.clone()] == label),
            "{label} {style:?}"
        );
    }
    assert_eq!(&r.text[r.links[0].range.clone()], "цель");
    let long = &rows[1];
    assert_eq!(long.formats, vec![(0..513 * 4, Format::Highlight)]);
    assert_eq!(long.text, "🦀".repeat(513));
    let card = &notes.cards[0];
    assert_eq!(card.page_count(), 2);
    assert_eq!(card.page_rows(0).len(), 16);
    assert_eq!(card.page_rows(1).len(), 2);
    assert_eq!(card.page_rows(1)[0].text, "ряд");
    assert!(
        card.page_rows(1)[0]
            .formats
            .iter()
            .any(|(_, f)| *f == Format::Strong)
    );
    assert!(card.page_rows(2).is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("B.md")).unwrap(),
        source
    );
}
