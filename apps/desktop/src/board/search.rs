use super::*;

// Use the actual search excerpt: looking up the first equal substring in a
// label would lose the selected occurrence, especially for a repeated word.
pub(super) struct Excerpt {
    pub(super) location: Option<(u32, usize, std::ops::Range<usize>)>,
    pub(super) before: String,
    pub(super) matched: String,
    pub(super) after: String,
}
impl Excerpt {
    pub(super) fn around(text: &str, range: &std::ops::Range<usize>) -> Self {
        let start = range.start.saturating_sub(180);
        let end = (range.end + 180).min(text.len());
        Self {
            location: None,
            before: text[text.ceil_char_boundary(start)..range.start].to_owned(),
            matched: text[range.clone()].to_owned(),
            after: text[range.end..text.floor_char_boundary(end)].to_owned(),
        }
    }
}
impl From<vault::SearchHit> for Excerpt {
    fn from(hit: vault::SearchHit) -> Self {
        Self {
            location: None,
            before: hit.before,
            matched: hit.matched,
            after: hit.after,
        }
    }
}
// Advance in source order so large cards with many matches are scanned once.
#[derive(Default)]
pub(super) struct CardCursor {
    offset: usize,
    line: u32,
    column: usize,
}
impl CardCursor {
    pub(super) fn advance(&mut self, text: &str, start: usize) -> (u32, usize) {
        let gap = &text[self.offset..start];
        self.line += gap.bytes().filter(|&b| b == b'\n').count() as u32;
        self.column = match gap.rsplit_once('\n') {
            Some((_, tail)) => tail.encode_utf16().count(),
            None => self.column + gap.encode_utf16().count(),
        };
        self.offset = start;
        (self.line + 1, self.column + 1)
    }
}

impl Excerpt {
    pub(super) fn graph_link(
        text: &str,
        row: u32,
        column: u32,
        span: std::ops::Range<usize>,
    ) -> Option<Self> {
        let matched = text.get(span.clone()).filter(|s| !s.is_empty())?;
        let column = column as usize + 1;
        let start = text.ceil_char_boundary(span.start.saturating_sub(180));
        let end = text.floor_char_boundary((span.end + 180).min(text.len()));
        Some(Self {
            before: text[start..span.start].to_owned(),
            matched: matched.chars().take(180).collect(),
            after: text[span.end..end].to_owned(),
            location: Some((row + 1, column, span)),
        })
    }
}
pub(super) fn excerpt(hit: &Excerpt, width: Pixels, light: bool) -> StyledText {
    let count = ((f32::from(width) / 9.) as usize).clamp(4, 86);
    let prefix = hit.before.rsplit('\n').next().unwrap_or("");
    let suffix = hit.after.split('\n').next().unwrap_or("");
    let matched = hit.matched.split('\n').next().unwrap_or("");
    let continued = hit
        .location
        .as_ref()
        .is_some_and(|(_, _, span)| matched.len() < span.len());
    let suffix = if continued { "" } else { suffix };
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
    if continued || tail.next().is_some() || matched.chars().nth(count).is_some() {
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
    pub(super) fn marked_source(&self) -> Option<(&vault::CanvasMatch, std::ops::Range<usize>)> {
        let target = self.marked.as_ref()?;
        let (_, _, span) = self.excerpt.as_ref()?.location.as_ref()?;
        self.external.is_none().then(|| (target, span.clone()))
    }

    pub(super) fn label_width(&self, id: &str) -> Pixels {
        if matches!(&self.marked, Some(vault::CanvasMatch::Edge(key)) if key == id)
            && self.excerpt.is_some()
        {
            (self.bounds.get().size.width - px(16.)).clamp(px(48.), px(300.))
        } else {
            px(96.)
        }
    }

    pub(super) fn label_bounds(
        &self,
        index: usize,
        curve: [Point<Pixels>; 4],
    ) -> Option<Bounds<Pixels>> {
        let edge = &self.data.edges[index];
        let marked = self.selected_edge == Some(index)
            || matches!(&self.marked,Some(vault::CanvasMatch::Edge(id)) if id==&edge.id);
        if edge.label.as_ref().is_none_or(|s| s.is_empty())
            || !show_label(self.scale(), curve[3] - curve[0], marked)
        {
            return None;
        }
        let width = self.label_width(&edge.id);
        Some(Bounds::new(
            cubic(curve, 0.5) - point(width * 0.5, px(11.)),
            size(width, px(22.)),
        ))
    }

    pub(super) fn marked_label_at(&self, p: Point<Pixels>) -> Option<usize> {
        let vault::CanvasMatch::Edge(id) = self.marked.as_ref()? else {
            return None;
        };
        let index = self.data.edges.iter().position(|edge| &edge.id == id)?;
        let edge = &self.data.edges[index];
        let from = self.screen(&self.data.nodes[self.data.index[&edge.from_node]]);
        let to = self.screen(&self.data.nodes[self.data.index[&edge.to_node]]);
        let curve = edge_curve(from, to, edge);
        if !curve_visible(&curve, self.bounds.get().size)
            || !self
                .label_bounds(index, curve)
                .is_some_and(|r| r.contains(&p))
        {
            return None;
        }
        Some(index)
    }

    pub(super) fn pick_marked_label(&mut self, p: Point<Pixels>, cycle: bool) -> bool {
        let Some(index) = self.marked_label_at(p) else {
            return false;
        };
        self.options_open = false;
        self.multi.clear();
        self.selected_node = None;
        self.explicit_layer = None;
        self.selected_edge = Some(index);
        if cycle {
            self.selected_edge = self.edge_at(p, true, true);
            self.marked = None;
        }
        true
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
        separate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = view.path.clone();
        if !separate
            && self.files_out.contains_key(&path)
            && !self.active_file_parked(&path)
            && self.board.as_ref().is_some_and(|b| b.path == path)
        {
            if self.board.as_ref().is_some_and(|b| b.can_reveal_match()) {
                self.show_prepared_board(path, Some(view), w, cx);
            } else {
                self.status = "Завершите действие на холсте и повторите переход".into();
                cx.notify();
            }
            return;
        }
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
