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
    pub(super) fn relocate(&mut self, moves: &crate::layout::Moves<'_>) -> Result<()> {
        let mut state = (*self.state).clone();
        moves
            .keys(&mut state.options.pins)
            .map_err(|_| "Совпали позиции закреплённых узлов в закладке графа")?;
        if state.options.pins != self.state.options.pins {
            *self = Self::try_from(state)?;
        }
        Ok(())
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
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        nested: bool,
    },
    Block {
        path: String,
        id: String,
    },
}

// Count identical breadcrumbs, not lines. Inserting a paragraph above a
// section or adding the same title under another parent won't move the mark.
fn trails(headings: &[NavigationHeading]) -> impl Iterator<Item = (usize, Vec<String>, bool)> + '_ {
    let mut trail = Vec::new();
    headings.iter().map(move |h| {
        trail.truncate(h.depth);
        trail.push(h.title.clone());
        (h.row, trail.clone(), h.nested)
    })
}

// Older bookmarks may contain the literal Markdown of a displayed caption.
// Prefer a full display trail. Do not mix occurrence counts between spellings.
fn heading_row(text: &str, trail: &[String], occurrence: usize, nested: bool) -> Option<u32> {
    let mut ancestors = Vec::new();
    let mut exact = 0;
    let mut alternate = 0;
    let mut fallback = None;
    // Keep exact occurrence semantics for pre-existing bookmarks. Only use
    // canonical equivalence if no exact spelling survives and the path is unique.
    let mut canonical = None;
    let mut ambiguous = false;
    let headings = navigation_outline(text);
    for h in &headings {
        ancestors.truncate(h.depth);
        ancestors.push((&h.title, &h.source_title));
        if h.nested != nested || ancestors.len() != trail.len() {
            continue;
        }
        if ancestors
            .iter()
            .zip(trail)
            .all(|((title, _), key)| *title == key)
        {
            if exact == occurrence {
                return Some(h.row as u32);
            }
            exact += 1;
        } else if ancestors
            .iter()
            .zip(trail)
            .all(|((title, raw), key)| *title == key || *raw == key)
        {
            if alternate == occurrence {
                fallback = Some(h.row as u32);
            }
            alternate += 1;
        } else if occurrence == 0
            && !ambiguous
            && ancestors.iter().zip(trail).all(|((title, raw), key)| {
                use unicode_normalization::UnicodeNormalization;
                title.nfc().eq(key.nfc()) || raw.nfc().eq(key.nfc())
            })
        {
            ambiguous = canonical.replace(h.row as u32).is_some();
        }
    }
    if exact != 0 {
        None
    } else if alternate != 0 {
        fallback
    } else if ambiguous {
        None
    } else {
        canonical
    }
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
                nested,
            } => format!(
                "{}  {}# {}{}",
                path.strip_suffix(".md").unwrap_or(path),
                if *nested { "↳ " } else { "" },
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

    /// Resolve editor selections in document order, parsing the note once.
    /// Endpoints are inclusive source rows. An unresolved range cancels the
    /// entire request so a review can never silently omit a selection.
    pub fn selection_targets(
        path: &str,
        body: &str,
        spans: &[(usize, usize)],
        block: bool,
    ) -> Result<Vec<Self>> {
        let spans = spans
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        if spans.is_empty() || spans.iter().any(|(first, last)| first > last) {
            return Err("Недопустимый диапазон строк".into());
        }
        let mut result = Vec::new();
        if block {
            let targets = references::block_targets(body, None);
            // Markers are ordered but a standalone list marker can enclose
            // earlier item markers. Bound the candidate slice by suffix minima.
            let mut starts = Vec::new();
            if spans.len() > 1 {
                let mut min = usize::MAX;
                for t in targets.iter().rev() {
                    min = min.min(t.rows.start);
                    starts.push(min);
                }
                starts.reverse();
            }
            let mut seen = std::collections::BTreeSet::new();
            for (first, last) in spans {
                let from = targets.partition_point(|t| t.marker < last);
                let until = if starts.is_empty() {
                    targets.len()
                } else {
                    starts.partition_point(|&start| start <= first).max(from)
                };
                let id =
                    Self::block_for_rows(&targets[from..until], first, last).ok_or_else(|| {
                        format!(
                            "Строка {} вне блока с уникальным идентификатором ^id",
                            first.saturating_add(1)
                        )
                    })?;
                if seen.insert(id) {
                    result.push(Self::Block {
                        path: path.into(),
                        id: id.into(),
                    });
                }
            }
        } else {
            let headings = navigation_outline(body);
            let mut seen = std::collections::BTreeSet::new();
            for (first, last) in spans {
                let end = headings.partition_point(|h| h.row <= first);
                let index = headings[..end]
                    .iter()
                    .rposition(|h| last < h.end || (first == last && !h.nested))
                    .ok_or("Нет общего раздела для выбранных строк")?;
                seen.insert(index);
            }
            if seen.len() == 1 {
                let index = *seen.first().unwrap();
                result.push(Self::heading_at(path, &headings[..=index])?);
            } else {
                // Count repeated trails once even with many simultaneous cursors.
                let mut occurrences = std::collections::HashMap::new();
                let mut trail = Vec::new();
                for (i, h) in headings.iter().enumerate() {
                    trail.truncate(h.depth);
                    trail.push(h.title.as_str());
                    let count = occurrences.entry((h.nested, trail.clone())).or_insert(0);
                    if seen.contains(&i) {
                        result.push(Self::Heading {
                            path: path.into(),
                            nested: h.nested,
                            occurrence: *count,
                            trail: trail.iter().map(|s| (*s).to_owned()).collect(),
                        });
                    }
                    *count += 1;
                }
            }
        }
        Ok(result)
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
        let headings = navigation_outline(body);
        let index = headings.partition_point(|h| h.row <= first);
        // A selection spanning siblings belongs to their nearest common parent.
        let heading = headings[..index]
            .iter()
            .rposition(|h| last < h.end)
            .ok_or("Нет общего раздела для выбранных строк")?;
        Self::heading_at(path, &headings[..=heading])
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
        let targets = references::block_targets(text, None);
        Self::block_for_rows(&targets, first, last).map(|id| Self::Block {
            path: path.to_owned(),
            id: id.to_owned(),
        })
    }

    fn block_for_rows<'a>(
        targets: &[references::BlockTarget<'a>],
        first: usize,
        last: usize,
    ) -> Option<&'a str> {
        targets
            .iter()
            .filter(|t| {
                (first == last && first == t.marker)
                    || (t.rows.contains(&first) && (t.rows.contains(&last) || last == t.marker))
            })
            .min_by_key(|t| (t.marker != first, t.rows.len()))
            .map(|target| target.id)
    }

    /// A rendered heading must still point at that heading, never its parent.
    pub fn exact_heading(path: &str, text: &str, row: usize) -> Result<Self> {
        let headings = navigation_outline(text);
        let end = headings.partition_point(|h| h.row <= row);
        if headings[..end]
            .last()
            .is_none_or(|h| row > h.underline.unwrap_or(h.row))
        {
            return Err("Заголовок в выбранной строке не найден".into());
        }
        Self::heading_at(path, &headings[..end])
    }

    pub fn heading(path: &str, text: &str, row: usize) -> Result<Self> {
        let headings = navigation_outline(text);
        let end = headings.partition_point(|h| h.row <= row);
        // A preceding quote or list heading stops owning rows at the end of
        // its container. Preserve the old end-of-file behavior for roots.
        let index = headings[..end]
            .iter()
            .rposition(|h| !h.nested || row < h.end)
            .ok_or("Перед курсором нет заголовка")?;
        Self::heading_at(path, &headings[..=index])
    }

    fn heading_at(path: &str, headings: &[NavigationHeading]) -> Result<Self> {
        let target = headings.last().ok_or("Перед курсором нет заголовка")?;
        let mut trail = Vec::new();
        for h in headings {
            trail.truncate(h.depth);
            trail.push(h.title.clone());
        }
        let mut ancestors = Vec::new();
        let mut occurrence = 0;
        for h in &headings[..headings.len() - 1] {
            ancestors.truncate(h.depth);
            ancestors.push(&h.title);
            if h.nested == target.nested && ancestors.iter().copied().eq(&trail) {
                occurrence += 1;
            }
        }
        Ok(Self::Heading {
            path: path.into(),
            trail,
            occurrence,
            nested: target.nested,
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
                trail,
                occurrence,
                nested,
                ..
            } => heading_row(text, trail, *occurrence, *nested)
                .ok_or("Раздел закладки не найден".into()),
            Self::Block { id, .. } => references::block_targets(text, Some(id))
                .first()
                .map(|t| t.rows.start as u32)
                .ok_or("Идентификатор блока отсутствует или повторяется".into()),
            _ => Err("Закладка не относится к тексту".into()),
        }
    }
}

impl Workspace {
    pub fn planned_bookmarks(&self, plan: &RenamePlan) -> usize {
        let affected = |p: &str| plan.remap(p).is_some();
        let files = self.bookmarks.iter().filter(|p| affected(p)).count();
        files
            + self
                .targets
                .iter()
                .filter(|mark| match mark {
                    Bookmark::Folder(path)
                    | Bookmark::Heading { path, .. }
                    | Bookmark::Block { path, .. } => affected(path),
                    Bookmark::Graph(graph) => {
                        graph.state().options.pins.keys().any(|path| affected(path))
                    }
                    Bookmark::Link(_) | Bookmark::Search { .. } => false,
                })
                .count()
    }

    // Path maintenance also applies when the panel is disabled. Plan all
    // roots together so a destination is never treated as another source.
    fn moved_marks(&self, moves: &[(String, String)]) -> Result<Option<Vec<MarkRow>>> {
        if moves.is_empty() || (self.bookmarks.is_empty() && self.targets.is_empty()) {
            return Ok(None);
        }
        let moves = crate::layout::Moves::new(moves);
        let mut rows = self.mark_rows();
        let mut changed = false;
        for row in &mut rows {
            let old = row.item.clone();
            row.item.relocate(&moves)?;
            changed |= row.item != old;
        }
        if !changed {
            return Ok(None);
        }
        let mut seen = BTreeSet::new();
        if rows.iter().any(|row| !seen.insert(&row.item)) {
            return Err("На новом пути уже есть закладка. Проверьте подписи и группы".into());
        }
        Ok(Some(rows))
    }

    pub fn bookmark_move_warning(&self, moves: &[(String, String)]) -> Option<String> {
        self.moved_marks(moves).err()
    }

    pub fn relocate_bookmark_paths(&mut self, moves: &[(String, String)]) -> Result<bool> {
        let Some(rows) = self.moved_marks(moves)? else {
            return Ok(false);
        };
        self.install_relocated_marks(rows);
        Ok(true)
    }

    fn install_relocated_marks(&mut self, rows: Vec<MarkRow>) {
        self.bookmarks.clear();
        self.targets.clear();
        for row in &rows {
            match &row.item {
                MarkItem::File(path) => {
                    self.bookmarks.insert(path.clone());
                }
                MarkItem::Target(mark) => {
                    self.targets.insert(mark.clone());
                }
                MarkItem::Group(_) => {}
            }
        }
        if !self.mark_order.is_empty() {
            self.mark_order = rows;
        }
    }

    pub(crate) fn relocate_heading_marks(
        &mut self,
        path: &str,
        before: &str,
        after: &str,
    ) -> Result<usize> {
        // A heading rename preserves source rows. Count both sets independently:
        // untouched siblings can gain or lose an occurrence of their own trail.
        use std::collections::BTreeMap;
        fn numbered(
            headings: &[NavigationHeading],
        ) -> impl Iterator<Item = (usize, (Vec<String>, usize, bool))> + '_ {
            let mut counts = BTreeMap::new();
            trails(headings).map(move |(row, trail, nested)| {
                let n = counts.entry((trail.clone(), nested)).or_insert(0);
                let key = (trail, *n, nested);
                *n += 1;
                (row, key)
            })
        }
        let mut old = BTreeMap::new();
        let mut new = BTreeMap::new();
        let original = navigation_outline(before);
        let updated = navigation_outline(after);
        let mut destinations = numbered(&updated);
        for (row, key) in numbered(&original) {
            let Some((next, dest)) = destinations.next() else {
                return Err("Изменилось число заголовков".into());
            };
            if row != next || key.2 != dest.2 {
                return Err("Изменилось расположение заголовков".into());
            }
            old.insert(key, row);
            new.insert(row, dest);
        }
        if destinations.next().is_some() {
            return Err("Изменилось число заголовков".into());
        }
        let mut rows = self.mark_rows();
        let mut changed = 0;
        for row in &mut rows {
            let MarkItem::Target(Bookmark::Heading {
                path: file,
                trail,
                occurrence,
                nested,
            }) = &mut row.item
            else {
                continue;
            };
            if file != path {
                continue;
            }
            let key = (trail.clone(), *occurrence, *nested);
            let Some(source) = old
                .get(&key)
                .copied()
                .or_else(|| heading_row(before, trail, *occurrence, *nested).map(|r| r as usize))
            else {
                continue;
            };
            let dest = &new[&source];
            if dest != &key
                && (old.contains_key(&key)
                    || heading_row(after, trail, *occurrence, *nested).map(|r| r as usize)
                        != Some(source))
            {
                (*trail, *occurrence, *nested) = dest.clone();
                changed += 1;
            }
        }
        if changed > 0 {
            let mut seen = BTreeSet::new();
            if rows.iter().any(|row| !seen.insert(&row.item)) {
                return Err(
                    "На целевой раздел уже есть закладка. Проверьте подписи и группы".into(),
                );
            }
            self.install_relocated_marks(rows);
        }
        Ok(changed)
    }

    pub fn relocate_bookmarks(&mut self, old: &str, new: &str) -> bool {
        self.relocate_bookmark_paths(&[(old.into(), new.into())])
            .unwrap_or(false)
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
    fn nested_marks_never_renumber_legacy_sections() {
        let text = "# A\n> ## Child\n> quoted\n\noutside\n\n## Child\nbody";
        let saved =
            serde_json::json!({"Heading":{"path":"A.md","trail":["A","Child"],"occurrence":0}});
        let root: Bookmark = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(serde_json::to_value(&root).unwrap(), saved);
        assert_eq!(root.row(text).unwrap(), 6);
        let quote = Bookmark::heading("A.md", text, 2).unwrap();
        assert_ne!(quote, root);
        assert_eq!(quote.row(text).unwrap(), 1);
        assert_eq!(
            Bookmark::covering_rows("A.md", text, 1, 2, false).unwrap(),
            quote
        );
        for mark in [
            Bookmark::heading("A.md", text, 4).unwrap(),
            Bookmark::covering_rows("A.md", text, 2, 4, false).unwrap(),
        ] {
            assert_eq!(mark.row(text).unwrap(), 0);
        }
        let without_quote = "# A\n## Child";
        assert!(quote.row(without_quote).is_err());
        let mut profile = Workspace::default();
        profile.targets.extend([root, quote]);
        let renamed = text.replace("# A", "# B");
        assert_eq!(
            profile
                .relocate_heading_marks("A.md", text, &renamed)
                .unwrap(),
            2
        );
        for line in [1, 6] {
            assert!(
                profile
                    .targets
                    .contains(&Bookmark::heading("A.md", &renamed, line).unwrap())
            );
        }
    }

    #[test]
    fn heading_rename_keeps_child_labels_and_renumbers_siblings() {
        let before = "# A\n## Child\n# A\n## Child\n# B\n## Child";
        let after = before.replacen("# A", "# B", 1);
        let mut profile = Workspace::default();
        for row in [5, 3, 1, 0] {
            let mark = Bookmark::heading("A.md", before, row).unwrap();
            profile.targets.insert(mark.clone());
            profile.mark_order.push(MarkRow {
                item: MarkItem::Target(mark),
                title: row.to_string(),
                depth: 0,
                folded: false,
            });
        }
        let original = profile.clone();
        assert_eq!(
            profile
                .relocate_heading_marks("A.md", before, &after)
                .unwrap(),
            4
        );
        for (row, saved) in [5, 3, 1, 0].into_iter().zip(profile.mark_rows()) {
            assert_eq!(saved.title, row.to_string());
            assert_eq!(
                saved.item,
                MarkItem::Target(Bookmark::heading("A.md", &after, row).unwrap())
            );
        }
        assert_eq!(
            profile
                .relocate_heading_marks("A.md", &after, before)
                .unwrap(),
            4
        );
        assert_eq!(original, profile);

        profile
            .targets
            .insert(Bookmark::heading("A.md", &after, 5).unwrap());
        let stale = profile.clone();
        assert!(
            profile
                .relocate_heading_marks("A.md", before, &after)
                .is_err()
        );
        assert_eq!(stale, profile);
    }

    #[test]
    fn bookmark_selections_resolve_enclosing_targets_before_review() {
        let text = "# A\r\n## B\r\nодин\r\nдва ^b\r\n\r\n## C\r\nтри\r\n\r\n^c";
        let marks =
            Bookmark::selection_targets("A.md", text, &[(6, 6), (2, 2), (2, 3), (8, 8)], true)
                .unwrap();
        assert_eq!(
            marks,
            vec![
                Bookmark::block("A.md", text, 3).unwrap(),
                Bookmark::block("A.md", text, 8).unwrap()
            ]
        );
        assert!(Bookmark::selection_targets("A.md", text, &[(2, 3), (4, 6)], true).is_err());
        assert!(
            Bookmark::selection_targets("A.md", &format!("{text}\n\nX ^b"), &[(2, 2)], true)
                .is_err()
        );
        let marks = Bookmark::selection_targets("A.md", text, &[(2, 6), (6, 6)], false).unwrap();
        assert_eq!(
            marks,
            vec![
                Bookmark::heading("A.md", text, 0).unwrap(),
                Bookmark::heading("A.md", text, 5).unwrap()
            ]
        );
    }

    #[test]
    fn multiple_cursors_keep_heading_occurrences() {
        let text = "# A\n## B\nfirst\n## B\nsecond\n## B\nthird";
        let marks =
            Bookmark::selection_targets("A.md", text, &[(6, 6), (4, 4), (3, 3)], false).unwrap();
        assert_eq!(
            marks,
            vec![
                Bookmark::heading("A.md", text, 4).unwrap(),
                Bookmark::heading("A.md", text, 6).unwrap()
            ]
        );
    }

    #[test]
    fn reviewed_block_id_matches_original_selection() {
        let text = "---\ntitle: A\n---\n\nабзац\nещё\n\nдругой";
        let (mark, at, marker) = Bookmark::plan_block_id("A.md", text, 4, 5).unwrap();
        let mut edited = text.to_owned();
        edited.insert_str(at, &marker);
        assert_eq!(mark.row(&edited).unwrap(), 4);
        assert_eq!(
            Bookmark::selection_targets("A.md", &edited, &[(4, 5)], true).unwrap(),
            vec![mark]
        );
        assert!(Bookmark::plan_block_id("A.md", &edited, 4, 5).is_err());
        assert!(Bookmark::plan_block_id("A.md", text, 1, 1).is_err());
        assert!(Bookmark::plan_block_id("A.md", text, 4, 7).is_err());
        assert!(Bookmark::plan_block_id("A.md", "a ^x\n\nb ^x", 0, 0).is_err());
        let code = "```rust\nlet x = 1;\n```";
        let (mark, at, marker) = Bookmark::plan_block_id("A.md", code, 1, 1).unwrap();
        assert_eq!(at, code.len());
        assert_eq!(mark.row(&format!("{code}{marker}")).unwrap(), 0);
    }

    #[test]
    fn exact_heading_does_not_redirect_to_block_or_parent() {
        let text = "# A\n## B ^child\ncontent\n\nTitle\ncontinued\n---";
        let section = Bookmark::exact_heading("A.md", text, 1).unwrap();
        assert!(matches!(section, Bookmark::Heading { .. }));
        assert_eq!(section.row(text).unwrap(), 1);
        assert!(Bookmark::exact_heading("A.md", text, 2).is_err());
        assert_eq!(
            Bookmark::exact_heading("A.md", text, 6)
                .unwrap()
                .row(text)
                .unwrap(),
            4
        );
        assert_eq!(
            Bookmark::exact_heading("A.md", text, 5)
                .unwrap()
                .row(text)
                .unwrap(),
            4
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
