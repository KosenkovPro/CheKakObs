use super::*;
use std::collections::BTreeSet;
use vault::OutlineState;
pub(crate) mod actions;
mod follow;
mod keyboard;
mod labels;
pub(crate) use keyboard::{direction, outline_direction};
pub(crate) use labels::heading_ranges;
mod history;
pub(crate) use history::Transition;
mod live;
pub(crate) mod mcp;
pub(crate) use self::live::Live;
pub(crate) use follow::reveal_row;

pub(super) fn drop_options(w: &Window) -> vault::SectionDrop {
    let m = w.modifiers();
    vault::SectionDrop {
        match_level: m.alt,
        update_local_links: m.shift,
    }
}

#[derive(Clone)]
pub(super) struct DragHeading {
    pub(super) buffer: bool,
    pub(crate) main: Option<Arc<()>>,
    pub(super) owner: EntityId,
    pub(super) revision: String,
    pub(super) title: String,
    pub(super) level: usize,
    pub(super) end: usize,
    pub(super) max_level: usize,
    pub(super) row: usize,
    pub(super) window: Option<(WindowId, Arc<()>, bool)>,
}
struct Session(AnyWindowHandle, WeakEntity<DragHeading>);
impl Global for Session {}

// A periodic save would invalidate the live outline token halfway through
// dragging. Continue checkpointing this editor until the drag ends.
pub(super) fn dragging_draft(cx: &App) -> Option<EntityId> {
    if !cx.has_active_drag() {
        return None;
    }
    let drag = cx.try_global::<Session>()?.1.upgrade()?;
    let heading = drag.read(cx);
    heading.buffer.then_some(heading.owner)
}
pub(super) fn dragging(owner: EntityId, w: &Window, cx: &App) -> bool {
    cx.try_global::<Session>().is_some_and(|s| {
        s.0.window_id() == w.window_handle().window_id()
            && s.1
                .upgrade()
                .is_some_and(|drag| drag.read(cx).owner == owner)
    })
}
impl DragHeading {
    pub(super) fn preview(&self, w: &Window, cx: &mut App) -> Entity<Self> {
        let preview = cx.new(|_| self.clone());
        cx.set_global(Session(w.window_handle(), preview.downgrade()));
        preview
    }
    pub(super) fn accepts_window(&self, dest: &Self, match_level: bool) -> bool {
        self.buffer == dest.buffer
            && self.owner == dest.owner
            && self.revision == dest.revision
            && !(self.row..self.end).contains(&dest.row)
            && (self.level == dest.level || (match_level && dest.level <= self.max_level))
            && matches!((&self.window,&dest.window),(Some((a,x,m)),Some((b,y,n))) if a==b && m==n && Arc::ptr_eq(x,y))
    }
    fn accepts(
        &self,
        owner: EntityId,
        revision: &str,
        row: usize,
        level: usize,
        match_level: bool,
    ) -> bool {
        self.window.is_none()
            && self.owner == owner
            && self.revision == revision
            && !(self.row..self.end).contains(&row)
            && (self.level == level || (match_level && level <= self.max_level))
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

pub(super) struct Restore {
    pub(super) revision: String,
    previous: Note,
    row: usize,
    pub(super) destination: usize,
    pub(super) redo: bool,
    pub(super) order: vault::SectionOrder,
}

#[derive(Default)]
pub(super) struct Tree {
    follow: follow::Follow,
    navigation: keyboard::Navigation,
    epoch: Arc<()>,
    pending: Option<(String, OutlineState)>,
    pub(super) input: Option<Entity<InputState>>,
    filter_text: String,
    pub(super) results: ScrollHandle,
    #[cfg(test)]
    pub(super) first_result: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    history: history::History,
    reveal: std::cell::Cell<Option<usize>>,
    pub(super) scroll: ScrollHandle,
    pub(super) motion: drag_scroll::Motion,
    current: Option<usize>,
    restore: Option<Restore>,
    revision: String,
    headings: Vec<vault::Heading>,
    pub(super) folded: BTreeSet<usize>,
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
            self.reset_navigation();
            self.filter_text = value.to_string();
            self.results = ScrollHandle::new();
        }
    }
    pub(super) fn bind_filter(
        &mut self,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Entity<InputState> {
        self.sync_filter(cx);
        self.input
            .get_or_insert_with(|| {
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(lang.text("Найти заголовок", "Find heading"))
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
        if self.following()
            && filter.is_none()
            && self.folded.is_empty()
            && self.history.dormant.is_empty()
            && self.page_start() == 0
            && scroll_y == 0
            && self.limit <= OutlineState::PAGE
        {
            return None;
        }
        // A layout references the disk revision. Project unsaved folds onto
        // that revision without replacing the visible editor outline.
        let mapped;
        let (folded, len) = if self.revision.is_empty() {
            let saved = vault::outline(&n.text);
            mapped = self
                .history
                .project(vault::outline_digest(&n.text), &self.folded, &saved)
                .map(|projection| projection.folds)
                .unwrap_or_else(|| self.mapped_folds(&saved));
            (&mapped, saved.len())
        } else {
            self.update(n);
            (&self.folded, self.headings.len())
        };
        let limit = self
            .limit
            .min(len.max(OutlineState::PAGE))
            .min(OutlineState::MAX_ROWS);
        Some(OutlineState {
            follow_paused: !self.following(),
            start: self.page_start(),
            filter,
            folded: folded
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
        self.install_snapshot(n, headings, vault::outline_digest(&n.text));
    }
    fn install_snapshot(
        &mut self,
        n: &Note,
        headings: Vec<vault::Heading>,
        digest: history::Digest,
    ) {
        self.epoch = Arc::new(());
        self.apply_snapshot(headings, digest);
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
            self.history.dormant.clear();
            self.folded = state.folded.into_iter().collect();
            self.restore_start(state.start, state.follow_paused);
            self.limit = state.limit.min(self.headings.len().max(OutlineState::PAGE));
            self.scroll
                .set_offset(point(px(0.), -px(state.scroll_y as f32)));
        }
        self.clamp_page();
        if self.restore.as_ref().is_some_and(|r| r.revision != n.rev) {
            self.restore = None
        }
        self.revision = n.rev.clone();
    }
    fn apply_snapshot(&mut self, headings: Vec<vault::Heading>, digest: history::Digest) {
        self.reset_navigation();
        self.current = None;
        if let Some(projected) = self.history.project(digest, &self.folded, &headings) {
            self.folded = projected.folds;
            self.history.dormant = projected.dormant;
            self.current = projected.destination;
        } else {
            self.history.dormant.clear();
            if !self.folded.is_empty() {
                self.retain_folds(&headings);
            }
        }
        self.history.current = Some(digest);
        self.headings = headings;
    }
    pub(super) fn install_buffer(
        &mut self,
        headings: Vec<vault::Heading>,
        digest: history::Digest,
    ) {
        self.epoch = Arc::new(());
        self.revision.clear();
        self.limit = self.limit.max(OutlineState::PAGE);
        self.apply_snapshot(headings, digest);
        self.reveal.set(self.current);
        self.clamp_page();
    }
    pub(crate) fn record_section(&mut self, step: Transition) {
        self.history.record(step);
    }
    fn remember_move(&mut self, previous: &Note, next: &Note, order: vault::SectionOrder) {
        self.update(previous);
        self.record_section(Transition::new(&previous.text, &next.text, vec![order]));
        self.update(next);
    }
    fn retain_folds(&mut self, next: &[vault::Heading]) {
        self.folded = self.mapped_folds(next);
    }
    fn mapped_folds(&self, next: &[vault::Heading]) -> BTreeSet<usize> {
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
            return self.folded.clone();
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
        self.folded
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
            .collect()
    }
    pub(super) fn extend_drag(&mut self, owner: EntityId, w: &Window, cx: &App) {
        if self.headings.len() > self.limit + self.page_start()
            && cx.has_active_drag()
            && dragging(owner, w, cx)
            && self.scroll.max_offset().y > px(0.)
            && self.scroll.max_offset().y + self.scroll.offset().y < px(120.)
            && self
                .visible("")
                .nth(self.limit + self.page_start())
                .is_some()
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
    pub(super) fn at_row(&self, row: usize) -> Option<usize> {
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
    pub(super) fn parent(&self, i: usize) -> bool {
        self.headings
            .get(i + 1)
            .is_some_and(|h| h.depth > self.headings[i].depth)
    }
    pub(super) fn visible<'a>(
        &'a self,
        query: &'a str,
    ) -> impl Iterator<Item = (usize, &'a vault::Heading)> {
        self.visible_from(query, 0)
    }
    pub(super) fn visible_from<'a>(
        &'a self,
        query: &'a str,
        start: usize,
    ) -> impl Iterator<Item = (usize, &'a vault::Heading)> {
        let query = vault::heading_key(query);
        let direct = if self.folded.is_empty() && query.is_empty() {
            start
        } else {
            0
        };
        let mut hidden_until = 0;
        self.headings
            .iter()
            .enumerate()
            .skip(direct)
            .filter(move |(i, h)| {
                if !query.is_empty() {
                    return vault::heading_key(&h.title).contains(&query);
                }
                if h.row < hidden_until {
                    return false;
                }
                if self.folded.contains(i) {
                    hidden_until = h.end
                }
                true
            })
            .skip(start - direct)
    }
    pub(super) fn first_on_page<'a>(&'a self, query: &'a str) -> Option<&'a vault::Heading> {
        if let Some(i) = self.choice() {
            return self.headings.get(i);
        }
        self.visible_from(query, self.display_start(query))
            .next()
            .map(|(_, h)| h)
    }
    fn subtree_end(&self, index: usize) -> usize {
        let end = self.headings[index].end;
        self.headings.partition_point(|h| h.row < end)
    }

    fn set_subtree(&mut self, index: usize, folded: bool) {
        if !self.parent(index) {
            return;
        }
        let end = self.subtree_end(index);
        self.reset_navigation();
        // Clear latent folds on expansion too, so undoing a section move
        // cannot silently restore a collapsed branch inside the chosen tree.
        if !folded {
            self.history.dormant.retain(|i| *i < index || *i >= end);
        }
        for i in index..end {
            if !folded {
                self.folded.remove(&i);
            } else if self.parent(i) {
                self.folded.insert(i);
            }
        }
        self.clamp_page();
    }

    pub(crate) fn toggle_branch(&mut self, index: usize, recursive: bool) {
        if recursive {
            self.set_subtree(index, !self.folded.contains(&index));
        } else {
            self.toggle(Some(index));
        }
    }

    pub(super) fn toggle(&mut self, index: Option<usize>) {
        self.reset_navigation();
        if index.is_none() {
            self.history.dormant.clear();
        }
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
        self.clamp_page();
    }
}

pub(super) fn reading_heading_row(
    scroll: &reading::Viewport,
    rows: &[vault::ReadingLine],
) -> Option<usize> {
    let (mut index, dy) = scroll.logical_scroll_top();
    if scroll
        .bounds_for_item(index)
        .is_some_and(|b| dy + b.size.height <= px(0.5))
    {
        index += 1;
    }
    rows.get(..=index.min(rows.len().saturating_sub(1)))?
        .iter()
        .rev()
        .find(|line| line.depth == 0)
        .map(|line| line.source_row as usize)
}

impl Desk {
    pub(super) fn poll_heading(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.outline
            || !self.inspector_shows(RightTab::Outline)
            || !self.sidebar_visible()
        {
            return;
        }
        if let Some(link) = self.selected_link(false) {
            let Some(editor) = link.editor() else {
                return;
            };
            let id = link.source;
            let row = editor.read(cx).cursor_position().line as usize;
            if let Some(t) = self
                .panel_note_mut(RightTab::Outline)
                .filter(|t| t.e.entity_id() == id)
            {
                let current = t.outline.at_row(row);
                if current != t.outline.current {
                    t.outline.current = current;
                    cx.notify();
                }
            }
            return;
        }
        if self.panel_index(RightTab::Outline) != Some(self.active) {
            return;
        }
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        let row = if t.reading || t.popout.is_some() {
            reading_heading_row(&t.reading_scroll, &self.page)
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
        options: vault::SectionDrop,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(i) = self.panel_index(RightTab::Outline) else {
            return false;
        };
        let t = &self.tabs[i];
        let valid = t.e.entity_id() == owner
            && source
                .main
                .as_ref()
                .is_some_and(|token| self.outline_valid(owner, token, cx))
            && self.linked_editor(owner).is_none()
            && t.conflict.is_none()
            && self
                .outline_input()
                .is_some_and(|q| q.read(cx).value().trim().is_empty())
            && (source.buffer == (t.outline.revision != t.n.rev))
            && t.outline
                .headings
                .iter()
                .find(|h| h.row == row)
                .is_some_and(|h| {
                    source.accepts(owner, &t.n.rev, row, h.level, options.match_level)
                })
            && source.buffer == (t.e.read(cx).value().as_ref() != t.n.text)
            && !self.v.changed(&t.n.path, &source.revision);
        if !valid {
            self.status = "Перенос отменён · проверьте заметку и уровень заголовка".into();
            cx.notify();
            return false;
        }
        if source.buffer {
            if self.preview()
                || t.popout.is_some()
                || self.selected_link(false).is_some()
                || !self
                    .visible_note()
                    .is_some_and(|tab| tab.e.entity_id() == owner)
            {
                self.status = "Откройте исходную заметку в редакторе".into();
                cx.notify();
                return false;
            }
            return match self.move_draft_section(source, row, options, w, cx) {
                Ok(_) => true,
                Err(message) => {
                    self.status = message;
                    cx.notify();
                    false
                }
            };
        }
        if self.focus_sidebar_note(RightTab::Outline, owner, w, cx) {
            self.drop_heading(&source.revision, source.row, row, options, w, cx)
        } else {
            false
        }
    }
    pub(super) fn record_section_change(
        &mut self,
        id: EntityId,
        change: Transition,
        window: AnyWindowHandle,
    ) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.e.entity_id() == id) {
            t.outline.record_section(change.clone());
        }
        self.record_window_section(window, id, change);
    }

    // Called after the originating panel has revalidated its live token,
    // filter, active tab and window against the drag snapshot.
    pub(super) fn move_draft_section(
        &mut self,
        source: &DragHeading,
        onto: usize,
        options: vault::SectionDrop,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<vault::SectionOrder> {
        if self.mcp_dialog_open() || self.jump_busy(cx) || !self.workspace.outline {
            return Err("Дождитесь завершения текущей операции".into());
        }
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == source.owner)
            .ok_or("Вкладка закрыта")?;
        let editor = tab.e.clone();
        let state = editor.read(cx);
        if tab.opening
            || tab.conflict.is_some()
            || tab.picture_paste.pending()
            || state.is_composing()
            || !state.is_editable()
            || tab.n.rev != source.revision
            || state.value().as_ref() == tab.n.text
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return Err("Заметка изменилась. Повторите перенос".into());
        }
        let text = state.value();
        let vault::SectionReorder {
            order,
            edit,
            headings,
            ..
        } = self
            .v
            .plan_outline_drop(&tab.n.path, &text, source.row, onto, options)?;
        if text.get(edit.range.clone()) == Some(edit.text.as_str()) {
            return Err("Порядок разделов не изменился".into());
        }
        let at = edit.selections[0].0.clone();
        editor.update(cx, |field, cx| -> vault::Result<()> {
            if field.is_composing()
                || field.value() != text
                || !field.replace_exact_selection_edit(
                    edit.range,
                    edit.text,
                    edit.selections,
                    w,
                    cx,
                )
            {
                return Err("Редактор отклонил перенос раздела".into());
            }
            groups::reveal_selection(field, &at, cx);
            field.focus(w, cx);
            Ok(())
        })?;
        let next = editor.read(cx).value();
        let change = Transition::new(&text, &next, vec![order]);
        self.record_section_change(source.owner, change, w.window_handle());
        if source.main.is_some()
            && let Some(t) = self.tabs.iter_mut().find(|t| t.e == editor)
        {
            t.outline.clear_restore();
            t.outline
                .install_buffer(headings, vault::outline_digest(&next));
        }
        self.preview_draft(&editor, cx);
        if self.checkpoint(cx) {
            self.status = crate::hotkeys::display_chord(self.appearance.language.text(
                "Раздел перемещён в редакторе · Ctrl+Z для отмены",
                "Section moved in editor · Ctrl+Z to undo",
            ));
        }
        cx.notify();
        Ok(order)
    }

    pub(super) fn drop_heading(
        &mut self,
        revision: &str,
        from: usize,
        onto: usize,
        options: vault::SectionDrop,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if from == onto || !self.workspace.outline {
            return false;
        }
        let Some(id) = self.tabs.get(self.active).map(|t| t.e.entity_id()) else {
            return false;
        };
        let result = match self.move_section_for(id, revision, (from, onto), options, w, cx) {
            Ok(step) => {
                let row = step.destination;
                let t = &mut self.tabs[self.active];
                if t.reading || t.popout.is_some() {
                    t.outline.restore = Some(step);
                }
                self.status = crate::hotkeys::display_chord(self.appearance.language.text(
                    "Раздел перемещён · Ctrl+Z для отмены",
                    "Section moved · Ctrl+Z to undo",
                ));
                self.jump_outline(row as u32, w, cx);
                true
            }
            Err(error) => {
                self.status = error;
                false
            }
        };
        cx.notify();
        result
    }

    fn section_tab(
        &mut self,
        id: EntityId,
        revision: &str,
        cx: &mut Context<Self>,
    ) -> vault::Result<usize> {
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
        {
            return Err("Завершите текущую операцию с заметкой".into());
        }
        if !self.finish_periodic(cx) {
            return Err(self.status.clone());
        }
        let index = self
            .tabs
            .iter()
            .position(|t| t.e.entity_id() == id)
            .ok_or("Вкладка закрыта")?;
        let t = &self.tabs[index];
        let editor = t.e.read(cx);
        if t.n.rev != revision
            || t.conflict.is_some()
            || t.opening
            || editor.is_composing()
            || !editor.is_editable()
            || editor.value().as_ref() != t.n.text
        {
            return Err("Заметка изменилась или недоступна для редактирования".into());
        }
        Ok(index)
    }

    pub(super) fn move_section_for(
        &mut self,
        id: EntityId,
        revision: &str,
        (from, onto): (usize, usize),
        options: vault::SectionDrop,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<Restore> {
        if !self.workspace.outline {
            return Err("Структура отключена".into());
        }
        let index = self.section_tab(id, revision, cx)?;
        let t = &self.tabs[index];
        let (next, row, order) = self.in_note_window(t, w, cx, |w, cx| {
            let change = self
                .v
                .drop_section(&t.n.path, revision, from, onto, options)?;
            let next = change.note;
            let range = change.range;
            t.e.update(cx, |e, cx| {
                // Keep a section move separate from the user's previous typing.
                let replacement = next.text[change.inserted].to_owned();
                if !e.replace_exact_edit(range, replacement, w, cx)
                    || e.value().as_ref() != next.text
                {
                    e.set_value(next.text.clone(), w, cx);
                }
            });
            Ok((next, change.row, change.order))
        })?;
        let t = &mut self.tabs[index];
        let previous = std::mem::replace(&mut t.n, next);
        t.outline.clear_restore();
        t.outline.remember_move(&previous, &t.n, order);
        let window = t.popout;
        let step = Restore {
            revision: t.n.rev.clone(),
            previous,
            row: from,
            destination: row,
            redo: false,
            order,
        };
        if let Some(h) = window {
            let change = Transition::new(&step.previous.text, &t.n.text, vec![order]);
            self.record_window_section(h, id, change);
        }
        self.after_saved_edit(index, cx);
        Ok(step)
    }

    pub(super) fn after_saved_edit(&mut self, index: usize, cx: &mut Context<Self>) {
        let t = &mut self.tabs[index];
        self.task_trail.invalidate_note(t.e.entity_id(), &t.n.path);
        t.counts = None;
        if let Some(message) = t.retire_after_edit(&self.v) {
            self.status = format!("{} · {message}", t.n.path);
        }
        if let Some(tags) = &mut self.tags {
            tags.update_note(&t.n);
        }
        let path = t.n.path.clone();
        self.after_notes_changed([path].into(), cx);
        self.poll_live_notes(false, cx);
        self.poll_window_readers(cx);
        cx.notify();
    }

    pub(super) fn replay_section_for(
        &mut self,
        id: EntityId,
        r: &mut Restore,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let index = self.section_tab(id, &r.revision, cx)?;
        let t = &self.tabs[index];
        if t.n.path != r.previous.path {
            return Err("Путь заметки изменился".into());
        }
        let rev = self.in_note_window(t, w, cx, |w, cx| {
            let rev = self.v.save(&t.n.path, &r.revision, &r.previous.text)?;
            t.e.update(cx, |e, cx| {
                reload::replace(e, &t.n.text, &r.previous.text, w, cx)
            });
            Ok(rev)
        })?;
        let t = &mut self.tabs[index];
        std::mem::swap(&mut r.previous, &mut t.n);
        t.n.rev = rev.clone();
        r.revision = rev;
        r.redo = !r.redo;
        std::mem::swap(&mut r.row, &mut r.destination);
        r.order = r.order.inverse();
        t.outline.update(&t.n);
        self.after_saved_edit(index, cx);
        Ok(())
    }

    pub(super) fn restore_section(
        &mut self,
        redo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(t) = self.tabs.get_mut(self.active) else {
            return false;
        };
        if (!t.reading && t.popout.is_none())
            || !t.outline.restore.as_ref().is_some_and(|r| r.redo == redo)
        {
            return false;
        }
        let id = t.e.entity_id();
        let mut step = t.outline.restore.take().unwrap();
        let result = self.replay_section_for(id, &mut step, w, cx);
        let row = step.destination;
        let t = &mut self.tabs[self.active];
        if t.n.rev == step.revision {
            t.outline.restore = Some(step);
        }
        match result {
            Ok(()) => {
                self.status = if redo {
                    "Перенос повторён"
                } else {
                    "Перенос отменён"
                }
                .into();
                self.jump_outline(row as u32, w, cx);
            }
            Err(e) => self.status = e,
        }
        cx.notify();
        true
    }
    pub(super) fn reveal_reading_row(rows: &mut [vault::ReadingLine], i: usize) {
        for ancestor in &mut rows[..i] {
            if ancestor.layout.fold_end.is_some_and(|end| i < end) {
                ancestor.layout.folded = false;
            }
        }
        let mut parent = rows[i].parent_callout;
        while let Some(p) = parent {
            if let Some(fold) = rows[p].callout.as_mut().and_then(|c| c.fold.as_mut()) {
                *fold = false
            }
            parent = rows[p].parent_callout;
        }
    }
    pub(super) fn jump_in_mode(&mut self, row: u32, w: &mut Window, cx: &mut Context<Self>) {
        if self.preview()
            && let Some(t) = self.tabs.get(self.active)
            && let Some(i) = self.page.iter().position(|line| {
                line.depth == 0
                    && (line.covers_row(row)
                        || line
                            .code
                            .as_ref()
                            .and_then(|code| code.header.as_ref())
                            .is_some_and(|h| h.source_row == row))
            })
        {
            Self::reveal_reading_row(&mut self.page, i);
            self.tabs[self.active]
                .reading_scroll
                .remember_folds(&self.page);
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
        self.close_tags();
        self.drafts = None;
        self.trash = None;
        self.close_primary_history();
        self.right = true;
        // A keyboard command can arrive before GPUI draws the newly opened tab.
        let lang = self.appearance.language;
        let input = if let Some(t) = self.panel_note_mut(RightTab::Outline) {
            if t.outline.pending.is_some() {
                t.outline.update(&t.n);
            }
            let input = t.outline.bind_filter(lang, w, cx);
            input.update(cx, |q, cx| q.focus(w, cx));
            input
        } else {
            cx.new(|cx| InputState::new(w, cx))
        };
        self.outline_panel = Some(input);
        self.sync_outline(w, cx);
    }
    fn go_heading(
        &mut self,
        owner: EntityId,
        row: usize,
        token: &Arc<()>,
        duplicate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outline_valid(owner, token, cx) || self.jump_busy(cx) {
            return;
        }
        let Some(t) = self
            .panel_note(RightTab::Outline)
            .filter(|t| t.outline.headings.iter().any(|h| h.row == row))
        else {
            return;
        };
        t.outline.clear_choice();
        let dirty = t.outline.revision != t.n.rev;
        let text = self.sidebar.outline.as_ref().unwrap().text.clone();
        let at = text.line_to_byte_idx(row, ropey::LineType::LF);
        if duplicate {
            return self.duplicate_range(owner, text, at..at, w, cx);
        }
        if self.linked_editor(owner).is_some() {
            self.reveal_link_range(owner, at..at, w, cx);
            return;
        }
        let local = self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.e.entity_id() == owner && self.at_note(&t.n.path));
        if !self.focus_sidebar_note(RightTab::Outline, owner, w, cx) {
            return;
        }
        let t = &self.tabs[self.active];
        if t.e.entity_id() != owner
            || !ropey::extra::esoterica::ropes_are_instances(&text, t.e.read(cx).committed_text())
        {
            self.status = "Структура обновлена · выберите заголовок ещё раз".into();
            cx.notify();
            return;
        }
        let edit = dirty && t.reading && t.popout.is_none();
        if local {
            self.remember_jump(row as u32, false, cx);
        }
        if edit {
            self.action(Cmd::Jump(row as u32), w, cx)
        } else {
            self.jump_outline(row as u32, w, cx)
        }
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
        self.outline_open(false, w, cx)
    }
    pub(super) fn outline_open(&mut self, duplicate: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.sync_outline(w, cx);
        let input = self.outline_input().cloned();
        if let Some(live) = self
            .sidebar
            .outline
            .as_mut()
            .filter(|s| s.pending.is_some())
        {
            if let Some(input) = &input {
                live.enter = Some(sidebar::Enter::new(input, duplicate, w, cx));
            }
            return;
        }
        self.open_first_heading(duplicate, w, cx)
    }
    fn open_first_heading(&mut self, duplicate: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(q) = self.outline_input()
            && let Some(t) = self.panel_note(RightTab::Outline)
        {
            let needle = q.read(cx).value().trim().to_lowercase();
            let row = t.outline.first_on_page(&needle).map(|h| h.row);
            if let Some(row) = row
                && let Some(live) = self.live_outline(t.e.entity_id(), cx)
            {
                self.go_heading(t.e.entity_id(), row, &live.token.clone(), duplicate, w, cx)
            }
        }
    }
    pub(super) fn outline_header(
        &self,
        t: &Tab,
        input: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lang = self.appearance.language;
        let owner = t.e.entity_id();
        let tree = &t.outline;
        let query = input.read(cx).value();
        let stamp = self.live_outline(owner, cx).map(|s| s.token.clone());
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
                            .child(lang.text("СТРУКТУРА", "OUTLINE")),
                    )
                    .when(
                        self.visible_note()
                            .is_some_and(|active| active.e.entity_id() == owner),
                        |d| {
                            d.child(self.btn(
                                188803,
                                lang.text("Все заголовки", "All headings").into(),
                                Cmd::GoToHeading,
                                cx,
                            ))
                        },
                    )
                    .when_some(
                        stamp.clone().filter(|_| !tree.headings.is_empty()),
                        |d, token| d.child(self.outline_copy_menu(owner, token, None, input, cx)),
                    )
                    .when(
                        stamp.is_some()
                            && query.trim().is_empty()
                            && tree.headings.iter().any(|h| h.depth > 0),
                        |d| {
                            d.child(
                                self.outline_fold_all("fold-all", tree.folded.is_empty())
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if !stamp
                                            .as_ref()
                                            .is_some_and(|token| s.outline_valid(owner, token, cx))
                                        {
                                            return;
                                        }
                                        if let Some(t) = s
                                            .panel_note_mut(RightTab::Outline)
                                            .filter(|t| t.e.entity_id() == owner)
                                        {
                                            t.outline.toggle(None);
                                        }
                                        cx.notify()
                                    })),
                            )
                        },
                    )
                    .when(self.right_tab() == RightTab::Outline, |d| {
                        d.child(self.btn(80082, "×".into(), Cmd::Outline, cx))
                    }),
            )
            .child(Input::new(input))
            .when(query.trim().is_empty(), |d| {
                d.child(tree.follow_controls(
                    lang,
                    move |desk, action, cx| {
                        if let Some(t) = desk
                            .panel_note_mut(RightTab::Outline)
                            .filter(|t| t.e.entity_id() == owner)
                        {
                            t.outline
                                .follow_action(action, t.outline.limit, &t.outline.scroll);
                            cx.notify();
                        }
                    },
                    cx,
                ))
            })
    }
    pub(super) fn outline_view(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let hover = self.chrome_hover();
        let owner = t.e.entity_id();
        let tree = &t.outline;
        let Some(live) = self.live_outline(owner, cx) else {
            return div().child(lang.text("Обновление…", "Updating…"));
        };
        let buffer = tree.revision != t.n.rev;
        let movable = t.conflict.is_none()
            && self.linked_editor(owner).is_none()
            && (!buffer
                || (!self.preview()
                    && t.popout.is_none()
                    && !t.picture_paste.pending()
                    && t.e.read(cx).is_editable()
                    && self.selected_link(false).is_none()
                    && self
                        .visible_note()
                        .is_some_and(|active| active.e.entity_id() == owner)));
        let query = tree.filter_text.trim().to_lowercase();
        let (start, reveal) = tree.follow_page(
            tree.current,
            &query,
            tree.limit,
            cx.has_active_drag(),
            self.visible_note()
                .is_some_and(|active| active.e.entity_id() == owner),
        );
        let mut view = div().flex().flex_col().gap_1();
        if tree.visible(&query).next().is_none() {
            return view.child(div().text_xs().py_2().child(if query.is_empty() {
                lang.text("Нет заголовков", "No headings")
            } else {
                lang.text("Нет совпадений", "No matches")
            }));
        }
        if !query.is_empty() && start > 0 {
            view = view.child(
                div()
                    .id("outline-earlier-results")
                    .py_1()
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(lang.text("← Ранее", "← Previous"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(t) = s
                            .panel_note(RightTab::Outline)
                            .filter(|t| t.e.entity_id() == owner)
                        {
                            t.outline
                                .earlier_matches(t.outline.limit, &t.outline.results);
                            cx.notify();
                        }
                    })),
            );
        }
        for (count, (i, h)) in tree.visible_from(&query, start).enumerate() {
            if count == tree.limit {
                let more = live.token.clone();
                view = view.child(
                    div()
                        .id("outline-more")
                        .p_2()
                        .cursor_pointer()
                        .child(lang.text("Показать ещё", "Show more"))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !s.outline_valid(owner, &more, cx) {
                                return;
                            }
                            if let Some(t) = s
                                .panel_note_mut(RightTab::Outline)
                                .filter(|t| t.e.entity_id() == owner)
                            {
                                t.outline.limit += OutlineState::PAGE;
                            }
                            cx.notify()
                        })),
                );
                break;
            }
            let row = h.row;
            let arrow = div()
                .w(px(18.))
                .flex_shrink_0()
                .text_color(self.muted_text());
            let fold = live.token.clone();
            let arrow = if tree.parent(i) && query.is_empty() {
                self.outline_arrow(("branch", i), &h.title, tree.folded.contains(&i))
                    .when(i == 0, |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 188800);
                        d
                    })
                    .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                        if !s.outline_valid(owner, &fold, cx) {
                            return;
                        }
                        if let Some(t) = s
                            .panel_note_mut(RightTab::Outline)
                            .filter(|t| t.e.entity_id() == owner)
                        {
                            t.outline.toggle_branch(i, e.modifiers().shift);
                        }
                        cx.notify()
                    }))
                    .into_any_element()
            } else {
                arrow.into_any_element()
            };
            let title = h.title.clone();
            let tip = if !movable || !query.is_empty() {
                format!("{} · {} {}", title, lang.text("строка", "line"), row + 1)
            } else {
                format!(
                    "{} · {} {} · {}",
                    title,
                    lang.text("строка", "line"),
                    row + 1,
                    lang.text(
                        "перетащите на заголовок того же уровня · Alt/Option для смены уровня · Shift для обновления ссылок в заметке",
                        "drag onto a heading of the same level · hold Alt/Option to match its level · Shift to update links in this note"
                    )
                )
            };
            let desk = cx.weak_entity();
            let level = h.level;
            let heading_token = live.token.clone();
            let origin = mark_edit::Heading::Main(owner, live.token.clone());
            let hover_revision = t.n.rev.clone();
            let hover_token = live.token.clone();
            let drag = DragHeading {
                buffer,
                main: Some(live.token.clone()),
                window: None,
                owner,
                revision: t.n.rev.clone(),
                row,
                end: h.end,
                max_level: tree.max_section_level(i),
                title: title.clone(),
                level,
            };
            let accent = self.accent();
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .ml(px(10. * h.depth as f32))
                    .when(reveal == Some(i), |d| reveal_row(d, tree.list_scroll()))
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
                            .role(Role::Button)
                            .aria_label(title.clone())
                            .when(tree.choice() == Some(i), |d| {
                                d.bg(self.panel_active()).border_l_2().border_color(accent)
                            })
                            .when(tree.choice() != Some(i) && tree.current == Some(i), |d| {
                                d.bg(self.panel_active()).text_color(accent)
                            })
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .child(div().truncate().child(self.outline_title(&title, &query)))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            })
                            .when(query.is_empty() && movable, |d| {
                                d.on_drag(drag, |drag, _, w, cx| drag.preview(w, cx))
                                    .drag_over::<DragHeading>(move |d, source, w, _| {
                                        if source.row == row {
                                            d
                                        } else if source.buffer != buffer
                                            || !source
                                                .main
                                                .as_ref()
                                                .is_some_and(|s| Arc::ptr_eq(s, &hover_token))
                                            || !source.accepts(
                                                owner,
                                                &hover_revision,
                                                row,
                                                level,
                                                w.modifiers().alt,
                                            )
                                        {
                                            d.text_color(rgb(0xe07080))
                                        } else if source.row < row {
                                            d.border_b_2().border_color(accent)
                                        } else {
                                            d.border_t_2().border_color(accent)
                                        }
                                    })
                                    .on_drop(cx.listener(move |s, source: &DragHeading, w, cx| {
                                        let _ = s.drop_outline_row(
                                            source,
                                            owner,
                                            row,
                                            drop_options(w),
                                            w,
                                            cx,
                                        );
                                    }))
                            })
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                s.go_heading(
                                    owner,
                                    row,
                                    &heading_token,
                                    e.modifiers().control || e.modifiers().platform,
                                    w,
                                    cx,
                                )
                            }))
                            .context_menu(move |menu, w, cx| origin.menu(menu, &desk, row, w, cx)),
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
