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
            tags: self.window_tag_state(id).or_else(|| r.tags.clone()),
            backlink_options: r.panel.window_options(),
            kind: r.kind,
            visible: r.visible,
            pin: r
                .pin
                .and_then(|id| self.link_source(id))
                .map(|t| t.n.path.clone()),
            filters: r.index.filters(cx).map(safe),
            backlinks: safe(r.panel.filter.read(cx).value().to_string()),
            show_filter: r.panel.show_filter,
            outline: r.index.snapshot_outline(self),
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
        let pin = state.pin.as_ref().and_then(|path| {
            self.tabs
                .iter()
                .chain(self.linked_sources.values())
                .find(|t| t.n.path == *path)
                .map(|t| t.e.entity_id())
        });
        let mut panel = backlinks::Panel::new(w, cx);
        panel.restore_options(state.backlink_options);
        panel.show_filter = state.show_filter;
        if !state.backlinks.is_empty() {
            panel
                .filter
                .update(cx, |q, cx| q.set_value(state.backlinks, w, cx));
        }
        let mut index = references::Index::new(w, cx, state.filters, state.outline);
        index.select_filter(kind);
        self.window_mentions.insert(
            window.window_id(),
            Rail {
                window,
                tags: state.tags,
                pin,
                visible: state.visible,
                kind,
                index,
                panel,
                suggestions: None,
                jump: Arc::new(()),
                error: None,
            },
        );
        self.watch_backlinks(cx);
        cx.notify();
    }
}
