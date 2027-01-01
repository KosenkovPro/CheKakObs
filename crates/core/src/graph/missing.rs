use super::{CanvasOrigin, Index, Kind, Layout, occurrences};
use crate::{Result, Vault, board};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

#[derive(Clone)]
enum Origin {
    Markdown(usize),
    Canvas(Arc<CanvasOrigin>),
}
pub type MissingSources = BTreeMap<(String, Option<usize>), MissingSource>;

#[derive(Clone)]
pub struct MissingSource {
    source: String,
    raw: String,
    origin: Origin,
}

#[derive(Clone)]
pub struct MissingPlan {
    link: MissingSource,
    revision: String,
    destination: String,
}

impl Index {
    // A single unresolved label may represent relative paths from different
    // directories. Only offer origins present in the visible graph.
    pub fn missing_sources(&self, layout: &Layout, position: usize) -> MissingSources {
        let mut sources = BTreeMap::new();
        let Some(node) = layout.nodes.get(position) else {
            return sources;
        };
        if !self
            .nodes
            .get(node.id)
            .is_some_and(|n| n.kind == Kind::Missing)
        {
            return sources;
        }
        let visible = layout.nodes.iter().map(|n| n.id).collect::<HashSet<_>>();
        for edge in self
            .links
            .iter()
            .filter(|e| e.to == node.id && visible.contains(&e.from))
        {
            let from = &self.nodes[edge.from];
            if edge.raw.chars().any(char::is_control) {
                continue;
            }
            let origin = match (&edge.card, edge.offset, from.kind) {
                (None, Some(at), Kind::Note) => Origin::Markdown(at),
                (Some(card), None, Kind::Canvas)
                    if card.position().is_some()
                        && !card.id.is_empty()
                        && !card.id.chars().any(char::is_control) =>
                {
                    Origin::Canvas(card.clone())
                }
                _ => continue,
            };
            let key = (
                from.path.clone(),
                edge.card.as_ref().and_then(|c| c.position()),
            );
            sources.entry(key).or_insert_with(|| MissingSource {
                source: from.path.clone(),
                raw: edge.raw.clone(),
                origin,
            });
        }
        sources
    }
}

impl MissingSource {
    // Candidate only. plan() verifies the persisted card and path before review.
    pub fn canvas_file(
        v: &Vault,
        path: &str,
        board: &board::Board,
        node: &board::Node,
    ) -> Option<Self> {
        let board::Kind::File { file, .. } = &node.kind else {
            return None;
        };
        if v.contains_note(file) || v.validate_note_path(file).is_err() {
            return None;
        }
        Self::canvas_origin(v, path, board, node, file, true)
    }

    pub fn canvas_text(
        v: &Vault,
        path: &str,
        board: &board::Board,
        node: &board::Node,
        target: &str,
    ) -> Option<Self> {
        if !matches!(node.kind, board::Kind::Text { .. })
            || target.chars().any(char::is_control)
            || !v
                .missing_candidates(path, target)?
                .iter()
                .any(|p| v.validate_note_path(p).is_ok())
        {
            return None;
        }
        Self::canvas_origin(v, path, board, node, target, false)
    }

    fn canvas_origin(
        v: &Vault,
        path: &str,
        board: &board::Board,
        node: &board::Node,
        target: &str,
        file: bool,
    ) -> Option<Self> {
        if !v.is_board(path) || node.id.is_empty() || node.id.chars().any(char::is_control) {
            return None;
        }
        Some(Self {
            source: path.into(),
            raw: target.into(),
            origin: Origin::Canvas(Arc::new(CanvasOrigin {
                id: node.id.clone(),
                site: super::CanvasSite::Node {
                    position: *board.index.get(&node.id)?,
                    file,
                },
                revision: board.file_revision().into(),
            })),
        })
    }

    pub fn target(&self) -> &str {
        &self.raw
    }

    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn card_id(&self) -> Option<&str> {
        match &self.origin {
            Origin::Canvas(card) => Some(&card.id),
            _ => None,
        }
    }
    pub fn kind(&self) -> &'static str {
        match &self.origin {
            Origin::Markdown(_) => "markdown",
            Origin::Canvas(card) if card.file() => "canvasFile",
            Origin::Canvas(_) => "canvasText",
        }
    }
    fn destination(&self, v: &Vault) -> Option<String> {
        match &self.origin {
            Origin::Markdown(_) => v.missing_note_path(&self.source, &self.raw),
            Origin::Canvas(card) if card.file() => {
                if !v.is_board(&self.source) || v.contains_note(&self.raw) {
                    return None;
                }
                let file = v.destination(&self.raw).ok()?;
                (!file.try_exists().ok()?).then(|| self.raw.clone())
            }
            Origin::Canvas(_) => v
                .is_board(&self.source)
                .then(|| v.missing_markdown_target(&self.source, &self.raw))?,
        }
    }

    pub fn plan(&self, v: &Vault) -> Result<MissingPlan> {
        let stale = "Исходная ссылка изменилась. Обновите граф";
        let revision = match &self.origin {
            Origin::Markdown(offset) => {
                let note = v.read(&self.source)?;
                if !occurrences(&note.text)
                    .iter()
                    .any(|(at, target)| at == offset && target == &self.raw)
                {
                    return Err(stale.into());
                }
                note.rev
            }
            Origin::Canvas(card) => {
                let board = v.board(&self.source)?;
                let node = board
                    .nodes
                    .get(card.position().ok_or(stale)?)
                    .ok_or(stale)?;
                if board.file_revision() != card.revision.as_ref() || node.id != card.id {
                    return Err(stale.into());
                }
                let matches = match &node.kind {
                    board::Kind::File { file, .. } if card.file() => file == &self.raw,
                    board::Kind::Text { text } if !card.file() => occurrences(text)
                        .iter()
                        .any(|(_, target)| target == &self.raw),
                    _ => false,
                };
                if !matches {
                    return Err(stale.into());
                }
                board.file_revision().to_owned()
            }
        };
        let destination = self
            .destination(v)
            .filter(|path| !path.chars().any(char::is_control))
            .ok_or("Ссылка уже разрешена или не указывает на допустимую новую заметку")?;
        v.require_recovery_name(&destination)?;
        Ok(MissingPlan {
            link: self.clone(),
            revision,
            destination,
        })
    }
}

impl MissingPlan {
    pub fn link(&self) -> &MissingSource {
        &self.link
    }
    pub fn source(&self) -> &str {
        &self.link.source
    }
    pub fn destination(&self) -> &str {
        &self.destination
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn check(&self, v: &Vault) -> Result<()> {
        let changed = match &self.link.origin {
            Origin::Markdown(_) => v.changed(self.source(), &self.revision),
            Origin::Canvas(_) => v.board_if_changed(self.source(), &self.revision)?.is_some(),
        };
        if changed || self.link.destination(v).as_deref() != Some(&self.destination) {
            return Err("Исходный документ или путь изменился. Обновите граф".into());
        }
        Ok(())
    }
}
