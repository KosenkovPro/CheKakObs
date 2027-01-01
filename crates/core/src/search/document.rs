use super::*;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanvasMatch {
    Node(String),
    Edge(String),
}
impl CanvasMatch {
    /// Only fields whose editor can replace a substring without retargeting a file or URL.
    pub fn editable_field<'a>(&self, board: &'a board::Board) -> Option<(&'static str, &'a str)> {
        match self {
            Self::Node(id) => match &board.nodes.get(*board.index.get(id)?)?.kind {
                board::Kind::Text { text } => Some(("text", text)),
                board::Kind::Group {
                    label: Some(label), ..
                } => Some(("group", label)),
                _ => None,
            },
            Self::Edge(id) => {
                let edge = board.edges.iter().find(|e| &e.id == id)?;
                Some(("label", edge.label.as_deref()?))
            }
        }
    }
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
    /// Reconstruct the same normalized source as the vault search, including
    /// the separators between searchable Canvas fields. Never slice raw JSON.
    pub fn with_checked_match<T>(
        &self,
        path: &str,
        hit: &Hit,
        consume: impl FnOnce(&str) -> T,
    ) -> Option<T> {
        self.with_checked_document(path, hit, |_, matched| consume(matched))
    }

    /// The entire match must belong to one addressable heading. In particular
    /// a match before the first heading must never fall back to a file link.
    pub fn checked_section_link(
        &self,
        path: &str,
        hit: &Hit,
        markdown: bool,
    ) -> Option<Result<String>> {
        self.checked_address(path, hit, false, |mark, body| {
            self.clipboard_fragment(mark, body, markdown)
        })
    }

    pub fn checked_match_uri(&self, path: &str, hit: &Hit, block: bool) -> Option<Result<String>> {
        self.checked_match_uri_for(path, hit, block, false)
    }

    pub fn checked_match_uri_for(
        &self,
        path: &str,
        hit: &Hit,
        block: bool,
        obsidian: bool,
    ) -> Option<Result<String>> {
        self.checked_address(path, hit, block, |mark, body| {
            self.note_fragment_uri(mark, body, obsidian)
        })
    }

    fn checked_address(
        &self,
        path: &str,
        hit: &Hit,
        block: bool,
        render: impl FnOnce(&crate::Bookmark, &str) -> Result<String>,
    ) -> Option<Result<String>> {
        self.checked_match_rows(path, hit, |body, row, last| {
            let mark = crate::Bookmark::covering_rows(path, body, row, last, block)?;
            render(&mark, body)
        })
    }

    /// Reuse an existing block marker without creating IDs or changing files.
    pub fn checked_block_link(
        &self,
        path: &str,
        hit: &Hit,
        markdown: bool,
    ) -> Option<Result<String>> {
        self.checked_address(path, hit, true, |mark, body| {
            self.clipboard_fragment(mark, body, markdown)
        })
    }

    fn checked_match_rows<T>(
        &self,
        path: &str,
        hit: &Hit,
        consume: impl FnOnce(&str, usize, usize) -> T,
    ) -> Option<T> {
        if !self.contains_note(path) || hit.canvas.is_some() {
            return None;
        }
        self.with_checked_document(path, hit, |body, matched| {
            let row = body[..hit.span.start]
                .bytes()
                .filter(|&b| b == b'\n')
                .count();
            let last = row
                + matched
                    .strip_suffix('\n')
                    .unwrap_or(matched)
                    .bytes()
                    .filter(|&b| b == b'\n')
                    .count();
            consume(body, row, last)
        })
    }

    /// Read one Markdown block from the exact document used for the hit.
    /// Spans crossing Canvas fields or Markdown blocks have no single paragraph.
    pub fn with_checked_paragraph<T>(
        &self,
        path: &str,
        hit: &Hit,
        consume: impl FnOnce(&str) -> T,
    ) -> Option<T> {
        self.checked_source(path, hit, |text, _, canvas| {
            let (field, range) = if let Some(doc) = canvas {
                let raw = hit.canvas_raw_span.as_ref()?;
                let (_, _, field) = doc.anchors.iter().find(|(_, id, span)| {
                    Some(id) == hit.canvas.as_ref()
                        && span.start <= raw.start
                        && raw.end <= span.end
                })?;
                (
                    &text[field.clone()],
                    raw.start - field.start..raw.end - field.start,
                )
            } else {
                (text, hit.span.clone())
            };
            let span = crate::mentions::context::paragraphs(field)(&range)?;
            let paragraph = field.get(span)?;
            if paragraph.contains('\0') {
                return None;
            }
            Some(if paragraph.contains("\r\n") {
                consume(&paragraph.replace("\r\n", "\n"))
            } else {
                consume(paragraph)
            })
        })?
    }

    fn with_checked_document<T>(
        &self,
        path: &str,
        hit: &Hit,
        consume: impl FnOnce(&str, &str) -> T,
    ) -> Option<T> {
        self.checked_source(path, hit, |source, matched, _| consume(source, matched))
    }

    fn checked_source<T>(
        &self,
        path: &str,
        hit: &Hit,
        consume: impl FnOnce(&str, &str, Option<&SearchDocument>) -> T,
    ) -> Option<T> {
        if hit.span.is_empty() || !(self.contains_note(path) || self.is_board(path)) {
            return None;
        }
        let doc = self.search_document(path, false)?;
        if let Some(revision) = doc.canvas_revision {
            if hit.revision != revision || doc.target(hit.row) != hit.canvas.as_ref() {
                return None;
            }
            // Mentions store offsets in the original projection. Search spans refer
            // to normalized text, but both carry an exact raw Canvas range.
            let range = hit.canvas_raw_span.clone()?;
            let slice = doc.text.get(range.clone())?;
            if slice.is_empty() || slice.contains('\0') {
                return None;
            }
            let matched = if range.start == 0 {
                search_body(slice)
            } else if slice.contains("\r\n") {
                slice.replace("\r\n", "\n").into()
            } else {
                slice.into()
            };
            return Some(consume(&doc.text, &matched, Some(&doc)));
        }
        let body = search_body(&doc.text);
        let matched = body.get(hit.selection_in(&body)?)?;
        (!matched.contains('\0')).then(|| consume(&body, matched, None))
    }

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
        self.board_for_hit_with_range(path, hit)
            .map(|(board, _)| board)
    }

    /// Only expose an editable range fully contained in one editable field.
    pub fn board_for_hit_with_range(
        &self,
        path: &str,
        hit: &Hit,
    ) -> Result<(board::Board, Option<std::ops::Range<usize>>)> {
        let stale = "Объект холста изменился · повторите поиск";
        let target = hit.canvas.as_ref().ok_or(stale)?;
        let board = self.board(path)?;
        let doc = self.canvas_document(path, &board, false);
        if doc.canvas_revision != Some(hit.revision) || doc.target(hit.row) != Some(target) {
            return Err(stale.into());
        }
        let location = (|| {
            let (_, text) = target.editable_field(&board)?;
            let (_, _, field) = doc.anchors.iter().find(|(_, key, _)| key == target)?;
            let raw = hit.canvas_raw_span.as_ref()?;
            if raw.is_empty() || raw.start < field.start || raw.end > field.end {
                return None;
            }
            let span = raw.start - field.start..raw.end - field.start;
            text.get(span.clone())?;
            Some(span)
        })();
        Ok((board, location))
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
        let mut offset = 0;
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
                offset += 2;
            }
            doc.anchors
                .push((row, target, offset..offset + value.len()));
            offset += value.len();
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
    /// Follow the same field boundaries and normalization as tag: queries.
    /// Fences, YAML and comments in one card cannot affect another card.
    pub(crate) fn canvas_tags(&self) -> crate::tags::NoteTags {
        let mut tags = crate::tags::NoteTags::default();
        self.visit_canvas_fields(|_, text, _, _| tags.extend_text(text));
        tags
    }

    pub(crate) fn visit_canvas_fields(
        &self,
        mut visit: impl FnMut(&CanvasMatch, &str, &str, usize),
    ) {
        for (_, target, range) in &self.anchors {
            let raw = &self.text[range.clone()];
            // The search projection removes a BOM at the document start only.
            let bom = if range.start == 0 && raw.starts_with('\u{feff}') {
                3
            } else {
                0
            };
            let text = &raw[bom..];
            if text.contains("\r\n") {
                visit(target, &text.replace("\r\n", "\n"), raw, bom);
            } else {
                visit(target, text, raw, bom);
            }
        }
    }

    // Anchors use original byte offsets for editing. Query evaluation sees
    // normalized LF and no leading BOM. Walk CRLF pairs once across all fields.
    pub(super) fn normalized_fields(&self) -> Vec<std::ops::Range<usize>> {
        if self.anchors.len() < 2 {
            return Vec::new();
        }
        let mut shift = if self.text.starts_with('\u{feff}') {
            3
        } else {
            0
        };
        let mut pairs = self.text.match_indices("\r\n").peekable();
        let mut offset = |raw: usize| {
            while pairs.peek().is_some_and(|(at, _)| *at < raw) {
                pairs.next();
                shift += 1;
            }
            raw.saturating_sub(shift)
        };
        self.anchors
            .iter()
            .map(|(_, _, r)| offset(r.start)..offset(r.end))
            .collect()
    }

    pub(super) fn target(&self, row: u32) -> Option<&CanvasMatch> {
        let i = self.anchors.partition_point(|(start, ..)| *start <= row);
        i.checked_sub(1).map(|k| &self.anchors[k].1)
    }
}
