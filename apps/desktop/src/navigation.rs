use super::*;
use gpui_component::menu::PopupMenu;
use std::rc::Rc;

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
            let owner = desk.tabs.get(desk.active)?.e.entity_id();
            return Some((owner, if back { &desk.back } else { &desk.ahead }));
        }
        let p = pane.pane(desk)?;
        Some((
            p.mirror.entity_id(),
            if back { &p.state.back } else { &p.state.ahead },
        ))
    }

    fn choose(&self, s: &mut Desk, distance: usize, w: &mut Window, cx: &mut Context<Desk>) {
        if s.review.is_some()
            || s.move_progress.is_some()
            || s.file_host.is_some()
            || s.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        if Self::source(s, self.pane, self.back) != Some((self.owner, self.entries.as_slice()))
            || !self.pane.focus(s, w, cx)
            || (if self.back { &s.back } else { &s.ahead }) != &self.entries
        {
            s.status = "История изменилась · откройте меню снова".into();
        } else {
            s.travel_to(self.back, distance, w, cx);
        }
        cx.notify();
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
    let tabs: std::collections::HashMap<_, _> =
        s.tabs.iter().map(|t| (t.n.path.as_str(), t)).collect();
    let mut verified = std::collections::HashMap::new();
    for (distance, entry) in entries.iter().rev().enumerate() {
        let path = entry.path().strip_suffix(".md").unwrap_or(entry.path());
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let name = name.to_owned();
        let parent = parent.to_owned();
        let mut label = String::new();
        if let vault::Visit::At(v) = entry {
            let at = if v.reading == Some(true) {
                v.reading_anchor.map(|(at, _)| at).or(Some(0))
            } else {
                v.selections
                    .first()
                    .map(|&(a, b, reversed)| if reversed { a } else { b })
            };
            if let Some(at) = at
                && let Some(t) = tabs.get(v.path.as_str())
                && let Some(rev) = verified
                    .entry(t.e.entity_id())
                    .or_insert_with(|| s.v.buffer_revision(&t.n, &t.e.read(cx).value()).ok())
                    .as_ref()
                && *rev == v.revision
                && let text = t.e.read(cx).text()
                && at <= text.len()
                && text.is_char_boundary(at)
            {
                let row = text.byte_to_line_idx(at, ropey::LineType::LF) + 1;
                label.push_str(&format!(" · стр. {row}"));
            }
            if v.reading == Some(true) {
                label.push_str(" · чтение")
            }
        }
        let desk = desk.clone();
        let choice = snapshot.clone();
        let full = format!("{path}{label}");
        let hint = full.clone();
        let accent = s.accent();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| {
                let hint = hint.clone();
                let row = div()
                    .id(("history-row", distance))
                    .flex()
                    .items_center()
                    .gap_2()
                    .w(px(340.))
                    .child(div().truncate().min_w_0().flex_1().child(name.clone()))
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
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    });
                #[cfg(all(test, windows))]
                let row = smoke::visit_menu::probe(row, distance);
                row
            })
            .accessibility_label(full)
            .on_click(move |_, w, cx| {
                let _ = desk.update(cx, |s, cx| choice.choose(s, distance, w, cx));
            }),
        );
    }
    menu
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
        let selected = self
            .tabs
            .get(self.active)
            .filter(|_| !matches!(c, Cmd::SearchPane))
            .and_then(|t| {
                let e = t.e.read(cx);
                let range = e.selected_range();
                if !self.preview()
                    && !self.special_view()
                    && e.focus_handle(cx).is_focused(w)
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
            && let Ok(i) = self.paths.binary_search(target)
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
        if self
            .tree_cache
            .as_ref()
            .is_some_and(|cache| !cache.matches(&v, &self.collapsed))
        {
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
        let collapsed = self.collapsed.clone();
        let index = self.search_index.clone();
        let settings = self.workspace.search.clone();
        let (tx, rx) = async_channel::bounded(4);
        let task = cx.background_executor().spawn(async move {
            if term.is_empty() {
                (
                    v.visible_paths(&collapsed)
                        .take_while(|_| !cancel.load(std::sync::atomic::Ordering::Relaxed))
                        .cloned()
                        .collect(),
                    None,
                    collapsed,
                )
            } else {
                let results = index.find_request(
                    &v,
                    vault::SearchRequest::panel(&term, offset, case, &settings),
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
            let (paths, results, collapsed) = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.query_id == id {
                    s.paths = std::rc::Rc::new(paths);
                    if results.is_none() {
                        s.tree_cache = Some(tree_selection::Snapshot {
                            source,
                            collapsed,
                            paths: s.paths.clone(),
                        });
                        s.scroll_to_path(target.as_ref());
                    }
                    s.partial_results = None;
                    s.results = results;
                    #[cfg(test)]
                    smoke::received(id, true);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    fn visit(&self, cx: &App) -> Option<vault::Visit> {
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
                    .is_some_and(|l| l.depth == 0 && l.source_row == row)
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
        let local = self.at_note(&path);
        self.dispatch(
            Cmd::Open(path.clone()),
            prepared.map(PreparedOpen::Note),
            w,
            cx,
        );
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
        self.navigate_prepared(p, None, w, cx)
    }
    pub(super) fn navigate_prepared(
        &mut self,
        p: String,
        prepared: Option<Note>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.visit(cx);
        self.open_prepared(p.clone(), prepared, w, cx);
        if let Some(old) = old
            && old.path() != p
            && self.tabs.get(self.active).is_some_and(|t| t.n.path == p)
        {
            self.back.push(old);
            self.ahead.clear();
        }
    }

    pub(super) fn follow_note(
        &mut self,
        path: String,
        link: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fragment = link.split('|').next().is_some_and(|s| s.contains('#'));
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
        if local {
            self.remember_jump(row, false, cx);
        }
        self.jump_in_mode(row, w, cx);
    }

    pub(super) fn travel(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.travel_to(back, 0, w, cx)
    }
    fn travel_to(&mut self, back: bool, distance: usize, w: &mut Window, cx: &mut Context<Self>) {
        let stack = if back { &self.back } else { &self.ahead };
        let Some(target) = stack.iter().rev().nth(distance) else {
            return;
        };
        let path = target.path().to_owned();
        if self.tabs.iter().any(|t| t.e.read(cx).is_composing()) {
            return;
        }
        if let Some(t) = self.tabs.iter().find(|t| t.n.path == path)
            && self.v.changed(&path, &t.n.rev)
        {
            self.status = format!("Файл изменён или недоступен · {path}");
            return;
        }
        let origin = self.visit(cx);
        self.open(path.clone(), w, cx);
        if !self.tabs.get(self.active).is_some_and(|t| t.n.path == path) {
            return;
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
        let Some(target) = from.pop() else { return };
        if let vault::Visit::At(view) = target {
            let t = &mut self.tabs[self.active];
            if t.popout.is_some() {
                return;
            }
            let previous_mode = t.reading;
            if !t.restore_visit(&view, &self.v, cx) {
                self.status = format!("Заметка изменилась · прежняя позиция пропущена · {path}");
                return;
            }
            if previous_mode != t.reading {
                self.reload_page(cx);
            }
            self.focus_document(w, cx);
        }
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
    pub(super) fn new_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match Arc::make_mut(&mut self.v).untitled() {
            Ok(p) => {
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
        if t.conflict.is_none() || t.e.read(cx).is_composing() {
            return;
        }
        let text = t.e.read(cx).value();
        let target = if merge {
            let Some(result) = self.review.as_ref().and_then(|r| r.preview.as_deref()) else {
                return;
            };
            if let Err(e) = self.v.preserve_buffer(&t.n, &text, &mut t.draft) {
                if let Some(r) = &mut self.review {
                    r.notice = e;
                }
                return;
            }
            result
        } else {
            &text
        };
        match Arc::make_mut(&mut self.v).conflict_copy(&t.n, target) {
            Ok(copy) => {
                if merge {
                    t.draft = None;
                    t.e.update(cx, |ed, cx| {
                        ed.set_selected_range(0..text.len(), cx);
                        ed.replace(copy.text.clone(), w, cx);
                    });
                } else if let Some(d) = t.draft.take() {
                    let _ = d.clear();
                }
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
                t.n = copy;
                t.conflict = None;
                self.review = None;
                if mirrored && merge {
                    self.sync_mirror(w, cx);
                }
                if self.active == index {
                    self.history = None;
                    self.backlinks = None;
                    self.undo_task = None;
                    self.redo_task = None;
                    self.wiki = Default::default();
                }
                self.refresh_after_copy(&original, &destination, cx);
                self.build_graph(true, cx);
                self.refresh(cx);
                self.focus_document(w, cx);
            }
            Err(e) => {
                if let Some(r) = &mut self.review {
                    r.notice = e.clone()
                }
                self.status = e;
            }
        }
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.move_progress.is_some() {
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
            }
            return;
        }
        if self.card_edit_key(e, w, cx) || self.base_edit_key(e, w, cx) {
            return;
        }
        if let Some(m) = &self.manager {
            if !m.name.read(cx).is_composing()
                && matches!(e.keystroke.key.as_str(), "enter" | "escape")
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.manage(
                        if e.keystroke.key == "enter" {
                            Cmd::SaveLayout
                        } else {
                            Cmd::DismissLayouts
                        },
                        w,
                        cx,
                    )
                }
            }
            return;
        }
        if self.picker.is_some() {
            self.picker_key(e, w, cx);
            return;
        }
        if let Some(edit) = &mut self.mark_edit {
            if !edit.items.is_empty()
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
            let action = match k.key.as_str() {
                "escape" => Some(Cmd::Cancel),
                "enter" if r.plan.is_none() && !r.input.read(cx).is_composing() => {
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
                        self.outline_enter(w, cx)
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
        if self.wiki_key(e, w, cx) {
            return;
        }
        if self.wiki.popup.is_none() && self.start_slash(e, w, cx) {
            return;
        }
        let focused = self.q.read(cx).focus_handle(cx).is_focused(w);
        if !focused
            && let Some(view) = &mut self.board
            && k.modifiers.shift
            && matches!(k.key.as_str(), "1" | "!")
        {
            cx.stop_propagation();
            w.prevent_default();
            view.fit();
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
            "enter"
                if focused
                    && !self.q.read(cx).is_composing()
                    && self.q.read(cx).value().as_ref() == self.term =>
            {
                self.paths
                    .iter()
                    .find(|p| !p.ends_with('/'))
                    .cloned()
                    .or_else(|| {
                        self.partial_results
                            .as_ref()?
                            .groups
                            .first()
                            .map(|g| g.path.clone())
                    })
                    .map(Cmd::Open)
            }
            _ => hotkeys::chord(k).and_then(|key| match key.as_str() {
                "Ctrl+Z" if (self.preview() && !focused) || self.live_task_key(false, w, cx) => {
                    Some(Cmd::TaskHistory(false))
                }
                "Ctrl+Y" | "Ctrl+Shift+Z"
                    if (self.preview() && !focused) || self.live_task_key(true, w, cx) =>
                {
                    Some(Cmd::TaskHistory(true))
                }
                _ => hotkeys::resolve(&self.workspace, &key).filter(|c| self.enabled(c)),
            }),
        };
        if matches!(
            action,
            Some(Cmd::Format(_) | Cmd::Lines(_) | Cmd::Table(_) | Cmd::Cells(_))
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
                self.action(c, w, cx)
            }
        }
    }
}
