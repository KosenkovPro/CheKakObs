use super::*;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanvasMatch {
    Node(String),
    Edge(String),
}
#[derive(Default)]
pub(crate) struct SearchDocument {
    pub text: String,
    pub(crate) canvas_revision: Option<blake3::Hash>,
    pub(crate) anchors: Vec<(u32, CanvasMatch, std::ops::Range<usize>)>,
}
impl From<String> for SearchDocument {
    fn from(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}
impl Vault {
    pub fn search_attachment(&self, path: &str) -> Result<PathBuf> {
        if self.assets.contains(path) || self.other_files.contains(path) {
            let file = self.root.join(path);
            if file.is_file() && file.canonicalize().map_err(err)? == file {
                return Ok(file);
            }
        }
        Err(format!("Недоступно · {path}"))
    }
    pub(crate) fn search_document(&self, path: &str, only_path: bool) -> Option<SearchDocument> {
        if only_path {
            return Some(SearchDocument::default());
        }
        if !self.is_board(path) {
            return fs::read_to_string(self.checked(path).ok()?)
                .ok()
                .map(Into::into);
        }
        let board = self.board(path).ok()?;
        Some(self.canvas_document(path, &board, true))
    }

    /// Check the exact searchable projection, then display this same parsed
    /// board. Moving or styling a card must not invalidate a search result.
    pub fn board_for_hit(&self, path: &str, hit: &Hit) -> Result<board::Board> {
        let stale = "Объект холста изменился · повторите поиск";
        let target = hit.canvas.as_ref().ok_or(stale)?;
        let board = self.board(path)?;
        let doc = self.canvas_document(path, &board, false);
        if doc.canvas_revision != Some(hit.revision) || doc.target(hit.row) != Some(target) {
            return Err(stale.into());
        }
        Ok(board)
    }

    pub(crate) fn canvas_document(
        &self,
        path: &str,
        board: &board::Board,
        collect_text: bool,
    ) -> SearchDocument {
        use board::Kind;
        let mut doc = SearchDocument::default();
        let mut row = 0;
        // A query can span multiple nodes. Include ordering, types and edge
        // endpoints as well as text, so reusing an ID cannot redirect a hit.
        let mut state = blake3::Hasher::new();
        state
            .update(self.root.as_os_str().as_encoded_bytes())
            .update(&[0])
            .update(path.as_bytes())
            .update(&[0]);
        let mut append = |value: &str, target: CanvasMatch, fields: &[&str]| {
            if value.trim().is_empty() {
                return;
            }
            for field in fields {
                state
                    .update(&(field.len() as u64).to_le_bytes())
                    .update(field.as_bytes());
            }
            // Validation needs identical row offsets and revision, but no
            // second copy of the searchable text on the UI thread.
            if !doc.anchors.is_empty() {
                if collect_text {
                    doc.text.push_str("\n\n");
                }
                row += 2;
            }
            let start = doc.text.len();
            doc.anchors.push((row, target, start..start + value.len()));
            row += value.bytes().filter(|&b| b == b'\n').count() as u32;
            if collect_text {
                doc.text.push_str(value);
            }
        };
        for n in &board.nodes {
            let target = CanvasMatch::Node(n.id.clone());
            match &n.kind {
                Kind::Text { text } => append(text, target, &["text", &n.id, text]),
                Kind::File { file, subpath } => {
                    let subpath = subpath.as_deref().unwrap_or_default();
                    append(
                        &format!("{file}{subpath}"),
                        target,
                        &["file", &n.id, file, subpath],
                    )
                }
                Kind::Group {
                    label: Some(label), ..
                } => append(label, target, &["group", &n.id, label]),
                Kind::Link { url } => append(url, target, &["link", &n.id, url]),
                _ => {}
            }
        }
        for edge in &board.edges {
            if let Some(label) = &edge.label {
                append(
                    label,
                    CanvasMatch::Edge(edge.id.clone()),
                    &["edge", &edge.id, &edge.from_node, &edge.to_node, label],
                )
            }
        }
        doc.canvas_revision = Some(state.finalize());
        doc
    }
}
impl SearchDocument {
    pub(super) fn target(&self, row: u32) -> Option<&CanvasMatch> {
        let i = self.anchors.partition_point(|(start, ..)| *start <= row);
        i.checked_sub(1).map(|k| &self.anchors[k].1)
    }
}
