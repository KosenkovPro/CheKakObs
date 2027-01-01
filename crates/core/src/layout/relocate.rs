//! Remap structured paths in saved layouts after a successful vault move.
//! Never perform text replacement on serialized JSON, URLs, queries or revisions.
use super::*;

pub(crate) struct Moves<'a>(BTreeMap<&'a str, &'a str>);

impl<'a> Moves<'a> {
    pub(crate) fn new(moves: &'a [(String, String)]) -> Self {
        Self(
            moves
                .iter()
                .map(|(from, to)| (from.as_str(), to.as_str()))
                .collect(),
        )
    }
    pub(crate) fn path(&self, path: &mut String) {
        // The rename planner guarantees non-overlapping roots. Only an exact
        // match or a directory ending at a slash can own an original path.
        let root = self.0.get_key_value(path.as_str()).or_else(|| {
            path.match_indices('/')
                .find_map(|(i, _)| self.0.get_key_value(&path[..=i]))
        });
        if let Some((old, new)) = root {
            path.replace_range(..old.len(), new);
        }
    }

    fn paths<'b>(&self, paths: impl IntoIterator<Item = &'b mut String>) {
        for path in paths {
            self.path(path);
        }
    }

    pub(crate) fn keys<T>(&self, entries: &mut BTreeMap<String, T>) -> Result<()> {
        for (mut path, value) in std::mem::take(entries) {
            self.path(&mut path);
            if entries.insert(path, value).is_some() {
                return Err("Совпали пути в сохранённой раскладке".into());
            }
        }
        Ok(())
    }

    fn set(&self, paths: &mut BTreeSet<String>) {
        for mut path in std::mem::take(paths) {
            self.path(&mut path);
            paths.insert(path);
        }
    }

    fn tree_position(&self, saved: &mut Option<TreePosition>) {
        if let Some(position) = saved {
            self.paths(&mut position.cursor);
            self.paths(&mut position.anchor);
            self.paths(&mut position.top);
            self.set(&mut position.selected);
            if !position.valid() {
                *saved = None;
            }
        }
    }

    fn search(&self, search: &mut WindowSearch) {
        self.tree_position(&mut search.tree_position);
        if let Some(viewport) = &mut search.viewport {
            self.path(viewport.position.path_mut());
        }
        if let Some(pos) = &mut search.position {
            self.path(pos.path_mut());
        }
        self.set(&mut search.exceptions);
        self.paths(&mut search.file_folds);
        search.file_folds.sort();
        search.file_folds.dedup();
    }

    fn panel(&self, panel: &mut WindowPanel) {
        self.paths(&mut panel.pin);
        for path in panel.pins.values_mut() {
            self.path(path);
        }
        if let Some(outline) = &mut panel.outline {
            self.path(&mut outline.path);
        }
    }

    fn quick(&self, tabs: &mut BTreeMap<usize, QuickTab>) {
        for tab in tabs.values_mut() {
            self.paths(&mut tab.path);
            // Quick switcher folder scope is a structured part of the command.
            let scope = crate::quick::SwitcherQuery::parse(&tab.query);
            if let Some(folder) = scope.folder.as_deref().filter(|s| !s.is_empty()) {
                let mut path = format!("{folder}/");
                self.path(&mut path);
                if path.strip_suffix('/') != Some(folder)
                    && let Some(query) = scope.with_folder(&path)
                    && WindowPanel::filter_valid(&query)
                {
                    tab.query = query;
                }
            }
        }
    }

    fn layout(&self, l: &mut Layout) -> Result<()> {
        self.paths(l.tabs.iter_mut().map(|v| &mut v.path));
        self.paths(l.boards.iter_mut().map(|v| &mut v.path));
        self.paths(l.bases.iter_mut().map(|v| &mut v.path));
        self.paths(l.pdfs.iter_mut().map(|v| &mut v.path));
        self.paths(
            l.pages
                .iter_mut()
                .filter(|p| p.video_time.is_some())
                .map(|p| &mut p.target),
        );
        self.paths(l.file_slots.iter_mut().map(|(p, _)| p));
        self.keys(&mut l.file_windows)?;
        self.keys(&mut l.canvas_window_groups)?;
        self.keys(&mut l.extra_file_windows)?;
        self.keys(&mut l.media_windows)?;
        self.keys(&mut l.mirror_sources)?;
        self.keys(&mut l.linked_sizes)?;
        self.keys(&mut l.document_footers)?;
        for footer in l.document_footers.values_mut() {
            if let Some(position) = &mut footer.position {
                self.paths(position.anchors.iter_mut().flatten());
                for page in position.excerpts.iter_mut().flatten() {
                    self.path(&mut page.path);
                }
                for paths in &mut position.exceptions {
                    self.set(paths);
                }
                if !position.valid() {
                    footer.position = None;
                }
            }
        }
        self.keys(&mut l.linked_slots)?;
        self.keys(&mut l.linked_windows)?;
        self.paths(l.linked_windows.values_mut());
        self.paths(&mut l.linked_backlinks);
        self.paths(&mut l.link_pin);
        self.paths(&mut l.outgoing_pin);
        self.paths(&mut l.property_pin);
        self.paths(&mut l.outline_pin);
        self.paths(&mut l.footnote_pin);
        self.set(&mut l.collapsed);
        for pins in l.group_file_pins.values_mut() {
            self.set(pins);
        }
        for split in l.split.iter_mut().chain(
            l.grid
                .iter_mut()
                .flat_map(|g| g.branches.iter_mut().map(|(_, s)| s)),
        ) {
            self.paths(split.paths_mut());
        }
        for graph in l
            .graph
            .iter_mut()
            .chain(l.extra_graphs.iter_mut().map(|(_, g)| g))
            .chain(l.graph_windows.iter_mut().map(|w| &mut w.graph))
        {
            self.paths(&mut graph.options.local);
            self.keys(&mut graph.options.pins)?;
        }
        self.paths(l.back.iter_mut().chain(&mut l.ahead).map(Visit::path_mut));
        for history in l.window_navigation.values_mut() {
            self.paths(
                history
                    .back
                    .iter_mut()
                    .chain(&mut history.forward)
                    .map(Visit::path_mut),
            );
        }
        for entries in [
            &mut l.main_positions,
            &mut l.main_mirrors,
            &mut l.secondary_mirrors,
        ]
        .into_iter()
        .chain(l.branch_mirrors.values_mut())
        .chain(l.window_mirrors.values_mut())
        {
            self.paths(entries.values_mut().map(Visit::path_mut));
        }
        if let Some(search) = &mut l.main_search {
            if let Some(viewport) = &mut search.viewport {
                self.path(viewport.position.path_mut());
            }
            self.set(&mut search.exceptions);
            if let Some(pos) = &mut search.position {
                self.path(pos.path_mut());
            }
        }
        for tabs in l
            .group_quick_tabs
            .values_mut()
            .chain(l.window_quick_tabs.values_mut())
        {
            self.quick(tabs);
        }
        self.tree_position(&mut l.main_panel.tree_position);
        for search in l.window_searches.values_mut() {
            self.search(search);
        }
        for panel in l.window_panels.values_mut() {
            self.panel(panel);
        }
        for window in &mut l.blank_windows {
            self.paths(window.mirrors.values_mut().map(Visit::path_mut));
            self.quick(&mut window.quick_tabs);
            if let Some(search) = &mut window.search {
                self.search(search);
            }
            if let Some(panel) = &mut window.panel {
                self.panel(panel);
            }
        }
        Ok(())
    }
}

impl Layouts {
    /// Build a complete candidate before touching the profile. A move can
    /// collide with a stale entry for the destination in a named layout.
    pub fn relocated_paths(&self, moves: &[(String, String)]) -> Result<Option<Self>> {
        if moves.is_empty() {
            return Ok(None);
        }
        let moves = Moves::new(moves);
        let mut next = self.clone();
        moves.paths(&mut next.recent);
        if next.recent != self.recent {
            let mut seen = BTreeSet::new();
            next.recent.retain(|p| seen.insert(p.clone()));
        }
        for layout in next.last.iter_mut().chain(next.named.values_mut()) {
            moves.layout(layout)?;
        }
        if &next == self {
            return Ok(None);
        }
        next.validate()?;
        Ok(Some(next))
    }
}
