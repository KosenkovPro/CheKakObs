use super::*;

impl Desk {
    pub(crate) fn snapshot_window_panel(
        &self,
        id: WindowId,
        cx: &App,
    ) -> Option<vault::WindowPanel> {
        let r = self.window_mentions.get(&id)?;
        let safe = |s: String| {
            if vault::WindowPanel::filter_valid(&s) {
                s
            } else {
                String::new()
            }
        };
        Some(vault::WindowPanel {
            outgoing_folded: r.index[RightTab::Outgoing].links_folded,
            outgoing_position: r.index[RightTab::Outgoing].snapshot_links(self, cx),
            suggestion_position: r
                .suggestions
                .as_ref()
                .filter(|p| !p.draft)
                .map(|p| p.snapshot())
                .or_else(|| r.index[RightTab::Outgoing].parked_suggestions.clone()),
            catalog_active: r.catalog.active,
            catalog_by_count: r.catalog.by_count,
            catalog_reverse: r.catalog.reverse,
            catalog_position: r.catalog.snapshot_position(),
            catalog_filter: safe(r.catalog.input.as_ref().map_or_else(
                || r.catalog.initial_query.clone(),
                |q| q.read(cx).value().to_string(),
            )),
            companion: r.companion.or(r.preferred_companion),
            docked: r.docked.clone(),
            navigation_percent: (r.navigation_percent != 50).then_some(r.navigation_percent),
            width: (r.width != DEFAULT_WIDTH).then_some(r.width),
            tags: self.window_tag_state(id).or_else(|| r.tags.clone()),
            backlink_options: r.panel.window_options(),
            mention_options: Some(r.plain.window_options()),
            mention_filter: safe(r.plain.filter.read(cx).value().to_string()),
            show_mention_filter: r.plain.show_filter,
            kind: r.kind,
            visible: r.visible,
            pin: None,
            pins: r
                .pins
                .iter()
                .filter_map(|(&kind, &id)| Some((kind, self.link_source(id)?.n.path.clone())))
                .collect(),
            filters: r.index.filters(cx).map(safe),
            backlinks: safe(r.panel.filter.read(cx).value().to_string()),
            show_filter: r.panel.show_filter,
            outline: r.index[RightTab::Outline].snapshot_outline(self),
        })
    }

    pub(crate) fn restore_window_panel(
        &mut self,
        state: vault::WindowPanel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let window = w.window_handle();
        if !self.has_window(window)
            || !self.has_rail()
            || self.window_mentions.contains_key(&window.window_id())
        {
            return;
        }
        let kind = if self.rail_enabled(state.kind) {
            state.kind
        } else {
            self.default_rail()
        };
        // Only bind to sources already restored by the workspace. A saved pin
        // never opens a file or creates a new editor.
        let pins = [
            RightTab::Outline,
            RightTab::Properties,
            RightTab::Footnotes,
            RightTab::History,
            RightTab::Backlinks,
            RightTab::Outgoing,
        ]
        .into_iter()
        .filter_map(|kind| {
            let path = state.target(kind)?;
            self.tabs
                .iter()
                .chain(self.linked_sources.values())
                .find(|t| t.n.path == *path)
                .map(|t| (kind, t.e.entity_id()))
        })
        .collect();
        let mut plain = backlinks::Panel::new(w, cx, self.appearance.language);
        let (options, query, show) = match state.mention_options {
            Some(options) => (options, state.mention_filter, state.show_mention_filter),
            None => (
                state.backlink_options.clone(),
                state.backlinks.clone(),
                state.show_filter,
            ),
        };
        plain.restore_options(options);
        plain.show_filter = show;
        if !query.is_empty() {
            plain.filter.update(cx, |q, cx| q.set_value(query, w, cx));
        }
        let mut panel = backlinks::Panel::new(w, cx, self.appearance.language);
        panel.restore_options(state.backlink_options);
        panel.show_filter = state.show_filter;
        if !state.backlinks.is_empty() {
            panel
                .filter
                .update(cx, |q, cx| q.set_value(state.backlinks, w, cx));
        }
        let mut index = references::Indices::new(
            w,
            cx,
            state.filters,
            state.outline,
            self.appearance.language,
        );
        index[RightTab::Outgoing].links_folded = state.outgoing_folded;
        index[RightTab::Outgoing].parked_links = state.outgoing_position;
        index[RightTab::Outgoing].parked_suggestions = state.suggestion_position;
        self.window_mentions.insert(
            window.window_id(),
            Rail {
                docked: state.docked,
                preferred_companion: state.companion,
                companion: None,
                navigation_percent: state.navigation_percent.unwrap_or(50).clamp(20, 80),
                window,
                width: state.width.unwrap_or(DEFAULT_WIDTH).clamp(160, 600),
                tags: state.tags,
                pins,
                visible: state.visible,
                kind,
                index,
                panel,
                plain,
                catalog: {
                    let mut catalog = crate::properties::CatalogPanel::default();
                    catalog.active = state.catalog_active;
                    catalog.by_count = state.catalog_by_count;
                    catalog.reverse = state.catalog_reverse;
                    catalog.parked = state.catalog_position;
                    catalog.initial_query = state.catalog_filter;
                    catalog
                },
                history: None,
                suggestions: None,
                jump: Arc::new(()),
                error: None,
            },
        );
        self.watch_backlinks(cx);
        cx.notify();
    }
}
