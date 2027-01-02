//! Local CLI inventory and opt-in Canvas search. Attachments are metadata only.
use super::*;

/// Only the local CLI can opt in. Never add attachment names or canvas
/// projections to the Markdown index shared with the standalone MCP server.
pub struct LocalSearch<'a> {
    inventory: LocalInventory<'a>,
    query: &'a NoteQuery,
}

impl VaultReader {
    pub fn local_search<'a>(
        &'a mut self,
        query: &'a NoteQuery,
        canvas: bool,
        attachments: bool,
    ) -> Result<LocalSearch<'a>> {
        let vault = self.refresh_local(
            || false,
            |v| {
                let mut selected = Vault {
                    root: v.root.clone(),
                    restricted_inputs: true,
                    ..Default::default()
                };
                if canvas {
                    selected.canvases = std::mem::take(&mut v.canvases);
                }
                if attachments && query.includes_files() {
                    selected.assets = std::mem::take(&mut v.assets);
                }
                selected
            },
        )?;
        Ok(LocalSearch {
            inventory: LocalInventory { owner: self, vault },
            query,
        })
    }
}

impl LocalSearch<'_> {
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        let v = &self.inventory.vault;
        self.inventory
            .owner
            .paths()
            .chain(
                v.canvases
                    .iter()
                    .map(String::as_str)
                    .filter(|p| safe_name(p)),
            )
            .chain(
                v.assets
                    .iter()
                    .map(String::as_str)
                    .filter(move |p| safe_name(p) && self.query.accepts_metadata(p)),
            )
            .filter(move |p| self.query.possible(p))
    }

    pub fn matches(&self, path: &str, context: bool) -> Result<Option<DocumentMatches>> {
        let reader = self.inventory.owner;
        let v = &self.inventory.vault;
        let doc = if v.is_board(path) {
            if self.inventory.metadata(path).is_err() {
                reader.check()?;
                return Ok(None);
            }
            if self.query.path_only() {
                crate::search::SearchDocument::default()
            } else {
                let board = v.board(path);
                reader.check()?;
                // As in the desktop, a malformed board has no searchable body.
                let Ok(board) = board else { return Ok(None) };
                v.canvas_document(path, &board, true)
            }
        } else if v.assets.contains(path) {
            if !self.query.accepts_metadata(path) {
                return Ok(None);
            }
            if self.inventory.metadata(path).is_err() {
                reader.check()?;
                return Ok(None);
            }
            crate::search::SearchDocument::default()
        } else {
            reader.read(path)?.0.into()
        };
        self.query
            .document_matches(path, doc, context && !v.assets.contains(path))
    }
}

pub struct LocalInventory<'a> {
    owner: &'a VaultReader,
    vault: Vault,
}

impl VaultReader {
    /// Resolve a literal desktop target without granting access to attachment contents.
    pub fn desktop_document(
        &mut self,
        path: &str,
        fragment: Option<&str>,
        obsidian: bool,
    ) -> Result<(&'static str, String)> {
        if !safe_name(path) || !crate::launch::is_document_path(path) {
            return Err("Укажите относительный путь к поддерживаемому документу".into());
        }
        let mut inventory;
        let v = if fragment.is_none() && path.to_ascii_lowercase().ends_with(".md") {
            self.select(path)?;
            verified_input(&self.index.canonical_file(path)?, LIMIT)?;
            &self.index
        } else {
            inventory = self.inventory()?;
            inventory.metadata(path)?;
            inventory.vault.restricted_inputs = true;
            &inventory.vault
        };
        let kind = v
            .document_kind_at(path)
            .ok_or("Тип документа не поддерживается")?;
        let uri = if let Some(fragment) = fragment {
            v.checked_fragment_uri(path, fragment, obsidian)?
        } else {
            v.document_uri(path, obsidian)
                .ok_or("Не удалось создать ссылку на документ")?
        };
        self.check()?;
        Ok((kind, uri))
    }

    pub fn desktop_search_uri(&self, query: &str, case: bool, obsidian: bool) -> Result<String> {
        self.check()?;
        Vault {
            root: self.root.clone(),
            ..Default::default()
        }
        .search_uri(query, case, obsidian)
    }

    /// The local CLI can explicitly include Canvas without broadening the
    /// Markdown-only index that is shared with the read-only MCP interface.
    pub fn visit_local_tags(
        &mut self,
        canvas: bool,
        mut emit: impl FnMut(&str, crate::tags::NoteTags) -> Result<()>,
    ) -> Result<()> {
        let boards = self.refresh_local(
            || false,
            |v| Vault {
                root: v.root.clone(),
                canvases: std::mem::take(&mut v.canvases),
                restricted_inputs: true,
                ..Default::default()
            },
        )?;
        for path in self.paths() {
            let (text, _) = self.read(path).map_err(|e| format!("{path} · {e}"))?;
            emit(path, crate::tags::NoteTags::parse(&text))?;
        }
        if canvas {
            for path in &boards.canvases {
                let tags = self.read_canvas_tags(&boards, path)?;
                emit(path, tags)?;
            }
        }
        self.check()
    }

    /// Only the local CLI opts in. Keep Canvas out of the reader's note index.
    pub fn local_canvas_backlinks(&mut self, target: &str) -> Result<BTreeMap<String, usize>> {
        let mut results = BTreeMap::new();
        self.visit_canvas_links(|source, note| {
            if note == target {
                *results.entry(source.to_owned()).or_default() += 1;
            }
        })?;
        self.file(target)?;
        Ok(results)
    }

    pub fn local_canvas_targets(&mut self) -> Result<std::collections::BTreeSet<String>> {
        let mut targets = std::collections::BTreeSet::new();
        self.visit_canvas_links(|_, note| {
            targets.insert(note.to_owned());
        })?;
        targets.retain(|note| self.file(note).is_ok());
        Ok(targets)
    }

    fn visit_canvas_links(&mut self, mut emit: impl FnMut(&str, &str)) -> Result<()> {
        let boards = self.refresh_local(
            || false,
            |v| Vault {
                root: v.root.clone(),
                paths: v.paths.clone(),
                // Resolve names against the same attachment inventory as the graph.
                // No attachment content is opened.
                assets: v.assets.clone(),
                canvases: std::mem::take(&mut v.canvases),
                restricted_inputs: true,
                ..Default::default()
            },
        )?;
        let index = boards.path_index();
        for path in &boards.canvases {
            self.check()?;
            if !safe_name(path) {
                return Err(UNAVAILABLE.into());
            }
            let board = boards.board(path).map_err(|e| format!("{path} · {e}"))?;
            let mut visit = |raw: &str, file_card: bool| {
                if let Some(note) = index.note_destination(path, raw, file_card) {
                    emit(path, note);
                }
            };
            for node in &board.nodes {
                use crate::board::Kind;
                match &node.kind {
                    Kind::File { file, .. } => visit(file, true),
                    Kind::Text { text } => {
                        for (_, _, raw) in crate::defined_links::occurrences(text) {
                            visit(raw, false);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.check()
    }

    pub fn local_canvas_tags(&self, path: &str) -> Result<crate::tags::NoteTags> {
        let mut inventory = self.inventory()?;
        inventory.vault.restricted_inputs = true;
        self.read_canvas_tags(&inventory.vault, path)
    }

    fn read_canvas_tags(&self, boards: &Vault, path: &str) -> Result<crate::tags::NoteTags> {
        if !safe_name(path) || !boards.is_board(path) {
            return Err(UNAVAILABLE.into());
        }
        self.check()?;
        let tags = boards
            .tags_for_file(path)
            .map_err(|e| format!("{path} · {e}"))?;
        self.check()?;
        Ok(tags)
    }

    pub fn inventory(&self) -> Result<LocalInventory<'_>> {
        self.check()?;
        let vault = Vault::open(&self.root)?;
        self.check()?;
        if self.root != vault.root {
            return Err("Папка хранилища изменилась".into());
        }
        Ok(LocalInventory { owner: self, vault })
    }
}

impl LocalInventory<'_> {
    /// Local commands may select a non-note by its full filename. Never
    /// silently choose an attachment over a similarly named Markdown note.
    pub fn resolve_file(&self, name: &str) -> Result<String> {
        use unicode_normalization::UnicodeNormalization;
        self.owner.check()?;
        let v = &self.vault;
        let normalize = |s: &str| s.nfc().collect::<String>().to_lowercase();
        let key = normalize(name);
        let mut files = v
            .assets
            .iter()
            .chain(&v.canvases)
            .chain(&v.other_files)
            .filter(|path| {
                let candidate = if name.contains('/') {
                    path.as_str()
                } else {
                    path.rsplit('/').next().unwrap_or_default()
                };
                safe_name(path) && normalize(candidate) == key
            });
        let path = if let Some(hit) = files.next() {
            let note = format!("{key}.md");
            if files.next().is_some()
                || v.paths.iter().any(|path| {
                    let candidate = if name.contains('/') {
                        path.as_str()
                    } else {
                        path.rsplit('/').next().unwrap_or_default()
                    };
                    normalize(candidate) == note
                })
            {
                return Err("Несколько файлов с таким именем. Укажите path".into());
            }
            hit.clone()
        } else {
            let (path, fragment) = v.launch_target(name, false)?;
            if !fragment.is_empty() {
                return Err("Укажите файл без заголовка или блока".into());
            }
            path
        };
        self.metadata(&path)?;
        Ok(path)
    }

    /// Structured source is read as UTF-8 without parsing or rewriting unknown fields.
    pub fn structured_text(&self, path: &str) -> Result<String> {
        self.owner.check()?;
        let limit = if self.vault.is_board(path) {
            crate::board::CANVAS_LIMIT as u64
        } else if self.vault.is_base(path) {
            1_048_576
        } else {
            return Err("Чтение поддерживает Markdown, Canvas и Bases".into());
        };
        if !safe_name(path) {
            return Err(UNAVAILABLE.into());
        }
        let mut text = String::new();
        let file = verified_input(&self.vault.canonical_file(path)?, limit)?;
        if file
            .take(limit + 1)
            .read_to_string(&mut text)
            .map_err(err)?
            > limit as usize
            || text.contains('\0')
        {
            return Err(UNAVAILABLE.into());
        }
        self.owner.check()?;
        VaultReader::normalize_text(&text)
    }

    pub fn folders(&self) -> impl Iterator<Item = &str> {
        self.vault.folders.iter().map(String::as_str).filter(|p| {
            let path = p.trim_end_matches('/');
            let dir = self.vault.root.join(path);
            safe_name(path) && dir.canonicalize().is_ok_and(|d| d == dir && d.is_dir())
        })
    }

    pub fn files(
        &self,
        include: impl Fn(&str) -> bool,
    ) -> impl Iterator<Item = (&str, fs::Metadata)> {
        self.vault
            .paths
            .iter()
            .chain(&self.vault.assets)
            .chain(&self.vault.canvases)
            .chain(&self.vault.other_files)
            .map(String::as_str)
            .filter(move |p| include(p))
            .filter_map(|p| Some((p, self.metadata(p).ok()?)))
    }

    pub fn metadata(&self, path: &str) -> Result<fs::Metadata> {
        let v = &self.vault;
        let note = v.paths.contains(path);
        if !safe_name(path)
            || !(note
                || v.assets.contains(path)
                || v.canvases.contains(path)
                || v.other_files.contains(path))
        {
            return Err("Файл недоступен".into());
        }
        let limit = if note {
            v.validate_note_path(path)?;
            LIMIT
        } else {
            u64::MAX
        };
        let p = v.canonical_file(path)?;
        let file = verified_input(&p, limit)?;
        self.owner.check()?;
        file.metadata().map_err(err)
    }
}

#[cfg(test)]
mod desktop_targets {
    use super::*;
    use crate::launch::{Action, Request};

    #[test]
    fn structured_sources_stay_local_and_preserve_unknown_fields() {
        let dir = tempfile::Builder::new()
            .prefix("CKReader-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Lab")).unwrap();
        let canvas = "Lab/Map.canvas";
        let raw = "\u{feff}{\"future\":true,\"nodes\":[],\"edges\":[]}\r\n";
        fs::write(root.join(canvas), raw).unwrap();
        fs::write(root.join("Table.base"), "future: true\n").unwrap();
        fs::write(root.join("binary.pdf"), "not a document").unwrap();
        let mut reader = VaultReader::open(root).unwrap();
        reader.refresh(|| false).unwrap();
        let inventory = reader.inventory().unwrap();
        assert_eq!(inventory.resolve_file("map.CANVAS").unwrap(), canvas);
        assert_eq!(
            inventory.structured_text(canvas).unwrap(),
            "{\"future\":true,\"nodes\":[],\"edges\":[]}\n"
        );
        assert_eq!(
            inventory.structured_text("Table.base").unwrap(),
            "future: true\n"
        );
        assert!(inventory.structured_text("binary.pdf").is_err());
        assert!(reader.read(canvas).is_err());
        assert_eq!(fs::read_to_string(root.join(canvas)).unwrap(), raw);
        fs::write(root.join("Map.canvas.md"), "other").unwrap();
        assert!(
            reader
                .inventory()
                .unwrap()
                .resolve_file("Map.canvas")
                .is_err()
        );
    }

    #[test]
    fn exact_names_fragments_and_search_are_not_commands() {
        let root = tempfile::Builder::new()
            .prefix("ckobs-open-")
            .tempdir()
            .unwrap();
        let dir = root.path().join("Lab & Co");
        fs::create_dir(&dir).unwrap();
        let path = "Счёт #1%.md";
        fs::write(dir.join(path), "# План & итоги\n\nТекст ^ref\n").unwrap();
        fs::write(dir.join("File #1.pdf"), "%PDF").unwrap();
        let mut reader = VaultReader::open(&dir).unwrap();
        for (target, fragment, kind) in [
            (path, None, "markdown"),
            (path, Some("План & итоги"), "markdown"),
            (path, Some("^ref"), "markdown"),
            ("File #1.pdf", Some("page=2"), "pdf"),
        ] {
            let (actual, uri) = reader.desktop_document(target, fragment, false).unwrap();
            assert_eq!(actual, kind);
            let request = Request::uri(&uri).unwrap();
            assert_eq!(request.vault.as_deref(), Some("Lab & Co"));
            let Action::Open { file, .. } = request.action else {
                panic!()
            };
            let expected = fragment.map_or(target.to_owned(), |part| format!("{target}#{part}"));
            assert_eq!(file, expected);
        }
        let query = "a&file=something";
        let uri = reader.desktop_search_uri(query, true, true).unwrap();
        assert!(
            matches!(Request::uri(&uri).unwrap().action, Action::Search(q) if q == format!("match-case:({query})"))
        );
        assert!(
            reader
                .desktop_document("../Outside.md", None, false)
                .is_err()
        );
        assert!(reader.desktop_document(path, Some("Нет"), false).is_err());
        fs::write(dir.join(format!("{path}#План & итоги.md")), "").unwrap();
        assert!(
            reader
                .desktop_document(path, Some("План & итоги"), false)
                .is_err()
        );
    }
}
