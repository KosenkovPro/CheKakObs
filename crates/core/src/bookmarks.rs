use super::*;
use serde::Deserialize;

// Keep a canonical comparison key for the ordered set. The settings file
// contains the structured graph state, not a second encoded JSON document.
#[derive(Clone, Debug)]
pub struct GraphBookmark {
    state: Box<GraphState>,
    key: String,
}
impl GraphBookmark {
    pub(super) fn relocate(&mut self, old: &str, new: &str) -> bool {
        let mut state = (*self.state).clone();
        if state.options.relocate(old, new)
            && let Ok(next) = Self::try_from(state)
        {
            *self = next;
            return true;
        }
        false
    }
    pub fn state(&self) -> &GraphState {
        &self.state
    }
}
impl TryFrom<GraphState> for GraphBookmark {
    type Error = String;
    fn try_from(mut state: GraphState) -> Result<Self> {
        if state.options.local.is_some() {
            return Err("Закладка доступна только для глобального графа".into());
        }
        if !state.valid() {
            return Err("Недопустимые параметры графа".into());
        }
        state.active = true;
        state.tab_pinned = false;
        state.panel_open = None;
        let key = serde_json::to_string(&state).map_err(err)?;
        Ok(Self {
            state: Box::new(state),
            key,
        })
    }
}
impl Serialize for GraphBookmark {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.state.serialize(s)
    }
}
impl<'de> Deserialize<'de> for GraphBookmark {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Self::try_from(GraphState::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}
impl PartialEq for GraphBookmark {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for GraphBookmark {}
impl PartialOrd for GraphBookmark {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for GraphBookmark {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key.cmp(&other.key)
    }
}

fn read_address<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    web::address(&String::deserialize(d)?).map_err(serde::de::Error::custom)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Bookmark {
    Folder(String),
    Graph(GraphBookmark),
    Link(#[serde(deserialize_with = "read_address")] String),
    Search {
        term: String,
        case_sensitive: bool,
    },
    Heading {
        path: String,
        trail: Vec<String>,
        occurrence: usize,
    },
    Block {
        path: String,
        id: String,
    },
}

// Count identical breadcrumbs, not lines. Inserting a paragraph above a
// section or adding the same title under another parent won't move the mark.
fn trails(text: &str) -> impl Iterator<Item = (usize, Vec<String>)> {
    let mut trail = Vec::new();
    outline(text).into_iter().map(move |h| {
        trail.truncate(h.depth);
        trail.push(h.title);
        (h.row, trail.clone())
    })
}

// Older bookmarks may contain the literal Markdown of a displayed caption.
// Prefer a full display trail. Do not mix occurrence counts between spellings.
fn heading_row(text: &str, trail: &[String], occurrence: usize) -> Option<u32> {
    let mut ancestors = Vec::new();
    let mut exact = 0;
    let mut alternate = 0;
    let mut fallback = None;
    for h in outline(text) {
        ancestors.truncate(h.depth);
        ancestors.push((h.title, h.source_title));
        if ancestors.len() != trail.len() {
            continue;
        }
        if ancestors
            .iter()
            .zip(trail)
            .all(|((title, _), key)| title == key)
        {
            if exact == occurrence {
                return Some(h.row as u32);
            }
            exact += 1;
        } else if ancestors
            .iter()
            .zip(trail)
            .all(|((title, raw), key)| title == key || raw == key)
        {
            if alternate == occurrence {
                fallback = Some(h.row as u32);
            }
            alternate += 1;
        }
    }
    if exact == 0 { fallback } else { None }
}

impl Bookmark {
    pub fn display_label(&self, lang: UiLanguage) -> String {
        match self {
            Bookmark::Link(url) => format!("↗  {url}"),
            Bookmark::Graph(g) => {
                let state = g.state();
                let query = state.options.query.trim();
                let name = if query.is_empty() {
                    lang.text("Все заметки", "All notes")
                } else {
                    query
                };
                format!(
                    "{} · {name} · {:.0}%",
                    lang.text("Граф", "Graph"),
                    state.zoom * 100.
                )
            }
            Bookmark::Folder(path) => format!("▸  {path}"),
            Bookmark::Search {
                term,
                case_sensitive,
            } => format!("⌕  {}{term}", if *case_sensitive { "Aa · " } else { "" }),
            Bookmark::Heading {
                path,
                trail,
                occurrence,
            } => format!(
                "{}  # {}{}",
                path.strip_suffix(".md").unwrap_or(path),
                trail.join(" › "),
                if *occurrence == 0 {
                    String::new()
                } else {
                    format!(" ({})", occurrence.saturating_add(1))
                }
            ),
            Bookmark::Block { path, id } => {
                format!("{}  {id}", path.strip_suffix(".md").unwrap_or(path))
            }
        }
    }

    /// Both endpoints are inclusive, zero-based Markdown source rows.
    pub fn covering_rows(
        path: &str,
        body: &str,
        first: usize,
        last: usize,
        block: bool,
    ) -> Result<Self> {
        if first > last {
            return Err("Недопустимый диапазон строк".into());
        }
        if block {
            return Self::marked_block(path, body, first, last).ok_or_else(|| {
                "Для выбранных строк нет блока с уникальным идентификатором ^id".into()
            });
        }
        let headings = crate::outline(body);
        let index = headings.partition_point(|h| h.row <= first);
        // A selection spanning siblings belongs to their nearest common parent.
        let heading = headings[..index]
            .iter()
            .rev()
            .find(|h| last < h.end)
            .ok_or("Нет общего раздела для выбранных строк")?;
        let mark = Self::heading(path, body, heading.row)?;
        if mark.row(body)? as usize != heading.row {
            return Err("Неоднозначная ссылка на раздел".into());
        }
        Ok(mark)
    }

    /// Reuse an existing block identifier without editing the note. A marker
    /// on a separate line must resolve back to the clicked source range.
    pub fn reading_target(path: &str, text: &str, row: u32) -> Result<Self> {
        let range = block_links::source_block(text, row).ok_or("Строка не найдена")?;
        let body = properties::body(text);
        let offset = text.len() - body.len();
        if range.start < offset {
            return Err("Строка находится в свойствах".into());
        }
        let line = row as usize;
        if let Some(mark) = Self::marked_block(path, text, line, line) {
            return Ok(mark);
        }
        Self::heading(path, text, row as usize)
            .map_err(|_| "У блока нет идентификатора и выше нет заголовка".to_owned())
    }
    /// Inclusive source rows. An item wins over a containing list when it
    /// covers the entire selection. A separate marker can itself be a hit.
    pub(crate) fn marked_block(path: &str, text: &str, first: usize, last: usize) -> Option<Self> {
        references::block_targets(text, None)
            .into_iter()
            .filter(|t| {
                (first == last && first == t.marker)
                    || (t.rows.contains(&first) && (t.rows.contains(&last) || last == t.marker))
            })
            .min_by_key(|t| (t.marker != first, t.rows.len()))
            .map(|target| Self::Block {
                path: path.to_owned(),
                id: target.id.to_owned(),
            })
    }

    pub fn heading(path: &str, text: &str, row: usize) -> Result<Self> {
        let mut counts = std::collections::BTreeMap::new();
        let mut found = None;
        for (start, trail) in trails(text).take_while(|(start, _)| *start <= row) {
            let count = counts.entry(trail.clone()).or_insert(0);
            found = Some((start, trail, *count));
            *count += 1;
        }
        let (_, trail, occurrence) = found.ok_or("Перед курсором нет заголовка")?;
        Ok(Self::Heading {
            path: path.into(),
            trail,
            occurrence,
        })
    }
    pub fn block(path: &str, text: &str, row: usize) -> Result<Self> {
        let id = text
            .lines()
            .nth(row)
            .and_then(references::block_id)
            .ok_or("Поставьте курсор на строку с идентификатором блока ^id")?;
        if !references::block_targets(text, Some(id))
            .iter()
            .any(|t| t.marker == row)
        {
            return Err("Идентификатор блока отсутствует или повторяется".into());
        }
        Ok(Self::Block {
            path: path.into(),
            id: id.into(),
        })
    }
    pub fn row(&self, text: &str) -> Result<u32> {
        match self {
            Self::Heading {
                trail, occurrence, ..
            } => heading_row(text, trail, *occurrence).ok_or("Раздел закладки не найден".into()),
            Self::Block { id, .. } => references::block_targets(text, Some(id))
                .first()
                .map(|t| t.rows.start as u32)
                .ok_or("Идентификатор блока отсутствует или повторяется".into()),
            _ => Err("Закладка не относится к тексту".into()),
        }
    }
}

impl Workspace {
    pub fn relocate_bookmarks(&mut self, old: &str, new: &str) -> bool {
        let mut changed = false;
        self.bookmarks = std::mem::take(&mut self.bookmarks)
            .into_iter()
            .map(|p| {
                if let Some(next) = crate::relocated(&p, old, new) {
                    changed = true;
                    next
                } else {
                    p
                }
            })
            .collect();
        self.targets = std::mem::take(&mut self.targets)
            .into_iter()
            .map(|mut mark| {
                if let Bookmark::Graph(graph) = &mut mark {
                    changed |= graph.relocate(old, new);
                }
                if let Bookmark::Folder(path)
                | Bookmark::Heading { path, .. }
                | Bookmark::Block { path, .. } = &mut mark
                    && let Some(next) = crate::relocated(path, old, new)
                {
                    *path = next;
                    changed = true;
                }
                mark
            })
            .collect();
        if changed {
            for row in &mut self.mark_order {
                row.item.relocate(old, new);
            }
            self.sync_marks();
        }
        changed
    }
}

impl Vault {
    pub fn reveal_folder(&self, folder: &str, collapsed: &mut BTreeSet<String>) -> Result<usize> {
        self.expand_tree_path(folder, collapsed)?;
        self.visible_paths(collapsed)
            .position(|p| p == folder)
            .ok_or("Папка скрыта".into())
    }
    /// Expand only the requested branch. Validate before changing any folds.
    pub fn expand_tree_path(&self, path: &str, collapsed: &mut BTreeSet<String>) -> Result<()> {
        if path.ends_with('/') {
            if !self.folders.contains(path) {
                return Err("Папка закладки не найдена".into());
            }
        } else if !(self.contains_note(path)
            || self.assets.contains(path)
            || self.canvases.contains(path))
        {
            return Err("Файл не найден в дереве".into());
        }
        for (i, _) in path.match_indices('/') {
            collapsed.remove(&path[..=i]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_and_link_bookmarks_are_validated() {
        let mut state = GraphState {
            panel_open: None,
            tab_pinned: false,
            follow_note: false,
            follow_editor: None,
            active: false,
            options: graph::Options {
                query: "Книга".into(),
                tags: true,
                ..Default::default()
            },
            sections: [true, false, true, false],
            colors: "Книга,Глава".into(),
            groups: vec![],
            zoom: 1.75,
            pan: [-14.5, 50.],
            arrows: true,
            highlight: Default::default(),
            radius: 1.,
            thickness: 2.,
            fade: 1.,
        };
        let mark = Bookmark::Graph(state.clone().try_into().unwrap());
        let mut json = serde_json::to_value(&mark).unwrap();
        assert_eq!(json["Graph"]["active"], true);
        assert_eq!(
            serde_json::from_value::<Bookmark>(json.clone()).unwrap(),
            mark
        );
        assert!(json["Graph"].get("highlight").is_none());
        let mut directed = state.clone();
        directed.highlight = crate::GraphHighlight::Incoming;
        let directed = Bookmark::Graph(directed.try_into().unwrap());
        let saved = serde_json::to_value(&directed).unwrap();
        assert_eq!(saved["Graph"]["highlight"], "incoming");
        assert_eq!(serde_json::from_value::<Bookmark>(saved).unwrap(), directed);
        json["Graph"]["zoom"] = serde_json::json!(-1);
        assert!(serde_json::from_value::<Bookmark>(json).is_err());
        state.options.local = Some("Заметка.md".into());
        assert!(GraphBookmark::try_from(state).is_err());
        for url in [
            "file:///tmp/a",
            "javascript:void(0)",
            "https://name:pass@example.org",
        ] {
            assert!(serde_json::from_value::<Bookmark>(serde_json::json!({"Link":url})).is_err());
        }
        let mark = Bookmark::Link("https://example.org/a?q=b#page".into());
        assert_eq!(
            serde_json::from_slice::<Bookmark>(&serde_json::to_vec(&mark).unwrap()).unwrap(),
            mark
        );
    }
    #[test]
    fn headings_and_blocks_follow_text() {
        let text =
            "---\nid: 7\n---\n# A\n## **Б**\n# B\n## Б\n## Б\nТекст ^x\n\n~~~\n## Б\nКод ^x\n~~~";
        let h = Bookmark::heading("A.md", text, 8).unwrap();
        let b = Bookmark::block("A.md", text, 8).unwrap();
        let next = text.replace("# A", "# A\n## Б\nещё");
        assert_eq!(h.row(&next).unwrap(), 9);
        assert_eq!(b.row(&next).unwrap(), 10);
        assert!(h.row(&text.replace("# B", "# C")).is_err());
        assert!(b.row(&format!("{text}\n\nДругой ^x")).is_err());
        assert!(Bookmark::block("A.md", text, 12).is_err());
        assert!(Bookmark::heading("A.md", text, 1).is_err());
    }
    #[test]
    fn old_bookmarks_migrate_and_follow_rename() {
        let mut ws: Workspace = serde_json::from_str(r#"{"bookmarks":["A.md"]}"#).unwrap();
        assert!(ws.targets.is_empty());
        let search = Bookmark::Search {
            term: "path:A.md".into(),
            case_sensitive: true,
        };
        ws.targets.extend([
            search.clone(),
            Bookmark::heading("A.md", "# Раздел", 0).unwrap(),
            Bookmark::block("A.md", "Текст ^x", 0).unwrap(),
        ]);
        let original = ws.clone();
        assert!(ws.relocate_bookmarks("A.md", "Новая/B.md"));
        assert!(ws.bookmarks.contains("Новая/B.md"));
        assert!(ws.targets.contains(&search));
        assert!(
            ws.targets
                .contains(&Bookmark::heading("Новая/B.md", "# Раздел", 0).unwrap())
        );
        assert!(
            ws.targets
                .contains(&Bookmark::block("Новая/B.md", "Текст ^x", 0).unwrap())
        );
        assert!(ws.relocate_bookmarks("Новая/B.md", "A.md"));
        assert_eq!(ws, original);
        assert!(serde_json::from_str::<Workspace>(r#"{"targets":[{"Unknown":{}}]}"#).is_err());
    }
    #[test]
    fn reveal_tree_file_only_expands_its_ancestors() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("А/Б")).unwrap();
        fs::create_dir_all(dir.path().join("А/В")).unwrap();
        for path in [
            "А/Б/Note.md",
            "А/Б/Image.svg",
            "А/Б/Plan.canvas",
            "А/Б/List.base",
        ] {
            fs::write(dir.path().join(path), "").unwrap();
        }
        let v = Vault::open(dir.path()).unwrap();
        let folds = BTreeSet::from(["А/".to_owned(), "А/Б/".into(), "А/В/".into()]);
        let mut hidden = folds.clone();
        assert!(v.expand_tree_path("А/Б/Missing.md", &mut hidden).is_err());
        assert_eq!(hidden, folds);
        for path in [
            "А/Б/Note.md",
            "А/Б/Image.svg",
            "А/Б/Plan.canvas",
            "А/Б/List.base",
        ] {
            let mut hidden = folds.clone();
            v.expand_tree_path(path, &mut hidden).unwrap();
            assert_eq!(hidden, BTreeSet::from(["А/В/".into()]));
            assert!(v.visible_paths(&hidden).any(|p| p == path));
        }
    }
    #[test]
    fn reveal_folder_outside_first_page() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..203 {
            fs::write(dir.path().join(format!("{n}.md")), "").unwrap();
        }
        fs::create_dir_all(dir.path().join("А/Б")).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let mut hidden = BTreeSet::from(["А/".to_owned(), "А/Б/".into(), "В/".into()]);
        let at = v.reveal_folder("А/Б/", &mut hidden).unwrap();
        assert_eq!(at, 204);
        assert_eq!(v.tree(&hidden, at), ["А/Б/"]);
        assert_eq!(hidden, BTreeSet::from(["В/".into()]));
        assert!(v.reveal_folder("В/", &mut hidden).is_err());
        assert!(hidden.contains("В/"));
    }
}
