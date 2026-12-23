use super::*;
use std::collections::BTreeSet;
use vault::OutlineState;

#[derive(Clone)]
pub(super) struct DragHeading {
    owner: EntityId,
    revision: String,
    title: String,
    level: usize,
    row: usize,
}
struct Session(AnyWindowHandle, WeakEntity<DragHeading>);
impl Global for Session {}
pub(super) fn dragging(owner: EntityId, w: &Window, cx: &App) -> bool {
    cx.try_global::<Session>().is_some_and(|s| {
        s.0.window_id() == w.window_handle().window_id()
            && s.1
                .upgrade()
                .is_some_and(|drag| drag.read(cx).owner == owner)
    })
}
impl DragHeading {
    fn accepts(&self, owner: EntityId, revision: &str, row: usize, level: usize) -> bool {
        self.owner == owner && self.revision == revision && self.row != row && self.level == level
    }
}
impl Render for DragHeading {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .max_w(px(260.))
            .truncate()
            .child(self.title.clone())
    }
}

struct Restore {
    revision: String,
    previous: Note,
    row: usize,
    destination: usize,
    redo: bool,
}

struct Transition {
    before: String,
    after: String,
    order: vault::SectionOrder,
}
#[derive(Default)]
pub(super) struct Tree {
    pending: Option<(String, OutlineState)>,
    input: Option<Entity<InputState>>,
    filter_text: String,
    pub(super) results: ScrollHandle,
    #[cfg(test)]
    pub(super) first_result: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    moves: std::collections::VecDeque<Transition>,
    reveal: std::cell::Cell<Option<usize>>,
    pub(super) scroll: ScrollHandle,
    pub(super) motion: drag_scroll::Motion,
    current: Option<usize>,
    restore: Option<Restore>,
    revision: String,
    headings: Vec<vault::Heading>,
    folded: BTreeSet<usize>,
    limit: usize,
}
impl Tree {
    pub(super) fn sync_filter(&mut self, cx: &App) {
        let Some(input) = &self.input else { return };
        let q = input.read(cx);
        if q.is_composing() {
            return;
        }
        let value = q.value();
        if self.filter_text != value.as_ref() {
            self.filter_text = value.to_string();
            self.results = ScrollHandle::new();
        }
    }
    pub(super) fn bind_filter(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Entity<InputState> {
        self.sync_filter(cx);
        self.input
            .get_or_insert_with(|| {
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder("Найти заголовок")
                        .default_value(self.filter_text.clone())
                });
                cx.observe(&input, |_, _, cx| cx.notify()).detach();
                input
            })
            .clone()
    }
    pub(super) fn list_scroll(&self) -> &ScrollHandle {
        if self.filter_text.trim().is_empty() {
            &self.scroll
        } else {
            &self.results
        }
    }
    pub(super) fn restore_layout(&mut self, n: &Note, state: &OutlineState) {
        if state.valid() {
            self.pending = Some((n.rev.clone(), state.clone()));
        }
    }
    pub(super) fn snapshot(&mut self, n: &Note) -> Option<OutlineState> {
        // Saving a still-hidden panel must not force a parse or erase pending folds.
        if let Some((revision, state)) = &self.pending {
            return (revision == &n.rev).then(|| state.clone());
        }
        let scroll_y =
            (f32::from(-self.scroll.offset().y).round() as u32).min(OutlineState::MAX_SCROLL);
        let filter = (!self.filter_text.trim().is_empty())
            .then(|| vault::OutlineFilter {
                query: self.filter_text.clone(),
                scroll_y: (f32::from(-self.results.offset().y).round() as u32)
                    .min(OutlineState::MAX_SCROLL),
            })
            .filter(vault::OutlineFilter::valid);
        if filter.is_none()
            && self.folded.is_empty()
            && scroll_y == 0
            && self.limit <= OutlineState::PAGE
        {
            return None;
        }
        self.update(n);
        let limit = self
            .limit
            .min(self.headings.len().max(OutlineState::PAGE))
            .min(OutlineState::MAX_ROWS);
        Some(OutlineState {
            filter,
            folded: self
                .folded
                .iter()
                .copied()
                .take(OutlineState::MAX_FOLDS)
                .collect(),
            limit,
            scroll_y,
        })
    }
    pub(super) fn update(&mut self, n: &Note) {
        if self.revision == n.rev {
            return;
        }
        self.install(n, vault::outline(&n.text));
    }
    pub(super) fn install(&mut self, n: &Note, headings: Vec<vault::Heading>) {
        let order = self.moves.iter().rev().find_map(|m| {
            if m.before == self.revision && m.after == n.rev {
                Some(m.order)
            } else if m.after == self.revision && m.before == n.rev {
                Some(m.order.inverse())
            } else {
                None
            }
        });
        if let Some(order) = order {
            self.folded = self.folded.iter().map(|&i| order.remap(i)).collect();
        } else if !self.folded.is_empty() {
            self.retain_folds(&headings);
        }
        self.headings = headings;
        self.current = order.map(|o| o.destination());
        self.reveal.set(self.current);
        self.limit = self.limit.max(OutlineState::PAGE);
        if let Some((revision, state)) = self.pending.take()
            && revision == n.rev
            && state
                .folded
                .iter()
                .all(|&i| i < self.headings.len() && self.parent(i))
        {
            if let Some(filter) = state.filter {
                self.filter_text = filter.query;
                self.results
                    .set_offset(point(px(0.), -px(filter.scroll_y as f32)));
            }
            self.folded = state.folded.into_iter().collect();
            self.limit = state.limit.min(self.headings.len().max(OutlineState::PAGE));
            self.scroll
                .set_offset(point(px(0.), -px(state.scroll_y as f32)));
        }
        if let Some(index) = self.current {
            self.limit = self.limit.max(index + 1);
        }
        if self.restore.as_ref().is_some_and(|r| r.revision != n.rev) {
            self.restore = None
        }
        self.revision = n.rev.clone();
    }
    fn remember_move(&mut self, previous: &Note, next: &Note, order: vault::SectionOrder) {
        self.update(previous);
        // Keep only revision hashes and indices, never another copy of note text.
        if self.moves.len() == 64 {
            self.moves.pop_front();
        }
        self.moves.push_back(Transition {
            before: previous.rev.clone(),
            after: next.rev.clone(),
            order,
        });
        self.update(next);
    }
    fn retain_folds(&mut self, next: &[vault::Heading]) {
        // Body edits preserve indices. If headings changed, only transfer
        // folds whose level and source title are unique on both sides.
        fn key(h: &vault::Heading) -> (usize, &str) {
            (h.level, &h.source_title)
        }
        if self.headings.len() == next.len()
            && self
                .headings
                .iter()
                .zip(next)
                .all(|(a, b)| a.level == b.level && a.source_title == b.source_title)
        {
            return;
        }
        fn unique(
            items: &[vault::Heading],
        ) -> std::collections::HashMap<(usize, &str), Option<usize>> {
            let mut found = std::collections::HashMap::new();
            for (i, h) in items.iter().enumerate() {
                found
                    .entry(key(h))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i));
            }
            found
        }
        let old = unique(&self.headings);
        let new = unique(next);
        self.folded = self
            .folded
            .iter()
            .filter_map(|&i| {
                let title = key(&self.headings[i]);
                if old[&title] != Some(i) {
                    return None;
                }
                let j = (*new.get(&title)?)?;
                next.get(j + 1)
                    .is_some_and(|h| h.depth > next[j].depth)
                    .then_some(j)
            })
            .collect();
    }
    pub(super) fn extend_drag(&mut self, owner: EntityId, w: &Window, cx: &App) {
        if self.headings.len() > self.limit
            && cx.has_active_drag()
            && dragging(owner, w, cx)
            && self.scroll.max_offset().y > px(0.)
            && self.scroll.max_offset().y + self.scroll.offset().y < px(120.)
            && self.visible("").nth(self.limit).is_some()
        {
            self.limit += OutlineState::PAGE;
        }
    }
    #[cfg(test)]
    pub(super) fn prepare_restart(&mut self) {
        assert!(self.parent(0) && self.parent(2) && self.parent(3));
        self.toggle(Some(0));
        self.toggle(Some(3));
        self.limit = 300;
        self.scroll.set_offset(point(px(0.), px(-870.)));
    }
    #[cfg(test)]
    pub(super) fn pending_restart(&self) -> bool {
        self.pending.is_some() && self.headings.is_empty()
    }
    #[cfg(all(test, windows))]
    pub(super) fn check_moved_fold(&self, last: bool) {
        let index = if last { 150 } else { 0 };
        assert_eq!(self.headings[index].title, "Раздел 0");
        assert_eq!(self.folded, BTreeSet::from([index]));
        assert_eq!(self.visible("").count(), 151);
        if last {
            assert!(self.limit >= 151);
        }
    }
    pub(super) fn clear_restore(&mut self) {
        self.restore = None
    }
    fn at_row(&self, row: usize) -> Option<usize> {
        let i = self
            .headings
            .partition_point(|h| h.row <= row)
            .checked_sub(1)?;
        Some(
            self.folded
                .range(..i)
                .copied()
                .find(|&j| self.headings[j].end > row)
                .unwrap_or(i),
        )
    }
    fn parent(&self, i: usize) -> bool {
        self.headings
            .get(i + 1)
            .is_some_and(|h| h.depth > self.headings[i].depth)
    }
    fn visible<'a>(&'a self, query: &'a str) -> impl Iterator<Item = (usize, &'a vault::Heading)> {
        let mut hidden_until = 0;
        self.headings.iter().enumerate().filter(move |(i, h)| {
            if !query.is_empty() {
                return h.title.to_lowercase().contains(query);
            }
            if h.row < hidden_until {
                return false;
            }
            if self.folded.contains(i) {
                hidden_until = h.end
            }
            true
        })
    }
    fn toggle(&mut self, index: Option<usize>) {
        if let Some(i) = index {
            if !self.folded.remove(&i) {
                self.folded.insert(i);
            }
        } else if self.folded.is_empty() {
            self.folded = (0..self.headings.len())
                .filter(|&i| self.parent(i))
                .collect();
        } else {
            self.folded.clear()
        }
    }
}

impl Desk {
    pub(super) fn poll_heading(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.outline
            || self.outline_panel.is_none()
            || self.panel_index(RightTab::Outline) != Some(self.active)
            || !self.right
            || self.graph.is_some()
            || self.tags.is_some()
        {
            return;
        }
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        let row = if t.reading || t.popout.is_some() {
            let scroll = &t.reading_scroll;
            let (mut index, dy) = scroll.logical_scroll_top();
            if scroll
                .bounds_for_item(index)
                .is_some_and(|b| dy + b.size.height <= px(0.5))
            {
                index += 1
            }
            self.page
                .get(..=index)
                .and_then(|lines| lines.iter().rev().find(|l| l.depth == 0))
                .map(|l| l.source_row as usize)
        } else {
            Some(t.e.read(cx).cursor_position().line as usize)
        };
        let current = row.and_then(|r| t.outline.at_row(r));
        if current != t.outline.current {
            t.outline.current = current;
            cx.notify()
        }
    }

    fn drop_outline_row(
        &mut self,
        source: &DragHeading,
        owner: EntityId,
        row: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.panel_index(RightTab::Outline) else {
            return;
        };
        let t = &self.tabs[i];
        let valid = t.e.entity_id() == owner
            && t.outline.revision == t.n.rev
            && t.outline
                .headings
                .iter()
                .find(|h| h.row == row)
                .is_some_and(|h| source.accepts(owner, &t.n.rev, row, h.level))
            && t.e.read(cx).value().as_ref() == t.n.text
            && !self.v.changed(&t.n.path, &source.revision);
        if !valid {
            self.status = "Перенос отменён · проверьте заметку и уровень заголовка".into();
            cx.notify();
            return;
        }
        if self.focus_sidebar_note(RightTab::Outline, owner, w, cx) {
            self.drop_heading(&source.revision, source.row, row, w, cx)
        }
    }
    pub(super) fn drop_heading(
        &mut self,
        revision: &str,
        from: usize,
        onto: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        if from == onto || !self.workspace.outline {
            return;
        }
        if t.n.rev != revision
            || t.conflict.is_some()
            || t.e.read(cx).is_composing()
            || t.e.read(cx).value().as_ref() != t.n.text
        {
            self.status = "Перенос отменён · проверьте изменения заметки".into();
            cx.notify();
            return;
        }
        let result = self.in_note_window(t, w, cx, |w, cx| {
            let change = self.v.move_section(&t.n.path, revision, from, onto)?;
            let next = change.note;
            let range = change.range;
            t.e.update(cx, |e, cx| {
                e.set_selected_range(range.clone(), cx);
                e.replace(next.text[range].to_owned(), w, cx);
                if e.value().as_ref() != next.text {
                    e.set_value(next.text.clone(), w, cx)
                }
            });
            Ok((next, change.row, change.order))
        });
        match result {
            Ok((next, row, order)) => {
                let t = &mut self.tabs[self.active];
                let previous = std::mem::replace(&mut t.n, next);
                t.outline.remember_move(&previous, &t.n, order);
                t.outline.restore = (t.reading || t.popout.is_some()).then(|| Restore {
                    revision: t.n.rev.clone(),
                    previous,
                    row: from,
                    destination: row,
                    redo: false,
                });
                self.status = "Раздел перемещён · Ctrl+Z для отмены".into();
                self.after_section_move(row, w, cx)
            }
            Err(error) => {
                self.status = error;
                cx.notify()
            }
        }
    }
    fn after_section_move(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.undo_task = None;
        self.redo_task = None;
        self.tabs[self.active].counts = None;
        self.reload_page(cx);
        if !self.term.is_empty() {
            self.refresh(cx)
        }
        self.jump_outline(row as u32, w, cx);
        cx.notify()
    }
    pub(super) fn restore_section(
        &mut self,
        redo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(t) = self.tabs.get(self.active) else {
            return false;
        };
        let Some(r) = &t.outline.restore else {
            return false;
        };
        if (!t.reading && t.popout.is_none()) || redo != r.redo {
            return false;
        }
        if t.n.rev != r.revision
            || t.conflict.is_some()
            || t.e.read(cx).value().as_ref() != t.n.text
        {
            self.status = "Заметка изменилась · отмена недоступна".into();
            cx.notify();
            return true;
        }
        let result = self.in_note_window(t, w, cx, |w, cx| {
            let rev = self.v.save(&t.n.path, &r.revision, &r.previous.text)?;
            t.e.update(cx, |e, cx| {
                reload::replace(e, &t.n.text, &r.previous.text, w, cx)
            });
            Ok(rev)
        });
        match result {
            Ok(rev) => {
                let t = &mut self.tabs[self.active];
                let r = t.outline.restore.as_mut().unwrap();
                std::mem::swap(&mut r.previous, &mut t.n);
                t.n.rev = rev.clone();
                r.revision = rev;
                r.redo = !redo;
                let row = r.row;
                std::mem::swap(&mut r.row, &mut r.destination);
                t.outline.update(&t.n);
                self.status = if redo {
                    "Перенос повторён"
                } else {
                    "Перенос отменён"
                }
                .into();
                self.after_section_move(row, w, cx)
            }
            Err(error) => {
                self.status = error;
                cx.notify()
            }
        }
        true
    }
    pub(super) fn jump_in_mode(&mut self, row: u32, w: &mut Window, cx: &mut Context<Self>) {
        if self.preview()
            && let Some(t) = self.tabs.get(self.active)
            && let Some(i) = self.page.iter().position(|line| {
                line.depth == 0
                    && (line.source_row == row
                        || line
                            .code
                            .as_ref()
                            .and_then(|code| code.header.as_ref())
                            .is_some_and(|h| h.source_row == row))
            })
        {
            let mut parent = self.page[i].parent_callout;
            while let Some(p) = parent {
                if let Some(fold) = self.page[p].callout.as_mut().and_then(|c| c.fold.as_mut()) {
                    *fold = false
                }
                parent = self.page[p].parent_callout;
            }
            t.reading_scroll.scroll_to_top_of_item(i);
            self.view_focus.focus(w, cx);
            cx.notify()
        } else {
            self.action(Cmd::Jump(row), w, cx)
        }
    }
    pub(super) fn toggle_outline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.outline {
            return;
        }
        let close = self.outline_panel.is_some() && self.right && self.graph.is_none();
        if close {
            self.outline_panel = None;
            self.focus_document(w, cx);
            return;
        }
        self.leave_graph();
        self.tags = None;
        self.drafts = None;
        self.trash = None;
        self.history = None;
        self.right = true;
        // A keyboard command can arrive before GPUI draws the newly opened tab.
        let index = self.panel_index(RightTab::Outline);
        if let Some(t) = index.and_then(|i| self.tabs.get_mut(i)) {
            t.outline.update(&t.n);
        }
        let input = if let Some(i) = index {
            let input = self.tabs[i].outline.bind_filter(w, cx);
            input.update(cx, |q, cx| q.focus(w, cx));
            input
        } else {
            cx.new(|cx| InputState::new(w, cx))
        };
        self.outline_panel = Some(input);
    }
    fn go_heading(
        &mut self,
        owner: EntityId,
        row: usize,
        revision: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.e.entity_id() == owner && self.at_note(&t.n.path));
        if !self.focus_sidebar_note(RightTab::Outline, owner, w, cx) || !self.sync(w, cx) {
            return;
        }
        if self.tabs[self.active].n.rev != revision {
            self.status = "Структура обновлена · выберите заголовок ещё раз".into();
            cx.notify();
            return;
        }
        if local {
            self.remember_jump(row as u32, false, cx);
        }
        self.jump_outline(row as u32, w, cx)
    }
    fn jump_outline(&mut self, row: u32, w: &mut Window, cx: &mut Context<Self>) {
        let t = &self.tabs[self.active];
        let Some(h) = t.popout else {
            return self.jump_in_mode(row, w, cx);
        };
        let id = t.e.entity_id();
        if let Err(error) = self.in_note_window(t, w, cx, |other, cx| {
            t.e.update(cx, |editor, cx| {
                let pos = gpui_component::input::Position::new(row, 0);
                editor.unfold_at(pos, cx);
                editor.set_cursor_position(pos, other, cx);
            });
            Ok(())
        }) {
            self.status = error;
            cx.notify();
            return;
        }
        self.select_window(h, id, cx);
    }
    pub(super) fn outline_enter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(q) = &self.outline_panel
            && let Some(t) = self
                .panel_index(RightTab::Outline)
                .and_then(|i| self.tabs.get(i))
        {
            let needle = q.read(cx).value().trim().to_lowercase();
            let row = t.outline.visible(&needle).next().map(|(_, h)| h.row);
            if let Some(row) = row {
                self.go_heading(t.e.entity_id(), row, &t.outline.revision.clone(), w, cx)
            }
        }
    }
    pub(super) fn outline_header(
        &self,
        t: &Tab,
        input: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let hover = self.selected();
        let owner = t.e.entity_id();
        let tree = &t.outline;
        let query = input.read(cx).value();
        div()
            .flex_none()
            .px_2()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(self.accent())
                            .child("СТРУКТУРА"),
                    )
                    .when(
                        query.trim().is_empty() && tree.headings.iter().any(|h| h.depth > 0),
                        |d| {
                            d.child(
                                div()
                                    .id("fold-all")
                                    .p_1()
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover))
                                    .child(if tree.folded.is_empty() {
                                        "Свернуть"
                                    } else {
                                        "Раскрыть"
                                    })
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if let Some(t) =
                                            s.tabs.iter_mut().find(|t| t.e.entity_id() == owner)
                                        {
                                            t.outline.toggle(None);
                                        }
                                        cx.notify()
                                    })),
                            )
                        },
                    )
                    .child(self.btn(80082, "×".into(), Cmd::Outline, cx)),
            )
            .child(Input::new(input))
    }
    pub(super) fn outline_view(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        let hover = self.selected();
        let owner = t.e.entity_id();
        let tree = &t.outline;
        let reveal = tree.reveal.take();
        let query = tree.filter_text.trim().to_lowercase();
        let mut view = div().flex().flex_col().gap_1();
        if tree.visible(&query).next().is_none() {
            return view.child(div().text_xs().py_2().child(if query.is_empty() {
                "Нет заголовков"
            } else {
                "Нет совпадений"
            }));
        }
        for (count, (i, h)) in tree.visible(&query).enumerate() {
            if count == tree.limit {
                view = view.child(
                    div()
                        .id("outline-more")
                        .p_2()
                        .cursor_pointer()
                        .child("Показать ещё")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(t) = s.tabs.iter_mut().find(|t| t.e.entity_id() == owner) {
                                t.outline.limit += OutlineState::PAGE;
                            }
                            cx.notify()
                        })),
                );
                break;
            }
            let row = h.row;
            let arrow = div().w(px(18.)).flex_shrink_0().text_color(self.accent());
            let arrow = if tree.parent(i) && query.is_empty() {
                arrow
                    .id(("branch", i))
                    .when(i == 0, |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 188800);
                        d
                    })
                    .cursor_pointer()
                    .child(if tree.folded.contains(&i) {
                        "▸"
                    } else {
                        "▾"
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(t) = s.tabs.iter_mut().find(|t| t.e.entity_id() == owner) {
                            t.outline.toggle(Some(i));
                        }
                        cx.notify()
                    }))
                    .into_any_element()
            } else {
                arrow.into_any_element()
            };
            let title = h.title.clone();
            let tip = format!(
                "{} · строка {} · перетащите на заголовок того же уровня",
                title,
                row + 1
            );
            let desk = cx.weak_entity();
            let note = t.n.path.clone();
            let revision = t.n.rev.clone();
            let level = h.level;
            let heading_revision = tree.revision.clone();
            let hover_revision = tree.revision.clone();
            let drag = DragHeading {
                owner,
                revision: tree.revision.clone(),
                row,
                title: title.clone(),
                level,
            };
            let accent = self.accent();
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .ml(px(10. * h.depth as f32))
                    .when(reveal == Some(i) && query.is_empty(), |d| {
                        let scroll = tree.scroll.clone();
                        d.on_children_prepainted(move |children, w, _| {
                            let Some(target) = children.last().copied() else {
                                return;
                            };
                            let bounds = scroll.bounds();
                            let delta = if target.top() < bounds.top() {
                                bounds.top() - target.top()
                            } else if target.bottom() > bounds.bottom() {
                                bounds.bottom() - target.bottom()
                            } else {
                                return;
                            };
                            let mut offset = scroll.offset();
                            offset.y += delta;
                            scroll.set_offset(offset);
                            w.request_animation_frame();
                        })
                    })
                    .child(arrow)
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "heading-{}-{row}",
                                tree.revision
                            )))
                            .when(count < 2 || count == 150, |d| {
                                #[cfg(all(test, windows))]
                                let d = smoke::toolbar_point(d, 188601 + count);
                                d
                            })
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .px_1()
                            .rounded_sm()
                            .when(tree.current == Some(i), |d| d.bg(hover).text_color(accent))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .child(div().truncate().child(title))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            })
                            .when(query.is_empty(), |d| {
                                d.on_drag(drag, |drag, _, w, cx| {
                                    let preview = cx.new(|_| drag.clone());
                                    cx.set_global(Session(w.window_handle(), preview.downgrade()));
                                    preview
                                })
                                .drag_over::<DragHeading>(move |d, source, _, _| {
                                    if source.row == row {
                                        d
                                    } else if !source.accepts(owner, &hover_revision, row, level) {
                                        d.text_color(rgb(0xe07080))
                                    } else if source.row < row {
                                        d.border_b_2().border_color(accent)
                                    } else {
                                        d.border_t_2().border_color(accent)
                                    }
                                })
                                .on_drop(cx.listener(
                                    move |s, source: &DragHeading, w, cx| {
                                        s.drop_outline_row(source, owner, row, w, cx)
                                    },
                                ))
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.go_heading(owner, row, &heading_revision, w, cx)
                            }))
                            .context_menu(move |menu, _, cx| {
                                let Some(desk_entity) = desk.upgrade() else {
                                    return menu;
                                };
                                let s = desk_entity.read(cx);
                                let Some(t) = s.tabs.iter().find(|t| {
                                    t.e.entity_id() == owner
                                        && t.n.path == note
                                        && t.n.rev == revision
                                }) else {
                                    return menu;
                                };
                                let Ok(mark) = vault::Bookmark::heading(&note, &t.n.text, row)
                                else {
                                    return menu;
                                };
                                bookmarks::menu_item(menu, &desk, Cmd::ToggleMark(mark), cx)
                            }),
                    ),
            );
        }
        #[cfg(test)]
        let view = if !query.is_empty() {
            let first = tree.first_result.clone();
            let scroll = tree.results.clone();
            view.on_children_prepainted(move |rows, _, _| {
                first.set(
                    rows.iter()
                        .position(|row| scroll.bounds().contains(&row.center())),
                );
            })
        } else {
            view
        };
        view
    }
}

#[cfg(test)]
mod tests {
    use super::Tree;
    #[test]
    fn folds_follow_only_unambiguous_parents_on_external_edits() {
        let mut tree = Tree {
            headings: vault::outline("# Х\n## Ветка\n# Я\n## А\n# Я\n## Б"),
            ..Tree::default()
        };
        tree.toggle(None);
        tree.retain_folds(&vault::outline(
            "Текст\n# Х\n## Ветка\n# Я\n## А\n# Я\n## Б",
        ));
        assert_eq!(tree.folded, [0, 2, 4].into());
        let next = vault::outline("# Введение\n# Х\n## Ветка\n# Я\n## А\n# Я\n## Б");
        tree.retain_folds(&next);
        assert_eq!(tree.folded, [1].into());
        tree.headings = next;
        tree.retain_folds(&vault::outline("# Х\n# Я\n## А"));
        assert!(tree.folded.is_empty());
    }
    #[test]
    fn folding_and_search_keep_duplicate_rows() {
        let mut tree = Tree {
            headings: vault::outline("# Один\n## Часть\n#### Здесь\n# Два\n## Часть"),
            ..Tree::default()
        };
        let rows = |tree: &Tree, q: &str| tree.visible(q).map(|(_, h)| h.row).collect::<Vec<_>>();
        tree.toggle(Some(0));
        assert_eq!(rows(&tree, ""), [0, 3, 4]);
        assert_eq!(rows(&tree, "часть"), [1, 4]);
        tree.toggle(None);
        assert_eq!(rows(&tree, ""), [0, 1, 2, 3, 4]);
        tree.toggle(None);
        assert_eq!(rows(&tree, ""), [0, 3]);
        tree.toggle(Some(0));
        assert_eq!(rows(&tree, ""), [0, 1, 3]);
    }
}
