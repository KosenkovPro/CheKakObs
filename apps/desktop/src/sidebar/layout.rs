use super::*;

fn filter(input: &Entity<InputState>, cx: &App) -> String {
    let query = input.read(cx).value();
    if vault::WindowPanel::filter_valid(&query) {
        query.to_string()
    } else {
        String::new()
    }
}
fn capture_backlinks(state: &mut vault::MainPanel, plain: bool, p: &backlinks::Panel, cx: &App) {
    if plain {
        state.mention_filter = filter(&p.filter, cx);
        state.show_mention_filter = p.show_filter;
        state.mention_options = Some(p.window_options());
        return;
    }
    state.backlinks = filter(&p.filter, cx);
    state.show_filter = p.show_filter;
    state.backlink_options = p.window_options();
}

impl Desk {
    pub(crate) fn park_backlinks(&mut self, cx: &App) {
        if let Some(panel) = self.backlinks.take() {
            capture_backlinks(&mut self.sidebar.saved, self.sidebar.plain, &panel, cx);
        }
    }

    pub(crate) fn park_companion_links(&mut self, cx: &App) {
        if let Some((plain, panel)) = self.sidebar.companion_links.take() {
            capture_backlinks(&mut self.sidebar.saved, plain, &panel, cx);
        }
    }

    pub(crate) fn restore_main_panel(&mut self, state: vault::MainPanel) {
        self.sidebar.links.folded = state.outgoing_folded;
        (self.mark_cursor.selected, self.mark_scroll) =
            bookmarks::Cursor::restored(state.bookmark_position.as_ref(), self);
        self.pending_tree = state.tree_position.clone();
        self.tree_scroll = Default::default();
        self.tree_cursor = None;
        self.selection = Default::default();
        self.followed_file = None;
        self.sidebar.saved = state;
    }

    pub(crate) fn snapshot_main_panel(&self, cx: &App) -> vault::MainPanel {
        // Hidden panels are created lazily. Preserve their restored queries
        // even if the user saves the workspace before opening them.
        let mut state = self.sidebar.saved.clone();
        state.outgoing_folded = self.sidebar.links.folded;
        state.outgoing_position = self.snapshot_outgoing();
        state.tree_position = tree_selection::layout::snapshot(
            &self.pending_tree,
            self.tree_cache
                .as_ref()
                .map_or(&[], |cache| cache.paths.as_slice()),
            &self.tree_scroll,
            &self.selection,
            &self.tree_cursor,
            self,
        );
        state.bookmark_position = self.mark_cursor.snapshot(&self.mark_scroll, self);
        if let Some(p) = &self.sidebar.suggestions {
            state.suggestion_position = Some(p.snapshot());
        }
        if let Some(input) = &self.sidebar.links.input {
            state.outgoing = filter(input, cx);
        }
        let catalog = &self.sidebar.catalog;
        state.catalog_active = catalog.active;
        state.catalog_by_count = catalog.by_count;
        state.catalog_reverse = catalog.reverse;
        state.catalog_position = catalog.snapshot_position();
        state.catalog_filter = catalog
            .input
            .as_ref()
            .map_or_else(|| catalog.initial_query.clone(), |q| filter(q, cx));
        if let Some(input) = &self.sidebar.properties.input {
            state.properties = filter(input, cx);
        }
        if let Some(input) = &self.footnote_list.borrow().input {
            state.footnotes = filter(input, cx);
        }
        if let Some(panel) = &self.backlinks {
            capture_backlinks(&mut state, self.sidebar.plain, panel, cx);
        }
        if let Some((plain, panel)) = &self.sidebar.companion_links {
            capture_backlinks(&mut state, *plain, panel, cx);
        }
        if let Some(tags) = self.main_tag_state() {
            state.tags = Some(tags);
        }
        state
    }
}
