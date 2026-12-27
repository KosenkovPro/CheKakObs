use super::*;

// Use the actual search excerpt: looking up the first equal substring in a
// label would lose the selected occurrence, especially for a repeated word.
pub(super) struct Excerpt {
    pub(super) before: String,
    pub(super) matched: String,
    pub(super) after: String,
}
impl From<vault::SearchHit> for Excerpt {
    fn from(hit: vault::SearchHit) -> Self {
        Self {
            before: hit.before,
            matched: hit.matched,
            after: hit.after,
        }
    }
}
pub(super) fn excerpt(hit: &Excerpt, width: Pixels, light: bool) -> StyledText {
    let count = ((f32::from(width) / 9.) as usize).clamp(4, 86);
    let prefix = hit.before.rsplit('\n').next().unwrap_or("");
    let suffix = hit.after.split('\n').next().unwrap_or("");
    let matched = hit.matched.split('\n').next().unwrap_or("");
    let matched_len = matched.chars().take(count).count();
    let budget = count.saturating_sub(matched_len + 2);
    let left = (budget / 2).min(10);
    let start = prefix
        .char_indices()
        .rev()
        .nth(left)
        .map_or(0, |(i, c)| i + c.len_utf8());
    let mut text = String::new();
    if start > 0 && budget > 0 {
        text.push('…');
    }
    text.push_str(&prefix[start..]);
    let begin = text.len();
    text.extend(
        matched
            .chars()
            .take(count)
            .map(|c| if c.is_control() { ' ' } else { c }),
    );
    let end = text.len();
    let mut tail = suffix.chars();
    text.extend(
        tail.by_ref()
            .take(budget.saturating_sub(prefix[start..].chars().count())),
    );
    if tail.next().is_some() || matched.chars().nth(count).is_some() {
        text.push('…');
    }
    let text = StyledText::new(text.replace(['\t', '\r'], " "));
    if begin == end {
        return text;
    }
    text.with_highlights([(
        begin..end,
        HighlightStyle {
            background_color: Some(rgb(if light { 0xffdf8a } else { 0x81591e }).into()),
            color: Some(rgb(if light { 0x352300 } else { 0xfff6dc }).into()),
            ..Default::default()
        },
    )])
}

impl View {
    pub(super) fn label_width(&self, id: &str) -> Pixels {
        if matches!(&self.marked, Some(vault::CanvasMatch::Edge(key)) if key == id)
            && self.excerpt.is_some()
        {
            (self.bounds.get().size.width - px(16.)).clamp(px(48.), px(300.))
        } else {
            px(96.)
        }
    }

    pub(super) fn marked_label_at(&self, p: Point<Pixels>) -> Option<usize> {
        let vault::CanvasMatch::Edge(id) = self.marked.as_ref()? else {
            return None;
        };
        let index = self.data.edges.iter().position(|edge| &edge.id == id)?;
        let edge = &self.data.edges[index];
        let from = self.screen(&self.data.nodes[self.data.index[&edge.from_node]]);
        let to = self.screen(&self.data.nodes[self.data.index[&edge.to_node]]);
        let offset = p - cubic(edge_curve(from, to, edge), 0.5);
        (offset.x.abs() <= self.label_width(id) * 0.5 && offset.y.abs() <= px(11.)).then_some(index)
    }

    fn can_reveal_match(&self) -> bool {
        self.edit.is_none()
            && self.history.is_none()
            && self.drag.is_none()
            && self.gesture.is_none()
            && self.wire.is_none()
    }
}

impl Desk {
    pub(super) fn reveal_canvas_match(
        &mut self,
        view: View,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = view.path.clone();
        if let Some(link) = self.files_out.get(&path) {
            let child = link.view.clone();
            let opened = link
                .window
                .update(cx, |_, win, cx| {
                    win.activate_window();
                    child.update(cx, |desk, cx| {
                        if !desk.workspace.canvas
                            || !desk.guard_board_edit(cx)
                            || !desk
                                .board
                                .as_ref()
                                .is_some_and(|b| b.path == path && b.can_reveal_match())
                        {
                            return false;
                        }
                        desk.show_prepared_board(path.clone(), Some(view), win, cx);
                        desk.board.as_ref().is_some_and(|v| v.marked.is_some())
                    })
                })
                .unwrap_or(false);
            if opened {
                self.visit_document(&path);
            } else {
                self.status = "Завершите действие в окне холста и повторите переход".into();
            }
            cx.notify();
            return;
        }
        if self.board.as_ref().is_some_and(|b| !b.can_reveal_match()) {
            self.status = "Завершите действие на холсте и повторите переход".into();
            cx.notify();
            return;
        }
        // A board parked in a third or later group belongs to that leaf.
        // Focus it before normal file dispatch can allocate a second tab.
        if !self.file_slots.iter().any(|(file, _)| file == &path)
            && !self
                .split
                .as_ref()
                .is_some_and(|p| p.state.file_slots.iter().any(|(file, _)| file == &path))
            && let Some(target) = self.grid.branches.iter().find_map(|(_, pane)| {
                pane.state
                    .file_slots
                    .iter()
                    .any(|(file, _)| file == &path)
                    .then(|| PaneTarget::Branch(pane.mirror.entity_id()))
            })
            && !target.focus(self, w, cx)
        {
            return;
        }
        self.dispatch(
            Cmd::Open(path),
            Some(PreparedOpen::Canvas(Box::new(view))),
            w,
            cx,
        );
    }
}
