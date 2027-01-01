use super::*;
use file_window::FileState;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;
use vault::{Split, View};

// Hidden views have no EditorState. Keep their last text as a shared rope,
// never in the layout file, so their byte offsets can follow local edits.
pub(super) fn track_ranges(view: &mut View, before: &Rope, after: &Rope) {
    if (view.selections.is_empty()
        && view.scroll_anchor.is_none()
        && view.reading_anchor.is_none()
        && view.editor_folds.is_none()
        && view.reading_folds.is_none())
        || ropes_are_instances(before, after)
        || before == after
    {
        return;
    }
    view.reading_folds = None;
    let old = before.to_string();
    let mut ranges = view
        .selections
        .iter()
        .filter(|&&(a, b, _)| a <= b && old.is_char_boundary(a) && old.is_char_boundary(b))
        .map(|&(a, b, r)| (a..b, r))
        .collect();
    reload::remap_hidden(before, after, &old, &after.to_string(), &mut ranges, view);
    view.selections = ranges
        .into_iter()
        .map(|(r, b)| (r.start, r.end, b))
        .collect();
}

pub(super) struct Pane {
    pub pane_width: crate::fonts::PaneWidth,
    pub file: Option<pane_file::Preview>,
    pub page: Vec<vault::ReadingLine>,
    pub selection: reading::selection::Selection,
    pub selection_focus: FocusHandle,
    pub reader_find: Option<reading::find::Find>,
    pub embeds: reading::Embeds,
    pub scroll: reading::Viewport,
    pub state: Split,
    pub mirror: Entity<EditorState>,
    pub last_reference: std::cell::Cell<Option<(EntityId, u64, usize)>>,
    pub branch_strip: tabs::Strip,
    pub branch_links: tabs::WindowRow,
    hidden: std::collections::HashMap<EntityId, Rope>,
    pub live: live::Index,
    pub(super) bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub resizing: Option<(Point<Pixels>, u16)>,
}

pub(super) fn ratio_at(position: f32, span: f32, down: bool) -> u16 {
    let min_size = if down { 155. } else { 235. };
    let limit = (min_size / span.max(1.)).clamp(0.15, 0.5);
    ((position / span.max(1.)).clamp(limit, 1. - limit) * 1000.).round() as u16
}

impl Pane {
    pub(crate) fn live_override(&self) -> Option<bool> {
        self.state
            .other
            .iter()
            .find(|v| v.path == self.state.selected)
            .and_then(|v| v.live_override)
    }

    pub(super) fn restore_find(&mut self, find: Option<reading::find::Find>) {
        if self.state.reading {
            self.reader_find = find.map(|f| {
                f.rebind(
                    self.mirror.entity_id(),
                    self.scroll.clone(),
                    self.selection_focus.clone(),
                )
            });
        }
    }
    pub(super) fn track_hidden(&mut self, id: EntityId, tabs: &[Tab], text: &Rope) {
        let Some(old) = self.hidden.get_mut(&id) else {
            return;
        };
        if ropes_are_instances(old, text) {
            return;
        }
        if let Some(t) = tabs.iter().find(|t| t.e.entity_id() == id)
            && let Some(view) = self.state.other.iter_mut().find(|v| v.path == t.n.path)
        {
            track_ranges(view, old, text);
            *old = text.clone();
        }
    }

    pub fn drag(&mut self, position: Point<Pixels>) {
        let Some((start, ratio)) = self.resizing else {
            return;
        };
        let b = self.bounds.get();
        let (delta, span) = if self.state.down {
            (position.y - start.y, b.size.height)
        } else {
            (position.x - start.x, b.size.width)
        };
        let span = f32::from(span);
        self.state.ratio = if delta == px(0.) || span <= 0. {
            ratio
        } else {
            ratio_at(
                span * f32::from(ratio) / 1000. + f32::from(delta),
                span,
                self.state.down,
            )
        };
    }
}

impl Tab {
    pub(super) fn capture(&self, editor: &Entity<EditorState>, cx: &App) -> View {
        let e = editor.read(cx);
        let scroll = e.requested_scroll_offset();
        let (scroll_anchor, block_scroll) = e.saved_viewport_anchor();
        View {
            live_override: self.live_override,
            table_anchor_right: if editor == &self.e {
                self.live.1.table_anchor.saved(e)
            } else {
                None
            },
            detached_reading: None,
            reading_folds: self.reading_scroll.saved_folds(),
            editor_folds: if editor == &self.e {
                self.live.saved_folds(e)
            } else {
                None
            },
            outline: None,
            window: None,
            detached: false,
            window_tab: None,
            window_order: None,
            reading: Some(self.reading),
            reading_anchor: self.reading_scroll.capture(e.text()),
            reading_y: f32::from(self.reading_scroll.offset().y).round() as i32,
            path: self.n.path.clone(),
            revision: self.n.rev.clone(),
            pinned: self.pinned,
            selections: e
                .selections()
                .into_iter()
                .map(|(r, b)| (r.start, r.end, b))
                .collect(),
            scroll_anchor,
            block_scroll,
            scroll: (
                f32::from(scroll.x).round() as i32,
                f32::from(scroll.y).round() as i32,
            ),
        }
    }
    // The main reading surface and the detached writer share text but not
    // positions. Preserve the former when a group becomes inactive.
    pub(super) fn capture_main(&self, cx: &App) -> View {
        let mut view = self.capture(&self.e, cx);
        if self.popout.is_some() {
            if let Some((saved, before)) = &self.main_position {
                let mut mapped = saved.clone();
                track_ranges(&mut mapped, before, self.e.read(cx).text());
                view.table_anchor_right = mapped.table_anchor_right;
                view.selections = mapped.selections;
                view.scroll = mapped.scroll;
                view.scroll_anchor = mapped.scroll_anchor;
                view.block_scroll = mapped.block_scroll;
                view.editor_folds = mapped.editor_folds;
            }
            view.reading = Some(true);
        }
        view
    }

    pub(super) fn restore_group_view(&mut self, view: View, cx: &mut Context<Desk>) {
        self.pinned = view.pinned;
        if self.popout.is_none() {
            let mode_changed = self.live_override != view.live_override;
            self.live_override = view.live_override;
            self.restore_view(&view, cx);
            if mode_changed {
                self.e.update(cx, |_, cx| cx.notify());
            }
        } else if view.revision == self.n.rev {
            // A group change must never reset a detached writer's cursor.
            let text = self.e.read(cx).text().clone();
            self.reading_scroll.restore(&view, &text);
            self.main_position = Some((view, text));
        }
    }

    pub(super) fn restore_view(&mut self, view: &View, cx: &mut Context<Desk>) {
        self.reading = view.reading.unwrap_or(self.reading);
        if view.revision == self.n.rev {
            self.restore_position(view, cx);
        }
    }
    // Navigation can refer to an unsaved buffer. Validate the displayed
    // revision independently of the last successful save.
    pub(super) fn restore_visit(&mut self, view: &View, v: &Vault, cx: &mut Context<Desk>) -> bool {
        if self.n.path != view.path
            || v.buffer_revision(&self.n, &self.e.read(cx).value())
                .ok()
                .as_ref()
                != Some(&view.revision)
        {
            return false;
        }
        self.reading = view.reading.unwrap_or(self.reading);
        self.restore_position(view, cx);
        true
    }
    fn restore_position(&mut self, view: &View, cx: &mut Context<Desk>) {
        self.reading_scroll.restore(view, self.e.read(cx).text());
        self.live.queue_folds(view, self.e.read(cx));
        restore_editor(&self.e, view, cx);
    }
}
// Both endpoints may be visible while an entire callout between them is folded.
pub(super) fn reveal_selection(
    editor: &mut EditorState,
    range: &std::ops::Range<usize>,
    cx: &mut Context<EditorState>,
) {
    reveal_selections(editor, std::iter::once(range), cx);
}

pub(super) fn reveal_selections<'a>(
    editor: &mut EditorState,
    ranges: impl Iterator<Item = &'a std::ops::Range<usize>>,
    cx: &mut Context<EditorState>,
) {
    editor.unfold_selection_ranges(ranges, cx);
}
pub(super) fn restore_editor(e: &Entity<EditorState>, view: &View, cx: &mut App) {
    let text = e.read(cx).value();
    let ranges: Vec<_> = view
        .selections
        .iter()
        .filter(|(a, b, _)| text.is_char_boundary(*a) && text.is_char_boundary(*b))
        .map(|&(a, b, r)| (a..b, r))
        .collect();
    e.update(cx, |e, cx| {
        for (range, _) in &ranges {
            reveal_selection(e, range, cx);
        }
        e.set_selections(ranges, cx);
        e.restore_saved_viewport(
            point(
                px(view.scroll.0.min(0) as f32),
                px(view.scroll.1.min(0) as f32),
            ),
            view.scroll_anchor,
            view.block_scroll,
            cx,
        )
    });
}

impl Desk {
    pub(super) fn capture_split(&self, cx: &App) -> Option<Split> {
        let pane = self.split.as_ref()?;
        let mut state = self.capture_pane(pane, cx)?;
        state.file_slots = self.group_file_slots(true);
        state
            .shared
            .retain(|v| state.file_slots.iter().any(|(path, _)| path == v.path()));
        state.selected_file = self.other_file_path().map(str::to_owned);
        Some(state)
    }
    pub(super) fn capture_pane(&self, pane: &Pane, cx: &App) -> Option<Split> {
        let mut state = pane.state.clone();
        state.empty_slots.retain_notes(state.other.len());
        if state.other.is_empty() {
            state.selected.clear();
            state.reading = false;
            return Some(state);
        }
        // A save or a group switch can precede the editor notification.
        for view in &mut state.other {
            if let Some(t) = self.tabs.iter().find(|t| t.n.path == view.path)
                && let Some(old) = pane.hidden.get(&t.e.entity_id())
            {
                track_ranges(view, old, t.e.read(cx).text());
                view.revision.clone_from(&t.n.rev);
            }
        }
        let tab = self.tabs.iter().find(|t| t.n.path == state.selected)?;
        let view = state.other.iter_mut().find(|t| t.path == state.selected)?;
        *view = Self::capture_pane_note(tab, pane, view.pinned, cx);
        Some(state)
    }
    pub(super) fn capture_pane_note(tab: &Tab, pane: &Pane, pinned: bool, cx: &App) -> View {
        let y = f32::from(pane.scroll.offset().y).round() as i32;
        let mut view = tab.capture(&pane.mirror, cx);
        view.live_override = pane.live_override();
        view.table_anchor_right = pane.live.1.table_anchor.saved(pane.mirror.read(cx));
        view.editor_folds = pane.live.saved_folds(pane.mirror.read(cx));
        view.pinned = pinned;
        track_ranges(
            &mut view,
            pane.mirror.read(cx).text(),
            tab.e.read(cx).text(),
        );
        view.reading_folds = pane.scroll.saved_folds();
        view.reading_anchor = pane.scroll.capture(tab.e.read(cx).text());
        view.reading_y = y;
        view.reading = Some(pane.state.reading);
        view
    }

    pub(super) fn restore_split(
        &mut self,
        mut state: Split,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        state
            .current
            .retain(|p| self.tabs.iter().any(|t| &t.n.path == p));
        state
            .other
            .retain(|v| self.tabs.iter().any(|t| t.n.path == v.path));
        state.empty_slots.retain_notes(state.other.len());
        state
            .shared
            .retain(|v| state.file_slots.iter().any(|(path, _)| path == v.path()));
        if state.other.is_empty() && state.empty_tabs.is_empty() && state.file_slots.is_empty() {
            self.resume_peer_page();
        }
        if state.other.is_empty()
            && state.empty_tabs.is_empty()
            && state.file_slots.is_empty()
            && (self.row_web(&self.main_links[1]).is_some()
                || self.row_graph(&self.main_links[1]).is_some())
        {
            // Keep a valid fallback for a pane showing only a graph or web page.
            state.empty_tabs.push(true);
        }
        if state.other.is_empty() && state.empty_tabs.is_empty() && state.file_slots.is_empty() {
            if !self.grid.branches.is_empty() {
                self.promote_branch(state, w, cx);
            } else {
                self.main_links[1] = Default::default();
                self.order_tabs(state.current);
            }
            return;
        }
        if !state.current.is_empty()
            && self
                .tabs
                .get(self.active)
                .is_none_or(|active| !state.current.contains(&active.n.path))
        {
            return;
        }
        let mut next = self.make_pane(state, w, cx);
        if let Some(pane_file::Preview::Board(view)) = &mut next.file {
            self.canvas_cache
                .resume_preview(view, &self.main_links[1].group);
        }
        if let Some(old) = &mut self.split
            && old.state.selected == next.state.selected
            && old.state.second_active == next.state.second_active
        {
            next.restore_find(old.reader_find.take());
        }
        self.split = Some(next);
        self.reload_other_page(cx);
    }
    pub(super) fn make_pane(
        &self,
        mut state: Split,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Pane {
        for v in &mut state.other {
            v.reading.get_or_insert(state.reading);
        }
        let view = state
            .other
            .iter()
            .find(|v| v.path == state.selected)
            .or_else(|| state.other.first());
        let source = view.and_then(|v| {
            self.tabs
                .iter()
                .find(|t| t.n.path == v.path)
                .map(|t| (v, t))
        });
        let text = if let Some((view, tab)) = source {
            state.selected = view.path.clone();
            state.reading = view.reading.unwrap_or(state.reading);
            tab.e.read(cx).value().to_string()
        } else {
            state.selected.clear();
            state.reading = false;
            String::new()
        };
        // Only the canonical tab owns undo history, drafts and writes. The inactive
        // editor is read-only and carries its own selection and scroll position.
        let mirror = cx.new(|cx| {
            settings::EditorDisplay::from(&self.workspace)
                .build(w, cx)
                .replaceable(false)
                .default_value(text)
        });
        let enabled = view
            .and_then(|v| v.live_override)
            .unwrap_or(self.workspace.live);
        let live = live::attach(&mirror, enabled, cx);
        let scroll = reading::Viewport::default();
        if let Some((view, tab)) = source
            && view.revision == tab.n.rev
        {
            live.queue_folds(view, mirror.read(cx));
            restore_editor(&mirror, view, cx);
            scroll.restore(view, tab.e.read(cx).text());
        }
        if state.empty_tabs.contains(&true)
            || state
                .selected_file
                .as_ref()
                .is_some_and(|path| !state.file_slots.iter().any(|(p, _)| p == path))
        {
            state.selected_file = None;
        }
        if state.other.is_empty()
            && state.selected_file.is_none()
            && !state.empty_tabs.contains(&true)
        {
            if let Some((path, _)) = state.file_slots.first() {
                state.selected_file = Some(path.clone());
            } else if let Some(first) = state.empty_tabs.first_mut() {
                *first = true;
            }
        }
        let file = state
            .selected_file
            .as_deref()
            .map(|path| self.preview_file(path, state.shared_view(path), cx));
        let hidden = state
            .other
            .iter()
            .filter(|v| v.path != state.selected)
            .filter_map(|v| {
                self.tabs
                    .iter()
                    .find(|t| t.n.path == v.path && t.n.rev == v.revision)
            })
            .map(|t| (t.e.entity_id(), t.e.read(cx).text().clone()))
            .collect();
        Pane {
            pane_width: Default::default(),
            branch_strip: Default::default(),
            branch_links: Default::default(),
            hidden,
            file,
            page: vec![],
            selection: Default::default(),
            selection_focus: cx.focus_handle(),
            reader_find: None,
            embeds: Default::default(),
            scroll,
            state,
            mirror,
            last_reference: Default::default(),
            live,
            bounds: Default::default(),
            resizing: None,
        }
    }
    pub(super) fn split_group(&mut self, down: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.web.active {
            if let Err(message) = self.split_page_tab(i, down, w, cx) {
                self.status = message.into();
                cx.notify();
            }
            return;
        }
        if !self.guard_file_edit(cx) {
            return;
        }
        if let Some(graph) = &self.graph {
            self.split_graph_tab(graph.query.entity_id(), down, w, cx);
            return;
        }
        if let Some(path) = self.active_file_path()
            && self.files_out.contains_key(&path)
        {
            if let Err(message) = self.quick_file_split(&path, down, w, cx) {
                self.status = message;
                cx.notify();
            }
            return;
        }
        if self.split.is_some() {
            self.add_branch(down, w, cx);
            return;
        }
        if let Some(path) = self.active_file_path()
            && !self.shared_file(&path)
            && let Some(view) = vault::FileView::get(self, &path)
        {
            self.file_slots = self.group_file_slots(false);
            let state = Split {
                shared: vec![view],
                file_slots: vec![(path.clone(), 0)],
                selected_file: Some(path),
                empty_tabs: vec![],
                empty_slots: Default::default(),
                stacked: false,
                reading: false,
                down,
                ratio: 500,
                second_active: false,
                current: self.tabs.iter().map(|t| t.n.path.clone()).collect(),
                other: vec![],
                selected: String::new(),
                back: vec![],
                ahead: vec![],
            };
            self.restore_split(state, w, cx);
            self.focus_document(w, cx);
            return;
        }
        let duplicate = self
            .selected_link(false)
            .and_then(|_| self.duplicate_main_link(cx));
        self.split_distinct(down, w, cx);
        if let Some(link) = duplicate
            && self
                .split
                .as_ref()
                .is_some_and(|p| p.state.empty_tabs.first() == Some(&true))
        {
            self.main_links[1].links.insert(0, link);
        }
    }
    pub(super) fn split_distinct(&mut self, down: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.split {
            p.state.down = down;
            return;
        }
        let active_file = self
            .file_items()
            .into_iter()
            .find(|(_, a)| *a)
            .map(|(p, _)| p.to_owned());
        let next = active_file.as_ref().and_then(|path| {
            self.group_file_slots(false)
                .into_iter()
                .find(|(p, _)| p != path)
                .map(|(p, _)| p)
        });
        let blank = self.graph.is_some()
            || self.web.active.is_some()
            || self.empty_index().is_some()
            || active_file.is_some();
        let t = self.tabs.get(self.active).filter(|_| !blank);
        if !blank && t.is_none() {
            return;
        }
        let state = Split {
            shared: vec![],
            file_slots: next.iter().map(|p| (p.clone(), 0)).collect(),
            empty_tabs: if blank && next.is_none() {
                vec![true]
            } else {
                vec![]
            },
            selected_file: next.clone(),
            empty_slots: Default::default(),
            stacked: false,
            reading: !blank && self.preview(),
            ratio: 500,
            down,
            second_active: false,
            current: self.tabs.iter().map(|t| t.n.path.clone()).collect(),
            other: t.map(|t| t.capture_main(cx)).into_iter().collect(),
            selected: t.map(|t| t.n.path.clone()).unwrap_or_default(),
            back: vec![],
            ahead: vec![],
        };
        if let Some(path) = &next {
            self.move_file_state(path, false);
        }
        self.file_slots.retain(|(p, _)| Some(p) != next.as_ref());
        self.restore_split(state, w, cx);
        self.focus_document(w, cx);
    }
    pub(super) fn sync_mirror(&self, w: &mut Window, cx: &mut Context<Self>) {
        for p in self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
        {
            self.sync_one(p, w, cx);
        }
    }
    fn sync_one(&self, p: &Pane, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.iter().find(|t| t.n.path == p.state.selected) else {
            return;
        };
        // Never publish an uncommitted IME candidate into another pane.
        if t.e.read(cx).is_composing() || p.mirror.read(cx).is_composing() {
            return;
        }
        if t.e.read(cx).text() != p.mirror.read(cx).text() {
            let text = t.e.read(cx).value();
            let old = p.mirror.read(cx).value();
            p.mirror
                .update(cx, |e, cx| reload::replace(e, &old, &text, w, cx));
        }
    }
    pub(super) fn group_input_pending(&self, cx: &App) -> bool {
        self.main_base_edit()
            || self
                .reader_find
                .as_ref()
                .is_some_and(|find| find.composing(cx))
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || self
                .split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, p)| p))
                .any(|p| {
                    p.mirror.read(cx).is_composing()
                        || p.reader_find
                            .as_ref()
                            .is_some_and(|find| find.composing(cx))
                })
    }

    pub(super) fn switch_group(
        &mut self,
        path: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if self.split.is_none() || self.group_input_pending(cx) {
            return;
        }
        if self.split.as_ref().is_some_and(|p| {
            !p.state.current.is_empty()
                && path.as_ref().map_or(p.state.reading, |target| {
                    if *target == p.state.selected {
                        p.state.reading
                    } else {
                        p.state
                            .other
                            .iter()
                            .any(|v| v.path == *target && v.reading == Some(true))
                    }
                })
        }) && !self.sync(w, cx)
        {
            return;
        }
        self.sync_mirror(w, cx);
        let Some(mut state) = self.capture_split(cx) else {
            return;
        };
        let resume_empty = path.is_none();
        let target = path.unwrap_or_else(|| state.selected.clone());
        if !(resume_empty
            && state.other.is_empty()
            && (state.empty_tabs.contains(&true) || !state.file_slots.is_empty()))
            && !state.other.iter().any(|v| v.path == target)
        {
            return;
        }
        let same_target = !target.is_empty() && target == state.selected;
        let views = self
            .group_tabs()
            .into_iter()
            .map(|t| t.capture_main(cx))
            .collect();
        state.selected = self
            .tabs
            .get(self.active)
            .filter(|t| state.current.contains(&t.n.path))
            .map(|t| t.n.path.clone())
            .unwrap_or_default();
        state.current = state.other.iter().map(|v| v.path.clone()).collect();
        for v in std::mem::replace(&mut state.other, views) {
            if let Some(t) = self.tabs.iter_mut().find(|t| t.n.path == v.path) {
                t.restore_group_view(v, cx);
            }
        }
        let previous_files = self.group_file_slots(false);
        state.selected_file = self
            .file_items()
            .into_iter()
            .find(|(path, active)| *active && previous_files.iter().any(|(p, _)| p == path))
            .map(|(path, _)| path.to_owned());
        self.file_slots = std::mem::replace(&mut state.file_slots, previous_files);
        state.second_active = !state.second_active;
        std::mem::swap(&mut self.stacked, &mut state.stacked);
        std::mem::swap(&mut self.back, &mut state.back);
        std::mem::swap(&mut self.ahead, &mut state.ahead);
        let outgoing_web = self.current_web_key();
        // Keep a valid fallback for the non-persistent web view in a web-only pane.
        if outgoing_web.is_some() && state.other.is_empty() && state.file_slots.is_empty() {
            if let Some(first) = self.empty_tabs.first_mut() {
                *first = true
            } else {
                self.empty_tabs.push(true);
            }
        }
        // The graph is leaving the foreground. An outgoing pane with no
        // notes still needs a selected local view for rendering and restore.
        if state.other.is_empty()
            && state.selected_file.is_none()
            && !self.empty_tabs.contains(&true)
        {
            if let Some(first) = self.empty_tabs.first_mut() {
                *first = true;
            } else if let Some((path, _)) = state.file_slots.first() {
                state.selected_file = Some(path.clone());
            } else if self.graph.is_some() {
                self.empty_tabs.push(true);
            }
        }
        self.poll_graph(cx);
        let outgoing_graph = self.park_group_graph();
        let previous = self.split.take().unwrap();
        let outgoing_find = self.reader_find.take().filter(|f| {
            self.tabs
                .get(self.active)
                .is_some_and(|t| t.e.entity_id() == f.owner && t.n.path == state.selected)
        });
        self.main_links.swap(0, 1);
        self.main_links[0].web = None;
        self.main_links[1].web = outgoing_web;
        self.main_links[0].graph = None;
        self.main_links[1].graph = outgoing_graph;
        std::mem::swap(&mut self.empty_tabs, &mut state.empty_tabs);
        std::mem::swap(&mut self.empty_slots, &mut state.empty_slots);
        let blank = self.empty_index().filter(|_| resume_empty);
        self.empty_tabs.fill(false);
        let active_page = std::mem::take(&mut self.page);
        state.reading = !state.selected.is_empty() && self.preview();
        if !target.is_empty() {
            self.open(target, w, cx);
        } else {
            self.leave_board();
            self.leave_base();
        }
        // The outgoing viewer has committed its zoom, scroll and page to the tab.
        for incoming in &mut state.shared {
            if let Some(previous) = vault::FileView::get(self, incoming.path()) {
                std::mem::replace(incoming, previous).put(
                    &mut self.boards,
                    &mut self.bases,
                    &mut self.pdf.tabs,
                );
            }
        }
        self.restore_split(state, w, cx);
        if let Some(i) = blank {
            self.show_empty(Some(i), w, cx);
        }
        if same_target {
            reading::retain_folds(&previous.page, &mut self.page);
            self.tabs[self.active]
                .reading_scroll
                .remember_folds(&self.page);
            if let Some(t) = self
                .tabs
                .get(self.active)
                .filter(|t| t.reading && t.n.path == previous.state.selected)
            {
                self.reader_find = previous.reader_find.map(|f| {
                    f.rebind(
                        t.e.entity_id(),
                        t.reading_scroll.clone(),
                        self.view_focus.clone(),
                    )
                });
            }
        }
        if let Some(p) = &mut self.split {
            p.restore_find(outgoing_find);
            reading::retain_folds(&active_page, &mut p.page);
            p.scroll.remember_folds(&p.page);
            if same_target
                && let Some(t) = self.tabs.get(self.active)
                && t.n.path == p.state.selected
                && t.n.path == previous.state.selected
            {
                t.live.exchange_folds(&previous.live, &p.live, &t.e, cx);
            }
        }
    }
    // Collapse only when the group has lost its last tab of any supported kind.
    pub(super) fn settle_groups(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.split else { return };
        if p.state.other.is_empty()
            && self.row_graph(&self.main_links[1]).is_none()
            && self.peer_web().is_none()
            && !p.state.empty_tabs.contains(&true)
            && self.other_file_path().is_none()
            && let Some(state) = self.capture_split(cx)
        {
            self.split = None;
            self.restore_split(state, w, cx);
        }
        if self
            .split
            .as_ref()
            .is_some_and(|p| p.state.current.is_empty())
            && self.graph.is_none()
            && !self.special_view()
        {
            if !self.empty_tabs.is_empty() {
                self.show_empty(Some(0), w, cx);
            } else if let Some((path, _)) = self.group_file_slots(false).first() {
                self.action(Cmd::Open(path.clone()), w, cx);
            } else if let Some(&page) = self.group_pages(&self.main_links[0]).first() {
                self.select_web(page, w, cx);
            } else if self.switch_to_graph(w, cx) {
                cx.notify();
            } else {
                let survivor = self.other_file_path().map(str::to_owned);
                let web = self.peer_web();
                self.switch_group(None, w, cx);
                if let Some(i) = web {
                    if self.peer_web() != web {
                        self.select_web(i, w, cx);
                    }
                } else if let Some(path) = survivor {
                    self.action(Cmd::Open(path), w, cx);
                }
            }
        }
        cx.notify();
    }
    pub(super) fn after_file_close(
        &mut self,
        visual: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if visual.is_some_and(|pos| self.select_neighbor(pos, w, cx)) {
            return true;
        }
        if self.split.is_none() {
            return false;
        }
        if let Some(path) = self
            .tabs
            .get(self.active)
            .filter(|t| {
                self.split
                    .as_ref()
                    .is_some_and(|p| p.state.current.contains(&t.n.path))
            })
            .map(|t| t.n.path.clone())
        {
            self.open(path, w, cx);
        }
        self.settle_groups(w, cx);
        true
    }
    pub(super) fn close_group_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.embeds.bases.unfinished_input() {
            self.status = self
                .appearance
                .language
                .text(
                    "Завершите или отмените правку встроенной базы перед закрытием",
                    "Finish or cancel the embedded Base edit before closing",
                )
                .into();
            cx.notify();
            return;
        }
        let t = &self.tabs[self.active];
        let index = self
            .group_tabs()
            .iter()
            .position(|v| v.n.path == t.n.path)
            .unwrap_or(self.active);
        if self.split.is_none() {
            return self.close_active(w, cx);
        }
        let visual = self.remember_note(t.capture_main(cx), index, false);
        self.forget_note_rank(index);
        let p = self.split.as_mut().unwrap();
        let path = self.tabs[self.active].n.path.clone();
        p.state.current.retain(|s| s != &path);
        self.empty_slots.close_note(index);
        self.empty_slots.retain_notes(p.state.current.len());
        let keep = self.grid.contains(&path) || p.state.other.iter().any(|v| v.path == path);
        let next = p
            .state
            .current
            .get(index)
            .or_else(|| p.state.current.last())
            .cloned();
        if !keep {
            let tab = self.tabs.remove(self.active);
            self.retain_linked_source(tab, cx);
            self.active = self.active.min(self.tabs.len().saturating_sub(1));
        }
        if let Some(next) = next
            && let Some(i) = self.tabs.iter().position(|t| t.n.path == next)
        {
            self.active = i;
        }
        self.history = None;
        if !self.select_neighbor(visual, w, cx) {
            self.settle_groups(w, cx);
        }
    }
    pub(super) fn close_other_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.guard_group_bases(cx) || !self.sync(w, cx) {
            return;
        }
        self.sync_mirror(w, cx);
        let Some(mut state) = self.capture_split(cx) else {
            return;
        };
        if self.peer_web().is_some() || state.selected_file.is_some() {
            return;
        }
        let notes = state.other.len();
        let blank = state.empty_tabs.iter().position(|&a| a);
        let row = self.pane_row(notes, true);
        let key = if let Some(i) = blank {
            row.blank_start() + i
        } else if let Some(i) = state.other.iter().position(|v| v.path == state.selected) {
            i
        } else {
            return;
        };
        let Some(at) = row.order.iter().position(|k| *k == key) else {
            return;
        };
        row.select_peer_neighbor(&mut state, at);
        let rank = row.order[..at].iter().filter(|&&k| row.document(k)).count();
        for (_, position) in &mut state.file_slots {
            *position -= usize::from(*position > rank);
        }
        if let Some(i) = blank {
            self.remember_link_or_empty(true, i, cx);
            state.empty_slots.remove(i);
            state.empty_tabs.remove(i);
        } else {
            let removed = state.other.remove(key);
            state.empty_slots.close_note(key);
            let path = removed.path.clone();
            self.remember_note(removed, key, true);
            if !state.current.contains(&path)
                && !self.grid.contains(&path)
                && let Some(i) = self.tabs.iter().position(|t| t.n.path == path)
            {
                let tab = self.tabs.remove(i);
                self.retain_linked_source(tab, cx);
                self.active = (self.active - usize::from(i < self.active))
                    .min(self.tabs.len().saturating_sub(1));
            }
        }
        self.split = None;
        self.restore_split(state, w, cx);
        self.focus_document(w, cx);
    }
    pub(super) fn groups(&self, top: Div, area: Div, cx: &Context<Self>) -> Div {
        let active = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(top)
            .child(area);
        let Some(p) = self.split.as_ref() else {
            return active;
        };
        if let Some(slot) = self.maximized_slot() {
            return self.with_linked_slot(active, slot, cx);
        }
        let tabs = self.empty_strip(self.tab_strip(true, None, cx), true, cx);
        let tabs = self.graph_strip(tabs, self.is_stack(true), &self.main_links[1].group, cx);
        let blank = p.state.empty_tabs.contains(&true);
        let peer = self.peer_web();
        let graph = self.row_graph(&self.main_links[1]);
        let file = self.other_file_path().zip(p.file.as_ref());
        let other = div()
            .id("other-group")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .bg(rgba(self.labels.palette.strip))
                    .h(px(40.))
                    .px_1()
                    .items_center()
                    .flex_none()
                    .map(|d| self.stack_edge(d, 1, false, cx))
                    .child(tabs)
                    .map(|d| self.stack_edge(d, 1, true, cx))
                    .child(self.stack_button(&self.main_links[1].group, p.state.stacked, cx))
                    .child(self.tool(90997, Icon::Add, Cmd::NewOtherTab, cx))
                    .child(self.pane_tool(
                        PaneTarget::Secondary,
                        90996,
                        Icon::TabList,
                        Cmd::FindTabs,
                        cx,
                    ))
                    .when(
                        !self.workspace.header
                            && graph.is_none()
                            && peer.is_none()
                            && !blank
                            && file.is_none(),
                        |d| d.child(self.note_actions(PaneTarget::Secondary, p.state.reading, cx)),
                    )
                    .when(
                        graph.is_none()
                            && peer.is_none()
                            && !blank
                            && file.is_none()
                            && self
                                .tabs
                                .iter()
                                .any(|t| t.n.path == p.state.selected && t.popout.is_some()),
                        |d| d.child(self.btn(90999, "×".into(), Cmd::CloseOtherTab, cx)),
                    ),
            )
            .child(if let Some(g) = graph {
                self.stack_area(true, self.peer_graph_view(g, cx), cx)
            } else if let Some(i) = peer {
                self.stack_area(true, self.peer_web_view(i, PaneTarget::Secondary, cx), cx)
            } else if let Some((path, view)) = file {
                self.stack_area(true, self.inactive_file(path, view, cx), cx)
            } else if blank {
                self.stack_area(true, self.empty_view(PaneTarget::Secondary, cx), cx)
            } else {
                self.stack_area(true, self.inactive_note(p, PaneTarget::Secondary, cx), cx)
            });
        let other = div().flex().flex_1().min_w_0().min_h_0().child(other);
        let (active, other) = self.branch_views(active, other, cx);
        let divider = self.group_divider(0, p, cx);
        let bounds = p.bounds.clone();
        let group = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .when(p.state.down, |d| d.flex_col());
        let first = relative(p.state.ratio as f32 / 1000.);
        let second = relative(1. - p.state.ratio as f32 / 1000.);
        if p.state.second_active {
            group
                .child(other.flex_basis(first))
                .child(divider)
                .child(active.flex_basis(second))
        } else {
            group
                .child(active.flex_basis(first))
                .child(divider)
                .child(other.flex_basis(second))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::ratio_at;
    #[test]
    fn pane_ratio_is_bounded_in_both_orientations() {
        assert_eq!(ratio_at(605., 1000., false), 605);
        assert_eq!(ratio_at(-4., 1000., false), 235);
        assert_eq!(ratio_at(2000., 1000., true), 845);
        assert_eq!(ratio_at(0., 2000., true), 150);
        assert_eq!(ratio_at(400., 320., false), 500);
        assert_eq!(ratio_at(0., 0., true), 500);
    }
}
