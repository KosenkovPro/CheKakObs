use super::*;
use std::ops::Range;

pub struct LiveNotes {
    pub sources: ReadingSources,
    pub cards: Vec<LiveCard>,
}
pub struct LiveCard {
    pub line: usize,
    pub range: Range<usize>,
    pub rows: Vec<LiveRow>,
    starts: Vec<usize>,
}
impl LiveCard {
    pub const PAGE_SIZE: usize = 16;
    const PAGE_TEXT: usize = 4096;

    pub fn page_count(&self) -> usize {
        self.starts.len()
    }

    pub fn page_start(&self, page: usize) -> usize {
        self.starts.get(page).copied().unwrap_or(self.rows.len())
    }

    pub fn row_page(&self, row: usize) -> Option<usize> {
        (row < self.rows.len()).then(|| self.starts.partition_point(|start| *start <= row) - 1)
    }

    pub fn page_rows(&self, page: usize) -> &[LiveRow] {
        &self.rows[self.page_start(page)..self.page_start(page.saturating_add(1))]
    }

    fn paginate(&mut self) {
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

    fn append(&mut self, mut row: LiveRow) {
        let starts = row.parts();
        if starts.len() == 1 {
            self.rows.push(row);
            return;
        }
        let first = self.rows.len();
        for (i, &start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(row.text.len());
            self.rows.push(LiveRow {
                text: row.text[start..end].to_owned(),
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
        let parts = &mut self.rows[first..];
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
    }
}

impl LiveRow {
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
pub struct LiveRow {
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
        let mut sources = ReadingSources::default();
        let mut cards = Vec::<LiveCard>::new();
        if anchors.is_empty() {
            return LiveNotes { sources, cards };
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
        for row in rows {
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
                });
                if !row.embed_warning {
                    continue;
                }
            }
            let Some(card) = cards.last_mut() else {
                continue;
            };
            let value = if let Some(f) = &diagram {
                f.source.to_string()
            } else if let Some(pic) = &row.picture {
                format!("▧ {}", pic.path)
            } else {
                row.text.replace('\u{fffc}', "▧")
            };
            if value.trim().is_empty() {
                continue;
            }
            // The replacement for U+FFFC above has the same UTF-8 length.
            let mut assets = vec![];
            if let Some(pic) = row.picture {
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
            card.append(LiveRow {
                continuation: false,
                markers,
                assets,
                formats,
                links,
                task: row.task,
                text: value,
                heading: row.heading,
                depth: row.depth.saturating_sub(1),
            });
        }
        cards.retain(|c| !c.rows.is_empty());
        for card in &mut cards {
            card.paginate()
        }
        LiveNotes { sources, cards }
    }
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
