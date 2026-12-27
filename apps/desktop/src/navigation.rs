use super::*;
pub(crate) mod trail;
use gpui_component::menu::PopupMenu;
use std::rc::Rc;
use trail::Outcome;

struct VisitMenu {
    pane: PaneTarget,
    owner: EntityId,
    back: bool,
    entries: Vec<vault::Visit>,
}

impl VisitMenu {
    fn source(desk: &Desk, pane: PaneTarget, back: bool) -> Option<(EntityId, &[vault::Visit])> {
        if pane == PaneTarget::Active {
            if desk.web.active.is_some() {
                return None;
            }
            let owner = if let Some(link) = desk.selected_link(false) {
                link.editor().map_or(link.source, |e| e.entity_id())
            } else {
                desk.tabs.get(desk.active)?.e.entity_id()
            };
            return Some((owner, if back { &desk.back } else { &desk.ahead }));
        }
        let p = pane.pane(desk)?;
        Some((
            p.mirror.entity_id(),
            if back { &p.state.back } else { &p.state.ahead },
        ))
    }

    fn choose(
        &self,
        s: &mut Desk,
        distance: usize,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Outcome {
        if s.review.is_some()
            || s.move_progress.is_some()
            || s.file_host.is_some()
            || s.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return Outcome::Unchanged;
        }
        let moved = if Self::source(s, self.pane, self.back)
            != Some((self.owner, self.entries.as_slice()))
            || !self.pane.focus(s, w, cx)
            || (if self.back { &s.back } else { &s.ahead }) != &self.entries
        {
            s.status = "История изменилась · откройте меню снова".into();
            Outcome::Unchanged
        } else {
            s.travel_to(self.back, distance, w, cx)
        };
        cx.notify();
        moved
    }
}

pub(super) fn visit_menu(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    pane: PaneTarget,
    back: bool,
    cx: &App,
) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    let Some((id, entries)) = VisitMenu::source(s, pane, back) else {
        return menu;
    };
    if entries.is_empty() {
        return menu.label("Нет переходов");
    }
    let snapshot = Rc::new(VisitMenu {
        pane,
        owner: id,
        back,
        entries: entries.to_vec(),
    });
    menu = menu
        .min_w(px(220.))
        .max_w(px(460.))
        .max_h(px(420.))
        .scrollable(true);
    let mut previews = trail::Previews::new(s);
    for (distance, entry) in entries.iter().rev().enumerate() {
        let desk = desk.clone();
        let choice = snapshot.clone();
        menu = menu.item(
            visit_item(
                distance,
                &trail::Point::from_visit(entry),
                &mut previews,
                s.accent(),
                cx,
            )
            .on_click(move |_, w, cx| {
                let _ = desk.update(cx, |s, cx| choice.choose(s, distance, w, cx));
            }),
        );
    }
    menu
}

pub(crate) fn visit_item(
    distance: usize,
    point: &trail::Point<'_>,
    previews: &mut trail::Previews<'_>,
    accent: Rgba,
    cx: &App,
) -> PopupMenuItem {
    let path = point.path.strip_suffix(".md").unwrap_or(point.path);
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let name = name.to_owned();
    let parent = parent.to_owned();
    let mut label = String::new();
    if point.linked.is_some() {
        label.push_str(" · ↗");
    }

    let mut snippet = String::new();
    if let Some((line, text)) = previews.line(point, cx) {
        label.push_str(&format!(" · стр. {line}"));
        snippet = text;
    }
    if point.view.is_some_and(|v| v.reading == Some(true)) {
        label.push_str(" · чтение")
    }

    let full = format!("{path}{label}");
    let hint = if snippet.is_empty() {
        full.clone()
    } else {
        format!("{full}\n{snippet}")
    };

    let accessible = hint.clone();
    PopupMenuItem::element(move |_, _| {
        let hint = hint.clone();
        let row = div()
            .id(("history-row", distance))
            .flex()
            .items_center()
            .gap_2()
            .w(px(340.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(name.clone()))
                    .when(!snippet.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_xs()
                                .opacity(0.7)
                                .child(snippet.clone()),
                        )
                    }),
            )
            .when(!parent.is_empty(), |d| {
                d.child(
                    div()
                        .max_w(px(95.))
                        .truncate()
                        .text_xs()
                        .child(parent.clone()),
                )
            })
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(accent)
                    .child(label.trim_start_matches(" · ").to_owned()),
            )
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx));
        #[cfg(all(test, windows))]
        let row = smoke::visit_menu::probe(row, distance);
        row
    })
    .accessibility_label(accessible)
}

impl Cmd {
    pub(super) fn clicked_link(from: String, target: String, m: Modifiers, editing: bool) -> Self {
        if m.control || m.platform {
            if m.alt && m.shift {
                return Self::WindowLink(from, target);
            }
            if m.shift || !editing {
                return Self::LinkBeside(from, target);
            }
        }
        Self::Link(from, target)
    }
}

impl Desk {
    pub(super) fn mode(&mut self, c: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(c, Cmd::Palette) && !self.workspace.palette {
            return;
        }
        if matches!(c, Cmd::Quick | Cmd::Palette) {
            self.start_picker(
                if matches!(c, Cmd::Quick) {
                    picker::Mode::Quick
                } else {
                    picker::Mode::Palette
                },
                w,
                cx,
            );
            return;
        }
        let selected = if matches!(c, Cmd::SearchPane) {
            None
        } else if let Some(target) = self.focused_link_target(w, cx) {
            self.pane_link(target).and_then(|link| link.editor())
        } else if !self.preview() && !self.special_view() {
            self.tabs.get(self.active).map(|t| t.e.clone())
        } else {
            None
        }
        .and_then(|editor| {
            let e = editor.read(cx);
            let range = e.selected_range();
            if e.focus_handle(cx).is_focused(w)
                && !e.is_composing()
                && e.selections().len() == 1
                && !range.is_empty()
                && range.len() <= 4096
            {
                return e
                    .value()
                    .get(range)
                    .filter(|s| !s.contains(['\n', '\r']))
                    .map(str::to_owned);
            }
            None
        });
        let parked = self
            .parked_query
            .take()
            .filter(|_| self.q.read(cx).value().is_empty());
        self.search_open = true;
        let selected = selected.or(parked);
        self.bookmarks = false;
        self.left = true;
        self.q.update(cx, |q, cx| {
            if let Some(text) = selected {
                q.set_value(text, w, cx)
            }
            q.focus(w, cx);
            q.select_all(w, cx)
        });
        cx.notify()
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_from(self.v.clone(), cx);
    }
    pub(super) fn refresh_from(&mut self, v: Arc<Vault>, cx: &mut Context<Self>) {
        self.refresh_at(v, None, cx)
    }
    fn scroll_to_path(&self, target: Option<&String>) {
        if let Some(target) = target
            && let Some(i) = self.paths.iter().position(|p| p == target)
        {
            self.tree_scroll
                .scroll_to_item_strict(i, ScrollStrategy::Center);
        }
    }
    pub(super) fn refresh_at(
        &mut self,
        v: Arc<Vault>,
        target: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.pending_hit = None;
        self.begin_search_selection();
        self.results = None;
        self.partial_results = None;
        self.cancel_search
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.cancel_search = Arc::default();
        let cancel = self.cancel_search.clone();
        let case = self.case_sensitive;
        self.query_id += 1;
        let id = self.query_id;
        self.selection
            .refresh(&v, &self.collapsed, !self.term.is_empty());
        cx.notify();
        if self.tree_cache.as_ref().is_some_and(|cache| {
            cache.order != self.workspace.tree_order.unwrap_or_default()
                || !cache.matches(&v, &self.collapsed)
        }) {
            self.tree_cache = None;
        }
        if self.term.is_empty() && !self.workspace.files_enabled {
            self.paths = Default::default();
            self.tree_cache = None;
            return;
        }
        if self.term.is_empty()
            && let Some(cache) = &self.tree_cache
        {
            self.paths = cache.paths.clone();
            self.scroll_to_path(target.as_ref());
            return;
        }
        self.paths = Default::default();
        let source = Arc::downgrade(&v);
        let (term, offset) = (self.term.clone(), self.offset);
        let position = self.current_search_position();
        let collapsed = self.collapsed.clone();
        let index = self.search_index.clone();
        let settings = self.workspace.search.clone();
        let order = self.workspace.tree_order.unwrap_or_default();
        let (tx, rx) = async_channel::bounded(4);
        let task = cx.background_executor().spawn(async move {
            if term.is_empty() {
                let (paths, dates) = v.tree_with_dates(&collapsed, order, || {
                    cancel.load(std::sync::atomic::Ordering::Relaxed)
                });
                (paths, None, collapsed, dates.map(Arc::new))
            } else {
                let results = index.find_request(
                    &v,
                    vault::SearchRequest::panel(&term, offset, case, &settings)
                        .with_position(position.as_ref()),
                    || cancel.load(std::sync::atomic::Ordering::Relaxed),
                    |page| {
                        if !cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            let _ = tx.try_send(page.clone());
                        }
                    },
                );
                (
                    results.groups.iter().map(|g| g.path.clone()).collect(),
                    Some(results),
                    collapsed,
                    None,
                )
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(page) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if s.query_id != id {
                            return false;
                        }
                        s.partial_results = Some(page);
                        s.sync_search_selection(cx);
                        #[cfg(test)]
                        smoke::received(id, false);
                        cx.notify();
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    return;
                }
            }
            let (paths, results, collapsed, dates) = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.query_id == id {
                    s.paths = std::rc::Rc::new(paths);
                    if results.is_none() {
                        s.tree_cache = Some(tree_selection::Snapshot {
                            source,
                            dates,
                            order,
                            collapsed,
                            paths: s.paths.clone(),
                        });
                        s.scroll_to_path(target.as_ref());
                    }
                    s.partial_results = None;
                    s.results = results;
                    if s.follow_search_position(cx) {
                        return;
                    }
                    s.sync_search_selection(cx);
                    #[cfg(test)]
                    smoke::received(id, true);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(super) fn visit(&self, cx: &App) -> Option<vault::Visit> {
        if let Some(link) = self.selected_link(false) {
            let mut view = self.duplicate_view(link.source, Some(link), cx)?;
            view.pinned = link.pinned.get();
            return Some(vault::Visit::Linked {
                linked: link.visit_id,
                view: Box::new(view),
            });
        }
        if self.empty_index().is_some() {
            return None;
        }
        let t = self.tabs.get(self.active)?;
        if self
            .split
            .as_ref()
            .is_some_and(|p| !p.state.current.contains(&t.n.path))
        {
            return None;
        }
        let editor = t.e.read(cx);
        if editor.is_composing() || t.popout.is_some() {
            return Some(vault::Visit::Path(t.n.path.clone()));
        }
        let mut view = t.capture(&t.e, cx);
        view.revision = self.v.buffer_revision(&t.n, &editor.value()).ok()?;
        Some(vault::Visit::At(Box::new(view)))
    }

    pub(super) fn at_note(&self, path: &str) -> bool {
        !self.special_view()
            && self.graph.is_none()
            && self.tabs.get(self.active).is_some_and(|t| t.n.path == path)
    }

    /// The caller already records the previous note on cross-file navigation.
    /// Only add an in-note stop when the jump changes the current position.
    pub(super) fn remember_jump(&mut self, row: u32, force_edit: bool, cx: &App) {
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        let e = t.e.read(cx);
        if e.is_composing()
            || t.popout.is_some()
            || row as usize
                > e.text()
                    .byte_to_line_idx(e.text().len(), ropey::LineType::LF)
        {
            return;
        }
        if self.preview() {
            let scroll = &t.reading_scroll;
            let (top, dy) = scroll.logical_scroll_top();
            if !force_edit
                && dy == px(0.)
                && self
                    .page
                    .get(top)
                    .is_some_and(|l| l.depth == 0 && l.covers_row(row))
            {
                return;
            }
        } else if e.selections().len() == 1
            && e.selected_range().is_empty()
            && e.cursor_position() == gpui_component::input::Position::new(row, 0)
        {
            return;
        }
        if let Some(old) = self.visit(cx) {
            self.back.push(old);
            self.ahead.clear();
        }
    }

    pub(super) fn finish_jump(
        &mut self,
        path: String,
        row: u32,
        selection: Option<search_navigation::Selection>,
        prepared: Option<Note>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_search_jump(
            path,
            row,
            selection,
            prepared.map(PreparedOpen::Note),
            w,
            cx,
        );
    }

    pub(crate) fn finish_search_jump(
        &mut self,
        path: String,
        row: u32,
        selection: Option<search_navigation::Selection>,
        prepared: Option<PreparedOpen>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        let local = self.at_note(&path);
        self.dispatch(Cmd::Open(path.clone()), prepared, w, cx);
        if self.at_note(&path) {
            if self.preview() && selection.as_ref().is_some_and(|s| s.preserve_reading) {
                if local {
                    self.remember_jump(row, false, cx)
                }
                self.jump_in_mode(row, w, cx);
                return;
            }
            let range = selection.map(|s| s.range);
            let editor = self.tabs[self.active].e.clone();
            if local {
                if let Some(r) = &range
                    && !r.is_empty()
                {
                    if !self.preview() && editor.read(cx).selections() == [(r.clone(), false)] {
                        editor.update(cx, |e, cx| {
                            groups::reveal_selection(e, r, cx);
                            e.focus(w, cx)
                        });
                        return;
                    }
                    if let Some(old) = self.visit(cx) {
                        self.back.push(old);
                        self.ahead.clear();
                    }
                } else {
                    self.remember_jump(row, true, cx)
                }
            }
            self.action(Cmd::Jump(row), w, cx);
            if let Some(r) = range {
                editor.update(cx, |e, cx| {
                    groups::reveal_selection(e, &r, cx);
                    e.set_selected_range(r, cx)
                });
            }
        }
    }

    pub(super) fn navigate(&mut self, p: String, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate_prepared(p, false, None, w, cx)
    }
    pub(super) fn navigate_prepared(
        &mut self,
        p: String,
        separate: bool,
        prepared: Option<Note>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.visit(cx);
        // Capture the visible origin before preserving an empty tab.
        if separate && self.empty_index().is_some() && self.selected_link(false).is_none() {
            self.empty_tabs.fill(false);
        }
        self.open_prepared(p.clone(), prepared, w, cx);
        if separate && self.at_note(&p) {
            self.ahead.clear();
        }
        if let Some(old) = old
            && (old.path() != p || matches!(old, vault::Visit::Linked { .. }))
            && self.at_note(&p)
        {
            self.back.push(old);
            self.ahead.clear();
        }
    }

    pub(super) fn cursor_command(&self, t: &Tab, beside: bool, cx: &App) -> vault::Result<Cmd> {
        let e = t.e.read(cx);
        if e.is_composing() || t.opening || t.conflict.is_some() {
            return Err("Завершите ввод или разрешите конфликт заметки".into());
        }
        let link = vault::cursor_link(&e.value(), &e.selections())?;
        let from = t.n.path.clone();
        Ok(if beside {
            Cmd::LinkBeside(from, link)
        } else {
            Cmd::Link(from, link)
        })
    }

    pub(super) fn follow_note(
        &mut self,
        path: String,
        link: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_note_position(path, link, true, w, cx);
    }

    pub(super) fn follow_note_position(
        &mut self,
        path: String,
        link: String,
        remember: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        let fragment = link.split('|').next().is_some_and(|s| s.contains('#'));
        if fragment && self.follow_linked_fragment(&path, &link, remember, w, cx) {
            return;
        }
        let local = fragment && self.at_note(&path);
        if !local {
            self.navigate(path.clone(), w, cx);
        }
        if !fragment {
            return;
        }
        let Some(t) = self.tabs.get(self.active).filter(|t| t.n.path == path) else {
            return;
        };
        let editor = t.e.read(cx);
        if editor.is_composing() {
            return;
        }
        let Some(row) = vault::fragment_row(&editor.value(), &link) else {
            self.status = format!("Фрагмент не найден · {link}");
            return;
        };
        if local && remember {
            self.remember_jump(row, false, cx);
        }
        self.jump_in_mode(row, w, cx);
    }

    pub(super) fn travel(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.travel_to(back, 0, w, cx);
    }
    fn travel_to(
        &mut self,
        back: bool,
        distance: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Outcome {
        if !self.guard_file_edit(cx) {
            return Outcome::Unchanged;
        }
        let stack = if back { &self.back } else { &self.ahead };
        let Some(target) = stack.iter().rev().nth(distance) else {
            return Outcome::Unchanged;
        };
        let path = target.path().to_owned();
        if self.tabs.iter().any(|t| t.e.read(cx).is_composing()) {
            return Outcome::Unchanged;
        }
        if let Some(t) = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path)
            && (t.opening
                || t.conflict.is_some()
                || t.e.read(cx).is_composing()
                || self.v.changed(&path, &t.n.rev))
        {
            self.status = format!("Файл изменён или недоступен · {path}");
            return Outcome::Unchanged;
        }
        let origin = self.visit(cx);
        let mut outcome = Outcome::PathOnly;
        if let vault::Visit::Linked { linked, view } = target {
            match self.return_to_link(*linked, *view.clone(), w, cx) {
                Ok(exact) => outcome = Outcome::Position(exact),
                Err(message) => {
                    self.status = message;
                    cx.notify();
                    return Outcome::Unchanged;
                }
            }
        } else {
            self.open(path.clone(), w, cx);
            if !self.at_note(&path) {
                return Outcome::Unchanged;
            }
        }
        let (from, to) = if back {
            (&mut self.back, &mut self.ahead)
        } else {
            (&mut self.ahead, &mut self.back)
        };
        // Preserve the intermediate stops in the opposite direction. No
        // changes to either stack until the chosen note has opened.
        if let Some(origin) = origin {
            to.push(origin)
        }
        to.extend(from.drain(from.len() - distance..).rev());
        let Some(target) = from.pop() else {
            return Outcome::Unchanged;
        };
        if let vault::Visit::At(view) = target {
            let t = &mut self.tabs[self.active];
            if t.popout.is_some() {
                return Outcome::Position(false);
            }
            let previous_mode = t.reading;
            if !t.restore_visit(&view, &self.v, cx) {
                self.status = format!("Заметка изменилась · прежняя позиция пропущена · {path}");
                return Outcome::Position(false);
            }
            if previous_mode != t.reading {
                self.reload_page(cx);
            }
            self.focus_document(w, cx);
            outcome = Outcome::Position(true);
        }
        outcome
    }
    pub(super) fn edit_note(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(path.clone(), w, cx);
        if let Some(t) = self.tabs.get_mut(self.active)
            && t.n.path == path
            && t.reading
        {
            t.reading = false;
            self.reload_page(cx);
            self.focus_document(w, cx);
        }
    }
    pub(crate) fn new_note_hint(&self, origin: Option<&str>) -> String {
        let folder = match self.workspace.new_note_folder.as_str() {
            "./" => origin.and_then(|path| path.rsplit_once('/')).map_or("/", |(folder, _)| folder),
            folder => folder,
        };
        format!("Новая заметка · {folder}   ·   ./Имя для корня")
    }
    pub(super) fn note_origin(&self) -> Option<String> {
        self.active_file_path().or_else(|| {
            if self.empty_index().is_some() && self.selected_link(false).is_none() {
                return None;
            }
            self.visible_note().map(|t| t.n.path.clone())
        })
    }
    pub(super) fn new_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let origin = self.note_origin();
        match Arc::make_mut(&mut self.v).untitled_in(&self.workspace.new_note_folder, origin.as_deref()) {
            Ok(p) => {
                for (i, _) in p.match_indices('/') {
                    self.collapsed.remove(&p[..=i]);
                }
                self.refresh(cx);
                self.edit_note(p, w, cx)
            }
            Err(e) => self.status = e,
        }
    }
    pub(super) fn keep_both(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.save_conflict(false, w, cx)
    }
    pub(super) fn save_conflict(&mut self, merge: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.wait_for_recovery(cx) {
            return;
        }
        let owner = self
            .review
            .as_ref()
            .map(|r| r.id)
            .or_else(|| self.tabs.get(self.active).map(|t| t.e.entity_id()));
        if owner.is_some_and(|id| self.pending_save.as_ref().is_some_and(|p| p.contains(id))) {
            self.finish_periodic(cx);
        }
        let index = if self.review.is_some() {
            let Some(i) = self.verify_review(w, cx) else {
                return;
            };
            i
        } else {
            self.active
        };
        let Some(t) = self.tabs.get_mut(index) else {
            return;
        };
        if t.conflict.is_none() || t.opening || t.e.read(cx).is_composing() {
            return;
        }
        self.begin_conflict_write(index, merge, w, cx);
    }
    pub(super) fn attach_conflict_copy(
        &mut self,
        index: usize,
        copy: Note,
        merge: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = &mut self.tabs[index];
        let mut mirrored = false;
        for p in self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
        {
            mirrored |= p.state.selected == t.n.path;
            p.state.retarget_copy(&t.n.path, &copy);
        }
        if let Some(tags) = &mut self.tags {
            tags.update_note(&copy);
        }
        self.status = if merge {
            format!(
                "Объединённая копия «{}». Локальная версия в черновиках.",
                copy.path
            )
        } else {
            format!(
                "Локальная версия сохранена в «{}». Исходник не изменён.",
                copy.path
            )
        };
        let original = t.n.path.clone();
        let destination = copy.path.clone();
        t.local_saves = Default::default();
        t.n = copy;
        t.conflict = None;
        let reviewing = self.review.take().is_some();
        if mirrored && merge {
            self.sync_mirror(w, cx);
        }
        if self.active == index {
            self.history = None;
            self.park_backlinks(cx);
            self.task_trail = Default::default();
            self.wiki = Default::default();
        }
        self.refresh_after_copy(&original, &destination, cx);
        self.build_graph(true, cx);
        self.refresh(cx);
        if reviewing {
            self.focus_document(w, cx);
        }
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.history_press.suppress_repeat(e) || self.move_progress.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.review.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            if e.keystroke.key == "escape" {
                self.review_action(conflict::Action::Close, w, cx)
            }
            return;
        }
        if self.pairing.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            if e.keystroke.key == "escape" {
                self.close_pair(w, cx)
            }
            return;
        }
        if self.proposal.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            if e.keystroke.key == "escape" {
                self.finish_proposal(false, w, cx);
            }
            return;
        }
        if self.clip.is_some() {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                w.prevent_default();
                self.close_clip(w, cx);
            }
            return;
        }
        if self.publish.is_some() {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                w.prevent_default();
                self.close_publish(w, cx)
            }
            return;
        }
        if self.slides.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            self.slide_key(e, w, cx);
            return;
        }
        if self.zoom.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            if matches!(e.keystroke.key.as_str(), "escape" | "enter")
                || (e.keystroke.modifiers.control && e.keystroke.key == "w")
            {
                self.show_picture(None, w, cx)
            } else {
                self.pictures.viewport.key(&e.keystroke.key);
                cx.notify();
            }
            return;
        }
        if self.card_edit_key(e, w, cx) || self.base_edit_key(e, w, cx) {
            return;
        }
        if self.manager.is_some() {
            self.manager_key(e, w, cx);
            return;
        }
        if self.picker.is_some() {
            self.picker_key(e, w, cx);
            return;
        }
        if self.graph_color_key(e, w, cx) {
            return;
        }
        if self.rename.is_none()
            && self.mark_edit.is_none()
            && !self.tab_menu
            && self.graph.is_none()
            && self.review.is_none()
            && self.move_progress.is_none()
            && let Some(key) = hotkeys::chord(&e.keystroke)
            && match self.resolve_shortcut(&key) {
                Some(Cmd::FindInNote(false)) => true,
                None => key == "Ctrl+F",
                _ => false,
            }
        {
            // Search the focused copy without transferring the writer or its selection.
            if let Some(target) = self.focused_link_target(w, cx)
                && let Some(link) = self.pane_link(target)
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.find_linked_note(link, w, cx);
                }
                return;
            }
            if let Some(pane) = self
                .split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, p)| p))
                .find(|p| {
                    !p.state.reading
                        && p.file.is_none()
                        && !p.state.empty_tabs.contains(&true)
                        && p.mirror.read(cx).focus_handle(cx).is_focused(w)
                })
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held && !pane.mirror.read(cx).is_composing() {
                    pane.mirror
                        .update(cx, |editor, cx| editor.open_search(false, cx));
                }
                return;
            }
        }
        if self.rename.is_none()
            && self.mark_edit.is_none()
            && !self.tab_menu
            && self.preview()
            && !self.special_view()
            && self.graph.is_none()
            && self.review.is_none()
        {
            if reading::find::Host::find_key(self, e, w, cx) {
                return;
            }
            if hotkeys::chord(&e.keystroke).as_deref() == Some("Ctrl+F")
                && self.resolve_shortcut("Ctrl+F").is_none()
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.start_reader_find(w, cx);
                }
                return;
            }
        }
        if let Some(edit) = &mut self.mark_edit {
            if edit.can_choose_parent()
                && !edit.input.read(cx).is_composing()
                && matches!(e.keystroke.key.as_str(), "up" | "down")
            {
                cx.stop_propagation();
                w.prevent_default();
                edit.step(e.keystroke.key == "down");
                cx.notify();
                return;
            }
            if !edit.input.read(cx).is_composing()
                && (e.keystroke.key == "escape" || (!edit.removing && e.keystroke.key == "enter"))
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    let action = if e.keystroke.key == "escape" {
                        mark_edit::Action::Cancel
                    } else {
                        mark_edit::Action::Apply
                    };
                    self.action(Cmd::ManageMark(action), w, cx);
                }
            }
            return;
        }
        if self.rename.is_none()
            && !self.tab_menu
            && self.sidebar_visible()
            && (recovery_panel::List::<Snapshot>::key(self, e, w, cx)
                || recovery_panel::List::<vault::Deleted>::key(self, e, w, cx))
        {
            return;
        }
        let k = &e.keystroke;
        if k.key == "escape"
            && self.left
            && !self.bookmarks
            && !self.selection.files.is_empty()
            && self.rename.is_none()
            && !self.tab_menu
        {
            cx.stop_propagation();
            w.prevent_default();
            self.action(Cmd::ClearSelection, w, cx);
            return;
        }
        if let Some(r) = &self.rename {
            // Let the input method consume Enter and Escape during preedit.
            if r.input.read(cx).is_composing() {
                return;
            }
            let action = match k.key.as_str() {
                "escape" => Some(Cmd::Cancel),
                "enter"
                    if !e.is_held
                        && k.modifiers.control
                        && r.inline.is_none()
                        && r.plan.is_none() =>
                {
                    Some(Cmd::BrowseDestination)
                }
                "enter"
                    if !e.is_held
                        && r.plan.is_none()
                        && (r.inline.is_none()
                            || r.input.read(cx).focus_handle(cx).is_focused(w)) =>
                {
                    Some(Cmd::PlanMove)
                }
                _ => None,
            };
            if let Some(action) = action {
                cx.stop_propagation();
                w.prevent_default();
                self.action(action, w, cx)
            }
            return;
        }
        if self.outgoing_key(e, w, cx) {
            return;
        }
        if self.property_key(e, w, cx) {
            return;
        }
        if self.tag_filter_key(None, e, w, cx) || self.footnote_key(e, w, cx) {
            return;
        }
        if let Some(q) = &self.outline_panel
            && q.read(cx).focus_handle(cx).is_focused(w)
        {
            if !q.read(cx).is_composing() && matches!(k.key.as_str(), "enter" | "escape") {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    if k.key == "escape" && !q.read(cx).value().is_empty() {
                        q.update(cx, |q, cx| q.set_value("", w, cx));
                    } else if k.key == "escape" {
                        self.action(Cmd::Outline, w, cx)
                    } else {
                        if k.modifiers.control || k.modifiers.platform {
                            self.outline_open(true, w, cx)
                        } else {
                            self.outline_enter(w, cx)
                        }
                    }
                }
            }
            return;
        }
        if self.pdf.active.is_some()
            && let Some(f) = &self.pdf.find
            && f.input.read(cx).focus_handle(cx).is_focused(w)
        {
            if !f.input.read(cx).is_composing() {
                let action = match k.key.as_str() {
                    "enter" if k.modifiers.shift => Some("prev-hit"),
                    "enter" => Some("next-hit"),
                    "escape" => Some("close-find"),
                    "w" if k.modifiers.control => Some("escape"),
                    _ => None,
                };
                if let Some(action) = action {
                    cx.stop_propagation();
                    w.prevent_default();
                    self.pdf_key(action, w, cx);
                }
            }
            return;
        }
        if self.pdf.active.is_some()
            && self.view_focus.is_focused(w)
            && !k.modifiers.alt
            && !k.modifiers.platform
            && (!k.modifiers.control || matches!(k.key.as_str(), "c" | "w" | "f"))
        {
            cx.stop_propagation();
            w.prevent_default();
            self.pdf_key(
                match k.key.as_str() {
                    "f" if k.modifiers.control => "find",
                    "escape" if self.choosing_pdf_region() => "region",
                    "c" if k.modifiers.control && self.choosing_pdf_region() => {
                        if k.modifiers.shift {
                            "region-embed"
                        } else {
                            "region-link"
                        }
                    }
                    "escape" if self.pdf.find.is_some() => "close-find",
                    "c" if k.modifiers.control && self.pdf.find.is_some() => "copy-text",
                    "c" if k.modifiers.control => "copy",
                    "w" if k.modifiers.control => "escape",
                    key => key,
                },
                w,
                cx,
            );
            return;
        }
        if let Some(target) = self.focused_link_target(w, cx)
            && let Some(
                cmd @ (Cmd::Read
                | Cmd::CursorLink(_)
                | Cmd::CursorTag(_)
                | Cmd::Close
                | Cmd::Rename
                | Cmd::MoveCurrent
                | Cmd::Graph(true)
                | Cmd::Menu
                | Cmd::Pin
                | Cmd::LinkedBacklinks
                | Cmd::CopyUri
                | Cmd::CopyNoteLink
                | Cmd::CopyVaultPath
                | Cmd::CopyPath
                | Cmd::OpenExternal
                | Cmd::RevealTree
                | Cmd::Reveal
                | Cmd::GoBack
                | Cmd::GoForward),
            ) = hotkeys::chord(k).and_then(|key| self.resolve_shortcut(&key))
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held && self.module_available(&cmd) {
                match cmd {
                    Cmd::CursorLink(beside) => {
                        self.follow_linked_cursor(target, beside, None, w, cx)
                    }
                    Cmd::Read => self.edit_main_link(target, w, cx),
                    Cmd::Close if target == PaneTarget::Secondary => self.close_other_tab(w, cx),
                    _ => {
                        let serial = self.pane_link(target).map(|l| l.visit_id);
                        if serial.is_some()
                            && target.focus(self, w, cx)
                            && self.selected_link(false).map(|l| l.visit_id) == serial
                            && self.enabled(&cmd)
                        {
                            self.action(cmd, w, cx);
                        }
                    }
                }
            }
            return;
        }
        if self.tree_key(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.wiki_key(e, w, cx) {
            return;
        }
        if self.wiki.popup.is_none() && self.start_slash(e, w, cx) {
            return;
        }
        if self.main_search_key(e, w, cx) {
            return;
        }
        let focused = self.q.read(cx).focus_handle(cx).is_focused(w);
        if !focused
            && let Some(view) = &mut self.board
            && view.nudge_preview().is_none()
            && k.modifiers.shift
            && matches!(k.key.as_str(), "1" | "!")
        {
            cx.stop_propagation();
            w.prevent_default();
            view.fit();
            cx.notify();
            return;
        }
        if k.key == "escape"
            && self
                .hover
                .as_ref()
                .is_some_and(|h| h.in_window(None) && h.result.is_some())
        {
            self.dismiss_hover(cx);
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if k.key == "escape" && self.graph.as_mut().is_some_and(|g| g.cancel_gesture()) {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        let action = match k.key.as_str() {
            "escape" if self.special_view() && !focused => Some(Cmd::Close),
            "escape" if self.graph.is_some() => Some(Cmd::Close),
            "escape" if self.tab_menu => Some(Cmd::Cancel),
            "escape"
                if self.move_log.is_some()
                    || self.deleting.is_some()
                    || self.trash.is_some()
                    || self.drafts.is_some() =>
            {
                Some(Cmd::Cancel)
            }
            "enter" if focused => return,
            _ => hotkeys::chord(k).and_then(|key| match key.as_str() {
                "Ctrl+Z" if (self.preview() && !focused) || self.live_task_key(false, w, cx) => {
                    Some(Cmd::TaskHistory(false))
                }
                "Ctrl+Y" | "Ctrl+Shift+Z"
                    if (self.preview() && !focused) || self.live_task_key(true, w, cx) =>
                {
                    Some(Cmd::TaskHistory(true))
                }
                _ => self.resolve_shortcut(&key).filter(|c| self.enabled(c)),
            }),
        };
        if matches!(
            action,
            Some(
                Cmd::VisitFootnote
                    | Cmd::InsertCallout
                    | Cmd::Callout(_)
                    | Cmd::ToggleComment
                    | Cmd::ToggleFence
                    | Cmd::CopyBlockLink(_)
                    | Cmd::CursorLink(_)
                    | Cmd::CursorTag(_)
                    | Cmd::PastePicture
                    | Cmd::PasteText(_)
                    | Cmd::ResizeImage(_)
                    | Cmd::ToggleEmbed
                    | Cmd::EditCaption
                    | Cmd::EditLink
                    | Cmd::RemoveLink
                    | Cmd::ReorderLines(_)
                    | Cmd::ListEdit(_)
                    | Cmd::Section(_)
                    | Cmd::Surround(_)
                    | Cmd::CodeLanguage
                    | Cmd::InsertFootnote(_)
                    | Cmd::Format(_)
                    | Cmd::Lines(_)
                    | Cmd::Table(_)
                    | Cmd::Cells(_)
            )
        ) && !self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.e.read(cx).focus_handle(cx).is_focused(w))
        {
            return;
        }
        if let Some(c) = action {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                if matches!(c, Cmd::TaskHistory(_)) {
                    self.history_press.claim(k);
                }
                self.action(c, w, cx)
            }
        }
    }
}
