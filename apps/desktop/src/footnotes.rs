use super::*;
use gpui_component::input::Rope;

mod navigation;
mod panel;
pub(crate) mod rows;
pub(super) use panel::List;
impl Desk {
    pub(super) fn follow_editor_marker(
        &self,
        id: EntityId,
        at: usize,
        body: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_marker(id, at);
        self.reveal_editor_range(id, body, w, cx);
    }
    pub(super) fn reveal_editor_range(
        &self,
        id: EntityId,
        range: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(t) = self.tabs.iter().find(|t| t.e.entity_id() == id) {
            t.e.update(cx, |e, cx| {
                if e.is_composing() {
                    return;
                }
                for at in [range.start, range.end] {
                    let row = e.text().byte_to_line_idx(at, ropey::LineType::LF);
                    e.unfold_at(gpui_component::input::Position::new(row as u32, 0), cx);
                }
                e.set_selected_range(range, cx);
                e.focus(w, cx);
            });
        }
    }
    pub(super) fn toggle_footnotes(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.footnotes {
            return;
        }
        let show = !self.footnote_panel || !self.right || self.graph.is_some();
        self.leave_graph();
        self.close_tags();
        self.outline_panel = None;
        self.drafts = None;
        self.trash = None;
        self.close_primary_history();
        self.footnote_panel = show;
        self.right = true;
        cx.notify();
    }
    pub(super) fn edit_footnote(
        &mut self,
        id: EntityId,
        source: &Rope,
        body: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        if !self.workspace.footnotes
            || t.e.entity_id() != id
            || t.conflict.is_some()
            || t.e.read(cx).is_composing()
            || !ropey::extra::esoterica::ropes_are_instances(source, t.e.read(cx).text())
            || t.popout.is_some()
        {
            self.status = "Проверьте вкладку и изменения перед правкой сноски".into();
            cx.notify();
            return;
        }
        t.reading = false;
        self.reveal_editor_range(id, body, w, cx);
        cx.notify();
    }
    pub(super) fn footnote_row(
        rows: &[vault::ReadingLine],
        origin: &Arc<vault::ReadingOrigin>,
        action: &vault::Inline,
    ) -> Option<usize> {
        rows.iter().position(|line| {
            line.origin.as_ref().is_some_and(|o| Arc::ptr_eq(o, origin)) && match action {
                vault::Inline::Footnote(i) => line.layout.footnote_start == Some(*i),
                vault::Inline::Return(i, row) => line.covers_row(*row)
                    && line.spans.iter().any(
                        |(_, candidate)| matches!(candidate, vault::Inline::Footnote(j) if j==i),
                    ),
                _ => false,
            }
        })
    }
    pub(super) fn follow_footnote(
        &mut self,
        pane: PaneTarget,
        origin: &Arc<vault::ReadingOrigin>,
        action: &vault::Inline,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Switching tab groups can re-render the page. Navigate in place so
        // a repeated embed stays bound to its own rendered rows and scroll.
        let (rows, scroll) = if pane == PaneTarget::Active {
            if !self.preview() || self.special_view() || self.graph.is_some() {
                return;
            }
            let Some(t) = self.tabs.get(self.active) else {
                return;
            };
            (&mut self.page, &t.reading_scroll)
        } else {
            let Some(p) = pane.pane_mut(self).filter(|p| p.state.reading) else {
                return;
            };
            (&mut p.page, &p.scroll)
        };
        let Some(i) = Self::footnote_row(rows, origin, action) else {
            return;
        };
        Self::reveal_reading_row(rows, i);
        scroll.remember_folds(rows);
        scroll.scroll_to_top_of_item(i);
        if pane == PaneTarget::Active {
            self.view_focus.focus(w, cx);
        }
        cx.notify();
    }
}
