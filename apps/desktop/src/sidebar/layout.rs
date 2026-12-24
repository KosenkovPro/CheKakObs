use super::*;

fn filter(input: &Entity<InputState>, cx: &App) -> String {
    let query = input.read(cx).value();
    if vault::WindowPanel::filter_valid(&query) {
        query.to_string()
    } else {
        String::new()
    }
}
fn capture_backlinks(state: &mut vault::MainPanel, p: &backlinks::Panel, cx: &App) {
    state.backlinks = filter(&p.filter, cx);
    state.show_filter = p.show_filter;
    state.backlink_options = p.window_options();
}

impl Desk {
    pub(crate) fn park_backlinks(&mut self, cx: &App) {
        if let Some(panel) = self.backlinks.take() {
            capture_backlinks(&mut self.sidebar.saved, &panel, cx);
        }
    }

    pub(crate) fn snapshot_main_panel(&self, cx: &App) -> vault::MainPanel {
        // Hidden panels are created lazily. Preserve their restored queries
        // even if the user saves the workspace before opening them.
        let mut state = self.sidebar.saved.clone();
        if let Some(input) = &self.sidebar.links.input {
            state.outgoing = filter(input, cx);
        }
        if let Some(input) = &self.sidebar.properties.input {
            state.properties = filter(input, cx);
        }
        if let Some(input) = &self.footnote_list.borrow().input {
            state.footnotes = filter(input, cx);
        }
        if let Some(panel) = &self.backlinks {
            capture_backlinks(&mut state, panel, cx);
        }
        if let Some(panel) = self.main_tags() {
            state.tags = Some(panel.snapshot());
        }
        state
    }
}
