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
pub struct LiveRow {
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
                });
                if !row.embed_warning {
                    continue;
                }
            }
            let Some(card) = cards.last_mut() else {
                continue;
            };
            if card.rows.len() > 16 {
                continue;
            }
            let mut value = if let Some(f) = &diagram {
                f.source.to_string()
            } else if let Some(pic) = &row.picture {
                format!("▧ {}", pic.path)
            } else {
                row.text.replace('\u{fffc}', "▧")
            };
            if value.trim().is_empty() {
                continue;
            }
            if card.rows.len() == 16 {
                value = "…".into();
            }
            // The replacement for U+FFFC above has the same UTF-8 length.
            // Never make a truncated caption or the ellipsis interactive.
            let visible = if card.rows.len() == 16 {
                0
            } else {
                value
                    .char_indices()
                    .nth(512)
                    .map_or(value.len(), |(end, _)| end)
            };
            let shown = if visible < value.len() {
                visible + '…'.len_utf8()
            } else {
                visible
            };
            let mut assets = vec![];
            if visible > 0
                && let Some(pic) = row.picture
            {
                assets.push((0..shown, LiveAsset::Picture(pic)));
            }
            if visible > 0
                && let Some(f) = diagram
            {
                assets.push((0..shown, LiveAsset::Formula(f)));
            }
            let mut links = vec![];
            let mut last = 0;
            for (range, span) in row.spans {
                if let Inline::Picture(pic) = span {
                    if range.end <= visible
                        && !range.is_empty()
                        && value.get(range.clone()).is_some()
                    {
                        assets.push((range, LiveAsset::Picture(pic)));
                    }
                    continue;
                }
                if let Inline::Formula(f) = span {
                    if visible > 0 && f.kind == FigureKind::Display && range == (0..value.len()) {
                        assets.push((0..shown, LiveAsset::Formula(f)));
                    } else if range.end <= visible
                        && !range.is_empty()
                        && value.get(range.clone()).is_some()
                    {
                        assets.push((range, LiveAsset::Formula(f)));
                    }
                    continue;
                }
                if let Inline::Link { from, target } = span
                    && range.start >= last
                    && range.end <= visible
                    && !range.is_empty()
                    && value.get(range.clone()).is_some()
                {
                    last = range.end;
                    links.push(LiveLink {
                        range,
                        from,
                        target,
                    });
                }
            }
            if visible > 0 && visible < value.len() {
                let end = visible;
                value.truncate(end);
                value.push('…');
            }
            let formats = row
                .formats
                .into_iter()
                .filter_map(|(range, style)| {
                    let range = range.start..range.end.min(visible);
                    (!range.is_empty() && value.get(range.clone()).is_some())
                        .then_some((range, style))
                })
                .collect();
            card.rows.push(LiveRow {
                assets,
                formats,
                links,
                task: if card.rows.len() == 16 {
                    None
                } else {
                    row.task
                },
                text: value,
                heading: row.heading,
                depth: row.depth.saturating_sub(1),
            });
        }
        cards.retain(|c| !c.rows.is_empty());
        LiveNotes { sources, cards }
    }
}

#[test]
fn nested_card_figures_links_and_truncation() {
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
        [FigureKind::Inline, FigureKind::Display, FigureKind::Mermaid]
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
    let clipped = format!("{}[[./Цель|никогда]]", "Я".repeat(510));
    std::fs::write(dir.path().join("D/B.md"), format!("![[./C]]\n{clipped}")).unwrap();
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
    assert!(rows.last().unwrap().text.ends_with('…'));
    assert!(rows.last().unwrap().links.is_empty());
}

#[test]
fn live_formats_cover_visible_utf8_and_leave_ellipsis_plain() {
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
    let clipped = &rows[1];
    assert_eq!(clipped.formats, vec![(0..512 * 4, Format::Highlight)]);
    assert_eq!(&clipped.text[512 * 4..], "…");
    assert_eq!(rows[16].text, "…");
    assert!(rows[16].formats.is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("B.md")).unwrap(),
        source
    );
}
