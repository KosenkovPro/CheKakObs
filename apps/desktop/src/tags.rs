use super::*;
mod filter;
mod layout;
mod mcp;
mod menu;
mod rename;
pub(super) use self::rename::TagEdit;
mod navigation;
pub(crate) use mcp::TagResult;
use std::collections::BTreeSet;
use std::sync::{
    Weak,
    atomic::{AtomicBool, Ordering},
};
use vault::tags::{Catalog, Row};

pub(super) struct Panel {
    pub source: Weak<Vault>,
    cancel: Arc<AtomicBool>,
    pub loading: bool,
    catalog: Catalog,
    exclusions: String,
    watch: Option<Arc<vault::tags::TagWatch>>,
    polling: bool,
    generation: u64,
    written: Arc<BTreeSet<String>>,
    pending: std::collections::BTreeMap<String, vault::tags::NoteTags>,
    main: bool,
    companion: bool,
    primary: View,
    windows: std::collections::HashMap<WindowId, View>,
}
impl std::ops::Deref for Panel {
    type Target = View;
    fn deref(&self) -> &View {
        &self.primary
    }
}

pub(crate) struct View {
    stamp: Arc<()>,
    epoch: u64,
    cursor: Option<usize>,
    pending_position: Option<vault::TagPosition>,
    scroll: ScrollHandle,
    controls: ScrollHandle,
    reveal: std::cell::Cell<bool>,
    filter: filter::Filter,
    reverse: bool,
    pub rows: Vec<Row>,
    collapsed: BTreeSet<String>,
    tree: bool,
    frequency: bool,
    limit: usize,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            source: Weak::new(),
            cancel: Arc::default(),
            loading: false,
            catalog: Catalog::default(),
            exclusions: String::new(),
            watch: None,
            polling: false,
            generation: 0,
            written: Arc::default(),
            pending: Default::default(),
            main: false,
            companion: false,
            primary: Default::default(),
            windows: Default::default(),
        }
    }
}
impl Default for View {
    fn default() -> Self {
        Self {
            stamp: Arc::new(()),
            epoch: 0,
            cursor: None,
            pending_position: None,
            scroll: ScrollHandle::new(),
            controls: ScrollHandle::new(),
            reveal: std::cell::Cell::new(false),
            filter: Default::default(),
            reverse: false,
            rows: vec![],
            collapsed: BTreeSet::new(),
            tree: true,
            frequency: false,
            limit: 150,
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
#[derive(Clone)]
enum Tool {
    Branch(String),
    Subtree(String, bool),
    Select(Option<usize>),
    Tree,
    Sort,
    Reverse,
    Expand,
    Fold,
    Refresh,
    More,
}

impl Panel {
    pub(crate) fn invalidate_paths(&mut self, paths: &BTreeSet<String>) {
        self.generation = self.generation.wrapping_add(1);
        let written = Arc::make_mut(&mut self.written);
        for path in paths {
            self.pending.remove(path);
            written.insert(path.clone());
        }
    }

    pub(super) fn update_note(&mut self, n: &Note) {
        self.update_tags(&n.path, vault::tags::NoteTags::parse(&n.text));
    }
    pub(super) fn update_tags(&mut self, path: &str, tags: vault::tags::NoteTags) {
        self.generation = self.generation.wrapping_add(1);
        if self.loading {
            self.pending.insert(path.to_owned(), tags);
        } else if self.catalog.update(path, tags) {
            self.rebuild();
        }
    }
    fn rebuild(&mut self) {
        if self.main {
            self.primary.rebuild(&self.catalog, self.watch.is_some());
        }
        for view in self.windows.values_mut() {
            view.rebuild(&self.catalog, self.watch.is_some());
        }
    }
    fn view(&self, window: Option<WindowId>) -> Option<&View> {
        match window {
            Some(id) => self.windows.get(&id),
            None => self.main.then_some(&self.primary),
        }
    }
}
impl View {
    fn rebuild(&mut self, catalog: &Catalog, ready: bool) {
        self.stamp = Arc::new(());
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.epoch = NEXT.fetch_add(1, Ordering::Relaxed);
        let key = self
            .cursor
            .and_then(|i| self.rows.get(i))
            .map(|r| r.key.clone());
        self.rows = catalog.filtered_rows(
            self.tree,
            self.frequency,
            self.reverse,
            &self.collapsed,
            &self.filter.query,
        );
        if ready && let Some(position) = self.pending_position.take() {
            self.restore_position(position);
            return;
        }
        let previous = self.cursor;
        self.cursor =
            key.and_then(|key| self.rows.iter().take(self.limit).position(|r| r.key == key));
        self.reveal
            .set(self.cursor.is_some() && (self.reveal.get() || self.cursor != previous));
    }
}

impl Desk {
    pub(crate) fn window_tag_state(&self, id: WindowId) -> Option<vault::WindowTags> {
        self.tags.as_ref()?.windows.get(&id).map(View::snapshot)
    }
    pub(crate) fn main_tag_options(&self) -> (bool, (bool, bool)) {
        if let Some(view) = self.tags.as_ref().and_then(|p| p.view(None)) {
            return (view.tree, (view.frequency, view.reverse));
        }
        self.sidebar
            .saved
            .tags
            .as_ref()
            .map_or((true, (false, false)), |state| {
                (state.tree, (state.frequency, state.reverse))
            })
    }

    pub(crate) fn set_main_tag_options(&mut self, tree: bool, (frequency, reverse): (bool, bool)) {
        if let Some(panel) = self.tags.as_mut().filter(|p| p.main) {
            let view = &mut panel.primary;
            view.tree = tree;
            view.frequency = frequency;
            view.reverse = reverse;
            view.rebuild(&panel.catalog, panel.watch.is_some());
        } else {
            // Keep the deferred filter, cursor and folded branches intact.
            let state = self
                .sidebar
                .saved
                .tags
                .get_or_insert_with(|| View::default().snapshot());
            state.tree = tree;
            state.frequency = frequency;
            state.reverse = reverse;
        }
    }

    pub(crate) fn main_tag_state(&self) -> Option<vault::WindowTags> {
        self.tags.as_ref()?.view(None).map(View::snapshot)
    }
    pub(crate) fn main_tags(&self) -> Option<&Panel> {
        self.tags.as_ref().filter(|p| p.main && !p.companion)
    }
    pub(crate) fn companion_tags(&self) -> bool {
        self.companion_kind() == Some(RightTab::Tags)
    }

    pub(crate) fn focus_tags(
        &self,
        window: Option<WindowId>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(input) = self
            .tags
            .as_ref()
            .and_then(|p| p.view(window))
            .and_then(|v| v.filter.input.as_ref())
        {
            input.update(cx, |q, cx| q.focus(w, cx));
        }
    }

    pub(crate) fn close_tags(&mut self) {
        if self.navigation_inspectors().contains("tags")
            && self.split_inspector()
            && let Some(p) = self.tags.as_mut().filter(|p| p.main)
        {
            // Switching inspectors must not discard the docked filter or its focus.
            p.companion = true;
            return;
        }
        self.release_main_tags();
    }

    fn release_main_tags(&mut self) {
        if let Some(p) = self.tags.as_mut() {
            if p.main {
                self.sidebar.saved.tags = Some(p.primary.snapshot());
            }
            p.main = false;
            p.companion = false;
            p.primary = Default::default();
            if p.windows.is_empty() {
                self.tags = None;
            }
        }
    }
    pub(crate) fn sync_tag_views(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.tags {
            self.tags = None;
            return;
        }
        if self.companion_tags() {
            let p = self.tags.get_or_insert_with(Panel::default);
            if !p.main {
                if let Some(state) = self.sidebar.saved.tags.take() {
                    p.primary.restore(state);
                }
                p.primary.rebuild(&p.catalog, p.watch.is_some());
                p.main = true;
                p.companion = true;
            }
        } else if !self.navigation_inspectors().contains("tags")
            && self.tags.as_ref().is_some_and(|p| p.companion)
        {
            self.release_main_tags();
        }
        if let Some(p) = &mut self.tags {
            p.windows.retain(|id, view| {
                let Some(rail) = self.window_mentions.get_mut(id) else {
                    return false;
                };
                // Keep the filter entity when another docked tab temporarily covers Tags.
                if rail.docked.contains("tags") || rail.visible && rail.kind == RightTab::Tags {
                    return true;
                }
                rail.tags = Some(view.snapshot());
                false
            });
            if !p.main && p.windows.is_empty() {
                self.tags = None;
            }
        }
        for (id, rail) in self.window_mentions.iter_mut().filter(|(_, r)| {
            r.visible && (r.kind == RightTab::Tags || r.companion == Some(RightTab::Tags))
        }) {
            let p = self.tags.get_or_insert_with(Panel::default);
            p.windows.entry(*id).or_insert_with(|| {
                let mut view = View::default();
                if let Some(state) = rail.tags.take() {
                    view.restore(state);
                }
                view.rebuild(&p.catalog, p.watch.is_some());
                view
            });
        }
        if self
            .tags
            .as_ref()
            .is_some_and(|p| !p.source.ptr_eq(&Arc::downgrade(&self.v)))
        {
            self.scan_tags(cx);
        }
    }
    pub(super) fn toggle_tags(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.tags {
            return;
        }
        let close = self.main_tags().is_some() && self.right && self.graph.is_none();
        if close {
            self.close_tags();
            return;
        }
        self.leave_graph();
        self.right = true;
        self.drafts = None;
        self.trash = None;
        self.close_primary_history();
        let p = self.tags.get_or_insert_with(Panel::default);
        if !p.main
            && let Some(state) = self.sidebar.saved.tags.take()
        {
            p.primary.restore(state);
        }
        p.main = true;
        p.companion = false;
        p.primary.rebuild(&p.catalog, p.watch.is_some());
        self.sync_tag_views(cx);
    }
    pub(super) fn scan_tags(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.tags else { return };
        p.cancel.store(true, Ordering::Relaxed);
        p.cancel = Arc::default();
        p.pending.clear();
        p.written = Arc::default();
        p.loading = true;
        p.watch = None;
        p.polling = false;
        p.source = Arc::downgrade(&self.v);
        if p.exclusions != self.workspace.search.excluded {
            p.exclusions.clone_from(&self.workspace.search.excluded);
            p.catalog = Catalog::default();
            p.rebuild();
        }
        let rules = match vault::Exclusions::parse(&p.exclusions) {
            Ok(rules) => rules,
            Err(e) => {
                p.loading = false;
                self.status = e;
                cx.notify();
                return;
            }
        };
        let cancel = p.cancel.clone();
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            let result = v.watched_tags_excluding(rules, || cancel.load(Ordering::Relaxed));
            (cancel, result)
        });
        cx.spawn(async move |this, cx| {
            let (flag, Some((catalog, watch))) = job.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.tags
                    && Arc::ptr_eq(&flag, &p.cancel)
                {
                    p.catalog = catalog;
                    p.watch = Some(Arc::new(watch));
                    for (path, tags) in std::mem::take(&mut p.pending) {
                        p.catalog.update(&path, tags);
                    }
                    p.loading = false;
                    p.rebuild();
                    if !p.written.is_empty() {
                        s.poll_tag_changes(cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn poll_tag_changes(&mut self, cx: &mut Context<Self>) {
        if self.move_progress.is_some()
            || !(self.sidebar_visible() && (self.main_tags().is_some() || self.companion_tags()))
                && !self.window_mentions.values().any(|r| {
                    r.visible && (r.companion == Some(RightTab::Tags) || r.kind == RightTab::Tags)
                })
        {
            return;
        }
        let Some(p) = &mut self.tags else { return };
        if p.loading || p.polling || !p.source.ptr_eq(&Arc::downgrade(&self.v)) {
            return;
        }
        let Some(watch) = p.watch.clone() else { return };
        let generation = p.generation;
        let cancel = p.cancel.clone();
        let v = self.v.clone();
        p.polling = true;
        let written = p.written.clone();
        let job = cx.background_executor().spawn(async move {
            let result =
                watch.refresh_after_writes(&v, &written, || cancel.load(Ordering::Relaxed));
            (cancel, result)
        });
        cx.spawn(async move |this, cx| {
            let (flag, result) = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s.tags.as_mut().filter(|p| Arc::ptr_eq(&p.cancel, &flag)) else {
                    return;
                };
                p.polling = false;
                // A local edit or rescan supersedes this entire comparison.
                if generation != p.generation || !p.source.ptr_eq(&Arc::downgrade(&s.v)) {
                    return;
                }
                if let Some(delta) = result {
                    p.written = Arc::default();
                    let (next, changed) = delta.apply(&mut p.catalog);
                    p.watch = Some(Arc::new(next));
                    if changed {
                        p.rebuild();
                        cx.notify()
                    }
                }
            });
        })
        .detach()
    }

    pub(super) fn select_tag(
        &mut self,
        name: &str,
        toggle: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_panel_tag(name, toggle, false, w, cx)
    }

    fn tag_bookmarks(&self) -> Option<std::rc::Rc<bookmarks::Rows>> {
        (self.workspace.bookmarks_enabled && self.workspace.search_enabled)
            .then(|| self.visible_marks())
    }

    fn bookmark_tag(
        &mut self,
        name: &str,
        exact: bool,
        stamp: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, &'static str> {
        let snapshot = self
            .tag_bookmarks()
            .filter(|s| s.stamp() == stamp)
            .ok_or("Tag bookmarks changed. Refresh desktop_tags")?;
        if self.mark_edit.is_some()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
        {
            return Err("Finish the current operation first");
        }
        let mut target = vault::Bookmark::Search {
            term: tag_query("", name, false, exact),
            case_sensitive: false,
        };
        if !self.workspace.targets.contains(&target)
            && let Some(saved) = snapshot.tag_search(&name.to_lowercase(), exact)
        {
            target = vault::Bookmark::Search {
                term: saved.to_owned(),
                case_sensitive: false,
            };
        }
        self.place_marks(vec![vault::MarkItem::Target(target)], w, cx);
        self.mark_edit
            .as_ref()
            .filter(|edit| edit.window == w.window_handle())
            .map(|edit| edit.key.is_some())
            .ok_or("Could not open bookmark form")
    }

    pub(crate) fn select_panel_tag(
        &mut self,
        name: &str,
        toggle: bool,
        exact: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.search_enabled {
            self.status = "Поиск выключен".into();
            cx.notify();
            return;
        }
        let query = self.q.read(cx);
        if query.is_composing() {
            return;
        }
        let term = tag_query(&query.value(), name, toggle, exact);
        self.parked_query = None;
        self.search_open = true;
        self.term = term;
        self.q
            .update(cx, |q, cx| q.set_value(self.term.clone(), w, cx));
        self.bookmarks = false;
        self.left = true;
        self.offset = 0;
        self.refresh(cx);
    }

    pub(crate) fn tag_current(&self, window: Option<WindowId>, stamp: &Arc<()>) -> bool {
        self.workspace.tags
            && self.tags.as_ref().is_some_and(|p| {
                p.source.ptr_eq(&Arc::downgrade(&self.v))
                    && p.view(window).is_some_and(|v| Arc::ptr_eq(&v.stamp, stamp))
            })
            && match window {
                None => {
                    self.sidebar_visible() && (self.main_tags().is_some() || self.companion_tags())
                }
                Some(id) => self.window_mentions.get(&id).is_some_and(|r| {
                    r.visible && (r.kind == RightTab::Tags || r.companion == Some(RightTab::Tags))
                }),
            }
    }
    fn tag_tool(
        &mut self,
        window: Option<WindowId>,
        stamp: &Arc<()>,
        tool: Tool,
        cx: &mut Context<Self>,
    ) {
        if !self.tag_current(window, stamp) {
            return;
        }
        if matches!(tool, Tool::Refresh) {
            self.scan_tags(cx);
            cx.notify();
            return;
        }
        let Some(panel) = &mut self.tags else {
            return;
        };
        let p = match window {
            None => &mut panel.primary,
            Some(id) => {
                let Some(v) = panel.windows.get_mut(&id) else {
                    return;
                };
                v
            }
        };
        match tool {
            Tool::Select(choice) => {
                if let Some(i) = choice {
                    if i >= p.rows.len() || i >= p.limit.saturating_add(150) {
                        return;
                    }
                    if i >= p.limit {
                        p.limit += 150;
                    }
                }
                p.pending_position = None;
                p.cursor = choice;
                p.reveal.set(choice.is_some());
                cx.notify();
                return;
            }
            Tool::Tree => p.tree = !p.tree,
            Tool::Sort => p.frequency = !p.frequency,
            Tool::Reverse => p.reverse = !p.reverse,
            Tool::Expand => p.collapsed.clear(),
            Tool::Fold => p.collapsed = panel.catalog.branches(),
            Tool::Subtree(key, fold) => {
                let inside = |candidate: &str| {
                    candidate == key
                        || candidate
                            .strip_prefix(&key)
                            .is_some_and(|tail| tail.starts_with('/'))
                };
                if fold {
                    p.collapsed
                        .extend(panel.catalog.branches().into_iter().filter(|k| inside(k)));
                } else {
                    p.collapsed.retain(|k| !inside(k));
                }
            }
            Tool::Branch(key) => {
                if !p.collapsed.remove(&key) {
                    p.collapsed.insert(key);
                }
            }
            Tool::Refresh => return,
            Tool::More => {
                p.limit += 150;
                cx.notify();
                return;
            }
        }
        p.rebuild(&panel.catalog, panel.watch.is_some());
        cx.notify();
    }
    pub(super) fn tag_view(
        &self,
        panel: &Panel,
        window: Option<WindowId>,
        term: &str,
        cx: &Context<Self>,
    ) -> Div {
        let l = self.appearance.language;
        let style = crate::tree_style::Style::new(self);
        let Some(p) = panel.view(window) else {
            return div().child(l.text("Обновление…", "Updating…"));
        };
        let hover = self.chrome_hover();
        let button = |id: &'static str, label: &'static str, tool: Tool| {
            let stamp = p.stamp.clone();
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(match tool {
                    Tool::Refresh => l.text("Обновить теги", "Refresh tags"),
                    Tool::Reverse => {
                        l.text("Изменить направление сортировки", "Reverse sort order")
                    }
                    Tool::Tree => l.text(
                        "Переключить дерево и список",
                        "Switch between tree and list",
                    ),
                    Tool::Sort => l.text("Сменить поле сортировки", "Change sort field"),
                    _ => label,
                })
                .px_2()
                .py_1()
                .cursor_pointer()
                .rounded_md()
                .hover(move |d| d.bg(hover))
                .child(label)
                .on_click(
                    cx.listener(move |s, _, _, cx| s.tag_tool(window, &stamp, tool.clone(), cx)),
                )
        };
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().px_2().text_xs().child(l.text("ТЕГИ", "TAGS")))
                    .child(button("reload-tags", "↻", Tool::Refresh))
                    .when(window.is_none() && !panel.companion, |d| {
                        d.child(self.btn(80103, "×".into(), Cmd::Tags, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .text_xs()
                    .child(button(
                        "tree-tags",
                        if p.tree {
                            l.text("Дерево", "Tree")
                        } else {
                            l.text("Список", "List")
                        },
                        Tool::Tree,
                    ))
                    .child(button(
                        "sort-tags",
                        if p.frequency {
                            l.text("По частоте", "By count")
                        } else {
                            l.text("По имени", "By name")
                        },
                        Tool::Sort,
                    ))
                    .child(button(
                        "reverse-tags",
                        if p.frequency != p.reverse {
                            "↓"
                        } else {
                            "↑"
                        },
                        Tool::Reverse,
                    ))
                    .when(p.tree, |d| {
                        d.child(button(
                            "fold-tags",
                            l.text("Свернуть", "Collapse"),
                            Tool::Fold,
                        ))
                        .child(button(
                            "expand-tags",
                            l.text("Раскрыть", "Expand"),
                            Tool::Expand,
                        ))
                    }),
            );
        list = list.child(self.tag_edit_controls(window, cx));
        if let Some(q) = &p.filter.input {
            list = list.child(div().px_2().child(Input::new(q).cleanable(true)));
        }
        let controls = div()
            .id("tag-controls")
            .track_scroll(&p.controls)
            .flex_none()
            .max_h(relative(0.55))
            .overflow_y_scroll()
            .child(list);
        let mut list = div()
            .id("tag-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&p.scroll);
        if panel.loading {
            list = list.child(div().px_2().child(l.text("Обновление…", "Updating…")));
        } else if p.rows.is_empty() {
            list = list.child(div().px_2().child(if p.filter.query.is_empty() {
                l.text("Нет тегов", "No tags")
            } else {
                l.text("Ничего не найдено", "No results")
            }));
        }
        if panel.catalog.skipped != 0 {
            list = list.child(div().px_2().text_xs().child(format!(
                "{} · {}",
                l.text("Пропущено файлов", "Skipped files"),
                panel.catalog.skipped
            )));
        }
        let selected = selected_tags(term);
        let marks = self.tag_bookmarks();
        for (i, row) in p.rows.iter().take(p.limit).enumerate() {
            let name = row.name.clone();
            let key = row.key.clone();
            let title = if p.tree {
                name.rsplit('/').next().unwrap_or(&name).to_owned()
            } else {
                name.clone()
            };
            let cursor = p.cursor == Some(i);
            let mut item = style.row_frame(
                div().id(("tag-row", i)),
                row.depth,
                row.branch,
                selected.contains_key(&row.key),
                false,
                cursor,
            );
            if row.branch {
                let stamp = p.stamp.clone();
                item = item.child(
                    div()
                        .id(("fold-tag", i))
                        .role(Role::Button)
                        .aria_label(format!(
                            "{} #{}",
                            if p.collapsed.contains(&key) {
                                l.text("Раскрыть", "Expand")
                            } else {
                                l.text("Свернуть", "Collapse")
                            },
                            name
                        ))
                        .flex_none()
                        .w(px(18.))
                        .h_full()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .child(style.tag_icon(p.collapsed.contains(&key)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.tag_tool(window, &stamp, Tool::Branch(key.clone()), cx)
                        })),
                );
            } else {
                item = item.child(
                    div()
                        .w(px(18.))
                        .flex_none()
                        .text_center()
                        .text_color(self.accent())
                        .child("#"),
                );
            }
            let stamp = p.stamp.clone();
            let modifier = if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl"
            };
            let saved = marks.as_ref().and_then(|m| {
                match (
                    m.tag_search(&row.key, false).is_some(),
                    m.tag_search(&row.key, true).is_some(),
                ) {
                    (true, true) => {
                        Some(l.text("В закладках оба поиска", "Both searches bookmarked"))
                    }
                    (true, false) => {
                        Some(l.text("В закладках поиск по ветке", "Branch search bookmarked"))
                    }
                    (false, true) => {
                        Some(l.text("В закладках поиск по тегу", "Exact tag search bookmarked"))
                    }
                    _ => None,
                }
            });
            let mut tip = format!(
                "#{name} · {} {} · {} {}\nShift+{} · {modifier}+{}",
                l.text("Только тег", "Direct"),
                row.direct_count,
                l.text("С вложенными", "Including subtags"),
                row.branch_count,
                l.text(
                    "клик или Shift+Enter для поиска без вложенных тегов",
                    "click or Shift+Enter to exclude subtags"
                ),
                l.text(
                    "клик для выбора нескольких тегов",
                    "click to select multiple tags"
                )
            );
            if let Some(label) = saved {
                tip.push('\n');
                tip.push_str(label);
            }
            let item = item.child(
                div()
                    .id(("select-tag", i))
                    .role(Role::Button)
                    .aria_label(tip.clone())
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .h_full()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .when(saved.is_some(), |el| {
                        el.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(self.accent())
                                .child("★"),
                        )
                    })
                    .when(selected.get(&row.key) == Some(&true), |el| {
                        el.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(self.accent())
                                .child("="),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(self.muted_text())
                            .child(row.count.to_string()),
                    )
                    .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                        if !s.tag_current(window, &stamp) {
                            return;
                        }
                        let toggle = e.modifiers().control || e.modifiers().platform;
                        if let Some(id) = window {
                            if id == w.window_handle().window_id() {
                                s.defer_tag_search(
                                    &name,
                                    toggle,
                                    e.modifiers().shift,
                                    stamp.clone(),
                                    w,
                                    cx,
                                );
                            }
                        } else {
                            s.select_panel_tag(&name, toggle, e.modifiers().shift, w, cx)
                        }
                    })),
            );
            let target = menu::Target {
                desk: cx.weak_entity(),
                window,
                stamp: p.stamp.clone(),
                index: i,
            };
            let item = self.tag_drop_row(item, target.clone(), &row.name, cx);
            let row = div()
                .flex_none()
                .child(item.context_menu(move |menu, w, cx| target.build(menu, w, cx)));
            list = list.child(if cursor && p.reveal.replace(false) {
                outline::reveal_row(row, &p.scroll)
            } else {
                row
            });
        }
        if p.limit < p.rows.len() {
            list = list.child(button(
                "more-tags",
                l.text("Ещё теги", "More tags"),
                Tool::More,
            ));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(controls)
            .child(list)
    }
}

pub(crate) fn exact_pattern(name: &str) -> String {
    regex::escape(name).replace('/', "\\/")
}

// Decode only the anchored literal generated by this panel. An arbitrary
// regular expression must never be treated as a tag name when toggling.
pub(super) fn tag_term(term: &str) -> Option<(String, bool)> {
    let value = term.strip_prefix("tag:")?;
    if let Some(body) = value.strip_prefix("/^").and_then(|s| s.strip_suffix("$/")) {
        let name = body.replace('\\', "");
        if vault::tags::property_tag("tags", &name)? != name {
            return None;
        }
        return (exact_pattern(&name) == body).then(|| (name.to_lowercase(), true));
    }
    let name = vault::tags::property_tag("tags", value)?;
    Some((name.to_lowercase(), false))
}

fn selected_tags(term: &str) -> std::collections::BTreeMap<String, bool> {
    term.split_whitespace().filter_map(tag_term).collect()
}

pub(crate) fn tag_query(raw: &str, name: &str, toggle: bool, exact: bool) -> String {
    let new = if exact {
        format!("tag:/^{}$/", exact_pattern(name))
    } else {
        format!("tag:#{name}")
    };
    if !toggle || !raw.split_whitespace().all(|t| t.starts_with("tag:")) {
        return new;
    }
    let key = name.to_lowercase();
    let mut matched = false;
    let mut terms = Vec::new();
    for term in raw.split_whitespace() {
        if let Some((old, scope)) = tag_term(term)
            && old == key
        {
            matched |= scope == exact;
        } else {
            terms.push(term);
        }
    }
    // Changing the scope replaces just this tag. Repeating it deselects it.
    if !matched {
        terms.push(&new);
    }
    terms.join(" ")
}
