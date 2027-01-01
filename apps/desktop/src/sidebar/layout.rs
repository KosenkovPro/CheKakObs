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
    pub(crate) fn sidebar_link_options(
        &self,
    ) -> (vault::WindowBacklinks, vault::WindowBacklinks, bool) {
        let saved = &self.sidebar.saved;
        let mut linked = saved.backlink_options.clone();
        let mut plain = saved.mention_options.as_ref().unwrap_or(&linked).clone();
        for (is_plain, panel) in self
            .backlinks
            .iter()
            .map(|p| (self.sidebar.plain, p))
            .chain(
                self.sidebar
                    .companion_links
                    .iter()
                    .map(|(plain, p)| (*plain, p)),
            )
        {
            if is_plain {
                plain = panel.window_options();
            } else {
                linked = panel.window_options();
            }
        }
        (linked, plain, self.sidebar.links.folded)
    }

    pub(crate) fn apply_sidebar_link_options(
        &mut self,
        changes: vault::sidebar_import::DisplayOptions,
        cx: &mut Context<Self>,
    ) {
        if let Some(folded) = changes.outgoing_folded {
            self.fold_outgoing(folded, cx);
        }
        if changes.backlink_order.is_none()
            && changes.backlink_context.is_none()
            && changes.backlink_collapse.is_none()
            && changes.backlink_folded.is_none()
            && changes.mentions_folded.is_none()
        {
            return;
        }
        let (linked, plain, _) = self.sidebar_link_options();
        let saved = &mut self.sidebar.saved;
        // Split legacy inherited settings before changing either report.
        if saved.mention_options.is_none() {
            saved.mention_filter.clone_from(&saved.backlinks);
            saved.show_mention_filter = saved.show_filter;
        }
        saved.backlink_options = linked;
        saved.mention_options = Some(plain);
        changes.apply_links(saved);
        let options = |plain| {
            if plain {
                saved
                    .mention_options
                    .as_ref()
                    .unwrap_or(&saved.backlink_options)
            } else {
                &saved.backlink_options
            }
        };
        if let Some(panel) = self.backlinks.as_mut() {
            panel.import_options(options(self.sidebar.plain));
        }
        if let Some((plain, panel)) = self.sidebar.companion_links.as_mut() {
            panel.import_options(options(*plain));
        }
    }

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
        if let Some(p) = &self.sidebar.suggestions
            && !p.draft
        {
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
