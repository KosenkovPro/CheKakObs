//! JSON Canvas 1.0. Never serialize this projection over the source.
mod edit;
mod export;
pub(crate) const CANVAS_LIMIT: usize = 8 * 1024 * 1024;
pub use edit::{
    Arrangement, ArrangementDraft, ArrangementImpact, BackgroundDraft, BackgroundMode,
    CanvasHistory, CanvasObjectCounts, CanvasRestore, CanvasRestoreSummary, CanvasSnapshot,
    CanvasStep, CanvasTextFormat, CanvasTextPatch, CardDraft, CardPlan, Connection, EdgeDraft,
    Geometry, NewCard, ObjectDraft, PlacementImpact, StyleDraft, TargetDraft,
};
mod card;
mod transclusion;
use super::{Result, Vault, err};
pub use card::{CardBlock, CardCode, CardFold, CardObject, CardPreview, CardStyle, NoteExcerpt};
pub use edit::{CanvasFragment, CanvasFragmentIndex, CardTask, CardTasks};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
};

#[derive(Deserialize, Debug, Default)]
pub struct Board {
    #[serde(skip)]
    revision: String,
    #[serde(skip)]
    content: [u8; 32],
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(skip)]
    pub index: HashMap<String, usize>,
}
/// Dependencies of the bounded file previews, never paths to read directly.
#[derive(Default)]
pub struct CardWatch(Vec<(String, Option<super::index::Stamp>)>);
impl CardWatch {
    /// Includes nested embeds and even dependencies without visible excerpts.
    pub fn affected_by(&self, paths: &std::collections::BTreeSet<String>) -> bool {
        self.0.iter().any(|(path, _)| paths.contains(path))
    }

    fn stamp(v: &Vault, path: &str) -> Option<super::index::Stamp> {
        let checked = v.checked(path).ok()?;
        super::index::Stamp::new(checked.metadata().ok()?)
    }
    pub fn capture(v: &Vault, board: &Board) -> Self {
        let mut files = 0;
        let mut entries = Vec::new();
        for n in &board.nodes {
            if let Kind::File { file, .. } = &n.kind {
                let stamp = Self::stamp(v, file);
                files += usize::from(stamp.is_some());
                entries.push((file.clone(), stamp));
                if files >= 64 {
                    break;
                }
            }
        }
        Self(entries)
    }
    pub fn changed(&self, v: &Vault) -> bool {
        self.0
            .iter()
            .any(|(path, stamp)| *stamp != Self::stamp(v, path))
    }
}
impl Board {
    pub fn file_revision(&self) -> &str {
        &self.revision
    }
}
#[derive(Deserialize, Debug)]
pub struct Node {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub color: Option<String>,
    #[serde(flatten)]
    pub kind: Kind,
}
#[derive(Deserialize, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Kind {
    File {
        file: String,
        subpath: Option<String>,
    },
    Text {
        text: String,
    },
    Link {
        url: String,
    },
    Group {
        label: Option<String>,
        background: Option<String>,
        #[serde(rename = "backgroundStyle")]
        background_style: Option<String>,
    },
}
#[derive(serde::Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}
impl Side {
    /// Keep a loop visible if one fixed port occupies the default automatic
    /// port. Explicit attachments always take precedence.
    pub fn loop_sides(from: Option<Self>, to: Option<Self>) -> (Self, Self) {
        use Side::*;
        match (from, to) {
            (Some(Top), None) => (Top, Right),
            (None, Some(Right)) => (Top, Right),
            _ => (from.unwrap_or(Right), to.unwrap_or(Top)),
        }
    }
}
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum End {
    None,
    Arrow,
}
fn arrow() -> End {
    End::Arrow
}
fn none() -> End {
    End::None
}
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub id: String,
    pub from_node: String,
    pub to_node: String,
    pub from_side: Option<Side>,
    pub to_side: Option<Side>,
    #[serde(default = "none")]
    pub from_end: End,
    #[serde(default = "arrow")]
    pub to_end: End,
    pub color: Option<String>,
    pub label: Option<String>,
}

impl Node {
    /// Canvas stores vault-relative paths, not Markdown links or URLs.
    pub fn image_path(&self) -> Option<&str> {
        let path = match &self.kind {
            Kind::File {
                file,
                subpath: None,
            } => file,
            Kind::Group {
                background: Some(path),
                ..
            } => path,
            _ => return None,
        };
        super::pictures::is_image(path).then_some(path)
    }
}
fn pdf_card(result: Result<crate::PdfTarget>) -> crate::ReadingLine {
    match result {
        Ok(pdf) => crate::ReadingLine {
            pdf: Some(pdf),
            ..Default::default()
        },
        Err(text) => crate::ReadingLine {
            text,
            ..Default::default()
        },
    }
}
#[cfg(test)]
#[test]
fn explicit_zero_on_audio_cards_survives_normalization() {
    for (part, source, link, explicit) in [
        ("", "", "", false),
        ("#t=0", "", "", true),
        ("t=0", "[[a.wav#t=0|clip]]", "a.wav#t=0|clip", true),
        ("", "[[a.wav|#t=0]]", "a.wav|#t=0", false),
    ] {
        let media = media_card("a.wav".into(), part, source, link)
            .media
            .unwrap();
        assert_eq!(media.time, crate::MediaTime::default());
        assert_eq!(media.explicit_time, explicit);
    }
    assert!(
        media_card("a.wav".into(), "#t=12,3", "", "")
            .media
            .is_none()
    );
}

fn media_card(file: String, part: &str, source: &str, link: &str) -> crate::ReadingLine {
    let fragment = part.strip_prefix('#').unwrap_or(part);
    let time = if fragment.is_empty() {
        Ok(crate::MediaTime::default())
    } else if fragment.starts_with("t=") && !fragment.contains(['#', '|', '&']) {
        crate::MediaTime::parse(&format!("#{fragment}"))
    } else {
        Err("Неподдерживаемый фрагмент медиафайла".to_owned())
    };
    match time {
        Ok(time) => crate::ReadingLine {
            media: Some(if source.is_empty() {
                crate::MediaEmbed {
                    path: file,
                    time,
                    explicit_time: !fragment.is_empty(),
                    caption: None,
                    size: None,
                }
            } else {
                crate::MediaEmbed::new(file, time, source, link)
            }),
            ..Default::default()
        },
        Err(text) => crate::ReadingLine {
            text,
            ..Default::default()
        },
    }
}

impl Vault {
    pub fn board_images(&self, board: &Board) -> Vec<String> {
        let mut seen = HashSet::new();
        board
            .nodes
            .iter()
            .filter_map(Node::image_path)
            .filter(|p| self.assets.contains(*p) && seen.insert(*p))
            .take(32)
            .map(str::to_owned)
            .collect()
    }
    /// Bounded previews for a single view. Only indexed Markdown may be read.
    pub fn board_previews(&self, board: &Board) -> HashMap<String, String> {
        self.board_snippets(board, false, |_, raw, _, _| {
            super::markup::plain_snippet(raw)
        })
    }

    pub fn board_cards(&self, path: &str, board: &Board) -> HashMap<String, crate::ReadingLine> {
        self.board_card_layouts(path, board)
            .into_iter()
            .map(|(id, preview)| (id, preview.line))
            .collect()
    }

    pub fn board_card_layouts(&self, path: &str, board: &Board) -> HashMap<String, CardPreview> {
        self.board_watched_layouts(path, board).0
    }

    pub fn board_watched_layouts(
        &self,
        path: &str,
        board: &Board,
    ) -> (HashMap<String, CardPreview>, CardWatch) {
        let mut watch = CardWatch::capture(self, board);
        let mut cards = self.board_snippets(board, true, |kind, raw, source, truncated| {
            if let Kind::Text { text } = kind
                && raw == text
                && let Some(line) = self.card_embed(path, text)
            {
                return CardPreview::from(line);
            }
            if let Kind::File { file, subpath } = kind {
                let revision = source.map(|(note, _)| note.rev.as_str());
                let mut preview = if subpath.as_deref().is_none_or(str::is_empty) {
                    let clean = raw.replace("\r\n", "\n");
                    card::render_sourced(
                        self,
                        file,
                        crate::properties::body(&clean),
                        truncated,
                        revision,
                    )
                } else {
                    card::render_sourced(self, file, raw, truncated, revision)
                };
                if let Some((note, start)) = source {
                    preview.note_tasks = crate::Task::for_card(note, start, &preview.blocks);
                }
                preview.truncated = truncated;
                return preview;
            }
            let mut preview =
                card::render_sourced(self, path, raw, truncated, Some(board.file_revision()));
            if let Kind::Text { text } = kind {
                preview.tasks = CardTasks::parse(text);
                preview.truncated = truncated;
            }
            preview
        });
        // Canvas file nodes are vault-root paths, not Markdown links.
        // Never reinterpret a literal percent escape or '#' in the filename.
        for node in &board.nodes {
            let Kind::File { file, subpath } = &node.kind else {
                continue;
            };
            let Some(kind) = self.local_media(file) else {
                continue;
            };
            let part = subpath.as_deref().unwrap_or_default();
            let line = match kind {
                crate::LocalMedia::Picture => continue,
                crate::LocalMedia::Pdf => {
                    pdf_card(crate::PdfTarget::new(file.clone()).fragment(part))
                }
                crate::LocalMedia::Audio | crate::LocalMedia::Video => {
                    media_card(file.clone(), part, "", "")
                }
            };
            cards.insert(node.id.clone(), CardPreview::from(line));
        }
        transclusion::expand(self, board, &mut cards, &mut watch);
        (cards, watch)
    }

    fn card_embed(&self, path: &str, text: &str) -> Option<crate::ReadingLine> {
        let raw = Self::card_source(text)?;
        if let Some(Ok(picture)) = self.picture(path, &raw) {
            return Some(crate::ReadingLine {
                picture: Some(picture),
                ..Default::default()
            });
        }
        if let Some(target) = self.pdf_embed(path, &raw) {
            return Some(pdf_card(target));
        }
        let source = raw.strip_prefix('!')?;
        let (r, _, link) = crate::graph::visible_links(source, source).next()?;
        if r != (0..source.len()) {
            return None;
        }
        let file = self
            .audio_target(path, link)
            .or_else(|| self.video_target(path, link))?;
        Some(match file {
            Ok(file) => media_card(
                file,
                crate::references::address(link)
                    .split_once('#')
                    .map_or("", |(_, s)| s),
                source,
                link,
            ),
            Err(text) => crate::ReadingLine {
                text,
                ..Default::default()
            },
        })
    }

    fn card_source(text: &str) -> Option<String> {
        if !text.trim().contains(['\n', '\r']) {
            return text
                .trim()
                .starts_with("![")
                .then(|| text.trim().to_owned());
        }
        if !text.contains("![") || !text.contains("]:") {
            return None;
        }
        let defined = crate::defined_links::Defined::parse(text);
        let mut single = None;
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            let start = at;
            at += line.len();
            if line.trim().is_empty() || defined.overlaps(&(start..at)) {
                continue;
            }
            if single.is_some() {
                return None;
            }
            single =
                Some(defined.embed(start + line.len() - line.trim_start().len(), line.trim())?);
        }
        single
    }

    fn board_snippets<T>(
        &self,
        board: &Board,
        link_tasks: bool,
        render: impl Fn(&Kind, &str, Option<(&crate::Note, usize)>, bool) -> T,
    ) -> HashMap<String, T> {
        let mut files = 0;
        let mut fragment_budget = 2 * 1024 * 1024usize;
        let mut extra_chars = if link_tasks { 2 * 1024 * 1024usize } else { 0 };
        let mut task_budget = if link_tasks { 2 * 1024 * 1024usize } else { 0 };
        // Resolving a Bases fence must not exhaust the budget for later checkboxes.
        let mut base_budget = task_budget;
        let mut output = HashMap::new();
        for n in &board.nodes {
            let mut source = None;
            let cap = 1024 + extra_chars.min(15 * 1024);
            let mut raw = match &n.kind {
                Kind::Text { text } => text.chars().take(cap + 1).collect(),
                Kind::File { file, subpath } if files < 64 => {
                    let Ok(path) = self.checked(file) else {
                        continue;
                    };
                    files += 1;
                    let Ok(mut f) = self.open_move_input(&path) else {
                        continue;
                    };
                    let mut buf = Vec::new();
                    if let Some(fragment) = subpath.as_deref().filter(|s| !s.is_empty()) {
                        // Require a complete note so a truncated section cannot
                        // resolve to the wrong heading or hide a closing fence.
                        if !fragment.starts_with('#') || fragment_budget == 0 {
                            continue;
                        }
                        let limit = fragment_budget.min(256 * 1024);
                        let read = f.take((limit + 1) as u64).read_to_end(&mut buf);
                        fragment_budget = fragment_budget.saturating_sub(buf.len());
                        if read.is_err() || buf.len() > limit {
                            continue;
                        }
                        let Ok(raw) = std::str::from_utf8(&buf) else {
                            continue;
                        };
                        let Ok(note) = Self::decode_note(file, raw, self.revision(file, &buf))
                        else {
                            continue;
                        };
                        let Some((snippet, start)) =
                            transclusion::section(&note.text, fragment, cap)
                        else {
                            continue;
                        };
                        source = Some((note, start));
                        snippet
                    } else {
                        if f.by_ref()
                            .take((4 * (cap + 1)) as u64)
                            .read_to_end(&mut buf)
                            .is_err()
                            || buf.contains(&0)
                        {
                            continue;
                        }
                        let tasks = link_tasks
                            && buf
                                .windows(3)
                                .any(|s| matches!(s, b"[ ]" | b"[x]" | b"[X]"));
                        let fence = link_tasks
                            && buf.windows(4).any(|s| s.eq_ignore_ascii_case(b"base"))
                            && buf.windows(3).any(|s| matches!(s, b"```" | b"~~~"));
                        if tasks || fence {
                            let budget = if tasks {
                                &mut task_budget
                            } else {
                                &mut base_budget
                            };
                            let limit = (*budget).min(256 * 1024);
                            if limit >= buf.len() {
                                let mut full = buf.clone();
                                let read = f
                                    .take((limit + 1 - buf.len()) as u64)
                                    .read_to_end(&mut full);
                                *budget = budget.saturating_sub(full.len());
                                if read.is_ok()
                                    && full.len() <= limit
                                    && let Ok(raw) = std::str::from_utf8(&full)
                                    && let Ok(note) =
                                        Self::decode_note(file, raw, self.revision(file, &full))
                                {
                                    let body = crate::properties::body(&note.text);
                                    let start =
                                        note.text[..note.text.len() - body.len()].lines().count();
                                    let prefix = raw
                                        .trim_start_matches('\u{feff}')
                                        .chars()
                                        .take(cap)
                                        .collect::<String>()
                                        .replace("\r\n", "\n");
                                    let shown = crate::properties::body(&prefix);
                                    if start == prefix[..prefix.len() - shown.len()].lines().count()
                                        && body.starts_with(shown)
                                    {
                                        source = Some((note, start));
                                    }
                                }
                            }
                        }
                        String::from_utf8_lossy(&buf)
                            .trim_start_matches('\u{feff}')
                            .chars()
                            .take(cap + 1)
                            .collect::<String>()
                    }
                }
                _ => continue,
            };
            let truncated = if let Some((end, _)) = raw.char_indices().nth(cap) {
                raw.truncate(end);
                true
            } else {
                false
            };
            extra_chars = extra_chars.saturating_sub(raw.chars().count().saturating_sub(1024));
            output.insert(
                n.id.clone(),
                render(
                    &n.kind,
                    &raw,
                    source.as_ref().map(|(note, row)| (note, *row)),
                    truncated,
                ),
            );
        }
        output
    }

    pub fn is_board(&self, path: &str) -> bool {
        self.canvases.contains(path)
    }
    pub fn board_target(&self, from: &str, link: &str) -> Option<Result<String>> {
        let name = crate::references::path_part(link).trim();
        if !percent_encoding::percent_decode_str(name)
            .decode_utf8()
            .ok()?
            .to_ascii_lowercase()
            .ends_with(".canvas")
        {
            return None;
        }
        self.attachment_target(from, name)
    }
    pub fn board_stamp(&self, path: &str) -> Option<(u64, std::time::SystemTime)> {
        if !self.is_board(path) {
            return None;
        }
        let m = self.checked_entry(path).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    }

    pub fn board(&self, path: &str) -> Result<Board> {
        self.decode_board(path, &self.board_bytes(path)?)
    }
    pub fn board_revision_matches(&self, path: &str, revision: &str) -> bool {
        self.board_bytes(path)
            .is_ok_and(|bytes| self.revision(path, &bytes) == revision)
    }
    pub fn board_if_changed(&self, path: &str, revision: &str) -> Result<Option<Board>> {
        let bytes = self.board_bytes(path)?;
        if self.revision(path, &bytes) == revision {
            return Ok(None);
        }
        self.decode_board(path, &bytes).map(Some)
    }
    pub(crate) fn board_bytes(&self, path: &str) -> Result<Vec<u8>> {
        if !self.is_board(path) {
            return Err("Холст не найден".into());
        }
        const LIMIT: u64 = CANVAS_LIMIT as u64;
        self.structured_bytes(path, LIMIT, "Холст больше 8 МиБ")
    }
    pub(crate) fn decode_board(&self, path: &str, bytes: &[u8]) -> Result<Board> {
        let mut board: Board =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
                .map_err(|e| format!("{path} · {e}"))?;
        board.revision = self.revision(path, bytes);
        board.content = *blake3::hash(bytes).as_bytes();
        let mut ids = HashSet::new();
        for (i, n) in board.nodes.iter().enumerate() {
            if n.width == 0 || n.height == 0 || board.index.insert(n.id.clone(), i).is_some() {
                return Err(format!("Проверьте размер или ID карточки · {}", n.id));
            }
        }
        for e in &board.edges {
            if !ids.insert(&e.id)
                || !board.index.contains_key(&e.from_node)
                || !board.index.contains_key(&e.to_node)
            {
                return Err(format!("Проверьте связь · {}", e.id));
            }
        }
        Ok(board)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn board_order_optional_fields_and_untouched_source() {
        let dir = tempfile::tempdir().unwrap();
        let data = r##"{"custom":123,"nodes":[
        {"id":"g","type":"group","x":-500,"y":0,"width":940,"height":120,"background":"img.svg","backgroundStyle":"ratio"},
        {"id":"a","type":"text","x":-450,"y":0,"width":110,"height":50,"text":"**А**","extra":false},
        {"id":"b","type":"file","file":"Б.md","subpath":"#^б","x":0,"y":0,"width":110,"height":50},
        {"id":"c","type":"link","url":"https://example.org","x":240,"y":0,"width":110,"height":50}],
        "edges":[{"id":"e","fromNode":"a","toNode":"b"},{"id":"f","fromNode":"b","fromEnd":"arrow","toNode":"c","toEnd":"none","toSide":"left","color":"#12AB34","label":"подпись"}]}"##;
        let path = dir.path().join("A B.CANVAS");
        fs::write(&path, format!("\u{feff}{data}")).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        assert_eq!(
            v.board_target("A.md", "A%20B.CANVAS|text")
                .unwrap()
                .unwrap(),
            "A B.CANVAS"
        );
        let board = v.board("A B.CANVAS").unwrap();
        assert_eq!(board.nodes[0].x, -500);
        assert!(matches!(board.nodes[0].kind, Kind::Group { .. }));
        assert_eq!(board.index["b"], 2);
        let [a, b] = board.edges.as_slice() else {
            panic!()
        };
        assert_eq!((a.from_end, a.to_end), (End::None, End::Arrow));
        assert_eq!(
            (b.from_end, b.to_end, b.to_side),
            (End::Arrow, End::None, Some(Side::Left))
        );
        assert_eq!(b.label.as_deref(), Some("подпись"));
        assert_eq!(fs::read_to_string(path).unwrap(), format!("\u{feff}{data}"));
    }
    #[test]
    fn board_images_are_exact_indexed_paths_only() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("media")).unwrap();
        fs::write(d.path().join("media/a#b.svg"), "test").unwrap();
        fs::write(d.path().join("A.canvas"),r#"{"nodes":[
            {"id":"a","type":"group","background":"media/a#b.svg","x":0,"y":0,"width":200,"height":120},
            {"id":"b","type":"file","file":"media/a#b.svg","x":0,"y":0,"width":200,"height":120},
            {"id":"c","type":"file","file":"../media/a#b.svg","x":0,"y":0,"width":200,"height":120},
            {"id":"d","type":"file","file":"a#b.svg","x":0,"y":0,"width":200,"height":120},
            {"id":"e","type":"file","file":"https://example.org/a.png","x":0,"y":0,"width":200,"height":120},
            {"id":"f","type":"link","url":"https://example.org/image.jpg","x":0,"y":0,"width":200,"height":120}
        ]}"#).unwrap();
        let v = Vault::open(d.path()).unwrap();
        let board = v.board("A.canvas").unwrap();
        assert_eq!(v.board_images(&board), ["media/a#b.svg"]);
        assert!(v.image_bytes("../media/a#b.svg").is_err());
        assert!(v.image_bytes("https://example.org/a.png").is_err());
        assert!(v.image_bytes("a#b.svg").is_err());
    }
    #[test]
    fn tree_pages_collapse_and_restricted_previews() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        fs::create_dir(d.join("B")).unwrap();
        fs::create_dir(d.join(".hidden")).unwrap();
        fs::write(d.join(".hidden/private.md"), "hidden").unwrap();
        fs::write(d.join("A.md"), "**preview**").unwrap();
        fs::write(d.join("C.md"), "").unwrap();
        fs::write(d.join("B/Z.canvas"),r#"{"nodes":[
            {"id":"a","type":"file","file":"A.md","x":0,"y":0,"width":20,"height":10},
            {"id":"b","type":"file","file":".hidden/private.md","x":20,"y":0,"width":20,"height":10},
            {"id":"c","type":"file","file":"B/../A.md","x":40,"y":0,"width":20,"height":10}]}"#).unwrap();
        let v = Vault::open(d).unwrap();
        assert_eq!(
            v.tree(&Default::default(), 0),
            ["A.md", "B/", "B/Z.canvas", "C.md"]
        );
        assert_eq!(v.tree(&Default::default(), 2), ["B/Z.canvas", "C.md"]);
        assert_eq!(v.tree(&["B/".into()].into(), 0), ["A.md", "B/", "C.md"]);
        let previews = v.board_previews(&v.board("B/Z.canvas").unwrap());
        assert_eq!(previews.len(), 1);
        assert_eq!(previews["a"], "preview");
    }
    #[test]
    fn markdown_cards_only_embed_complete_local_images() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        fs::create_dir(d.join("Boards")).unwrap();
        fs::write(d.join("Map A.png"), [1, 2, 3]).unwrap();
        fs::write(
            d.join("File.md"),
            "\u{feff}---\r\nkey: [[Hidden]]\r\n---\r\n**Body**",
        )
        .unwrap();
        let canvas = r#"{"nodes":[
            {"id":"a","type":"text","text":"![[../Map A.png|120]]","x":0,"y":0,"width":200,"height":120},
            {"id":"b","type":"text","text":"![80x60](../Map%20A.png)","x":0,"y":0,"width":200,"height":120},
            {"id":"c","type":"text","text":"![](https://example.org/a.png)","x":0,"y":0,"width":20,"height":20},
            {"id":"d","type":"text","text":"![[../../Map A.png]]","x":0,"y":0,"width":20,"height":20},
            {"id":"e","type":"text","text":"`![[../Map A.png]]`","x":0,"y":0,"width":20,"height":20},
            {"id":"f","type":"file","file":"File.md","x":0,"y":0,"width":20,"height":20}
        ]}"#;
        let path = "Boards/Map.canvas";
        fs::write(d.join(path), canvas).unwrap();
        let vault = Vault::open(d).unwrap();
        let cards = vault.board_cards(path, &vault.board(path).unwrap());
        for (id, size) in [("a", (120, None)), ("b", (80, Some(60)))] {
            let pic = cards[id].picture.as_ref().unwrap();
            assert_eq!(pic.path, "Map A.png");
            assert_eq!(pic.size, Some(size));
        }
        for id in ["c", "d", "e", "f"] {
            assert!(cards[id].picture.is_none() && cards[id].spans.is_empty());
        }
        assert_eq!(cards["f"].text, "Body");
        assert_eq!(fs::read(d.join(path)).unwrap(), canvas.as_bytes());
    }
    #[test]
    fn markdown_fragment_cards_respect_sections_and_file_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let text = "\u{feff}---\r\nkey: metadata\r\n---\r\n# Начало\r\nЧужой\r\n## Первый раздел\r\n**Верфь**\r\n## Другой\r\nЗалив ^bay\r\n\r\nКонец\r\n";
        fs::write(d.join("Карта.md"), text).unwrap();
        fs::write(
            d.join("Huge.md"),
            format!("# Huge\n{}", "a".repeat(256 * 1024)),
        )
        .unwrap();
        let canvas = r##"{"nodes":[
            {"id":"h","type":"file","file":"Карта.md","subpath":"#Начало#Первый%20раздел","x":0,"y":0,"width":20,"height":10},
            {"id":"b","type":"file","file":"Карта.md","subpath":"#^bay","x":0,"y":0,"width":20,"height":10},
            {"id":"m","type":"file","file":"Карта.md","subpath":"#Missing","x":0,"y":0,"width":20,"height":10},
            {"id":"t","type":"file","file":"../Карта.md","subpath":"#Начало","x":0,"y":0,"width":20,"height":10},
            {"id":"l","type":"file","file":"Huge.md","subpath":"#Huge","x":0,"y":0,"width":20,"height":10}]}"##;
        fs::write(d.join("Board.canvas"), canvas).unwrap();
        let v = Vault::open(d).unwrap();
        let previews = v.board_previews(&v.board("Board.canvas").unwrap());
        assert_eq!(previews.len(), 2, "{previews:?}");
        assert_eq!(previews["h"], "## Первый раздел\nВерфь");
        assert_eq!(previews["b"], "Залив");
        assert_eq!(fs::read(d.join("Карта.md")).unwrap(), text.as_bytes());
        assert_eq!(fs::read(d.join("Board.canvas")).unwrap(), canvas.as_bytes());
    }
    #[test]
    fn rejects_dangling_and_duplicate_ids_and_unindexed_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.canvas");
        fs::write(&path, "{}").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        assert!(v.board("A.canvas").unwrap().nodes.is_empty());
        assert!(v.board("../A.canvas").is_err());
        let node = r#"{"id":"a","type":"text","x":0,"y":0,"width":1,"height":1,"text":"X"}"#;
        for data in [
            format!(r#"{{"nodes":[{node},{node}]}}"#),
            r#"{"edges":[{"id":"e","fromNode":"a","toNode":"b"}]}"#.into(),
        ] {
            fs::write(&path, &data).unwrap();
            assert!(v.board("A.canvas").is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), data);
        }
    }
}
