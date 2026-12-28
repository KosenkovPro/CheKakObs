use super::*;
mod filter;
mod mcp;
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
    watch: Option<Arc<vault::tags::TagWatch>>,
    polling: bool,
    generation: u64,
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
            watch: None,
            polling: false,
            generation: 0,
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
    Tree,
    Sort,
    Reverse,
    Expand,
    Fold,
    Refresh,
    More,
}

impl Panel {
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
            self.primary.rebuild(&self.catalog);
        }
        for view in self.windows.values_mut() {
            view.rebuild(&self.catalog);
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
    pub(crate) fn snapshot(&self) -> vault::WindowTags {
        let mut bytes = 0;
        let collapsed = self
            .filter
            .saved
            .as_ref()
            .map_or(&self.collapsed, |s| &s.0)
            .iter()
            .filter(|s| !s.is_empty() && vault::WindowPanel::filter_valid(s))
            .take(4096)
            .take_while(|s| {
                bytes += s.len();
                bytes <= vault::WindowTags::MAX_BYTES
            })
            .cloned()
            .collect();
        vault::WindowTags {
            tree: self.tree,
            frequency: self.frequency,
            reverse: self.reverse,
            limit: self
                .filter
                .saved
                .as_ref()
                .map_or(self.limit, |s| s.1)
                .min(vault::OutlineState::MAX_ROWS),
            collapsed,
        }
    }
    fn restore(&mut self, state: vault::WindowTags) {
        self.tree = state.tree;
        self.frequency = state.frequency;
        self.reverse = state.reverse;
        self.limit = state.limit;
        self.collapsed = state.collapsed.into_iter().collect();
    }
    fn rebuild(&mut self, catalog: &Catalog) {
        self.stamp = Arc::new(());
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.epoch = NEXT.fetch_add(1, Ordering::Relaxed);
        self.rows = catalog.filtered_rows(
            self.tree,
            self.frequency,
            self.reverse,
            &self.collapsed,
            &self.filter.query,
        );
    }
}

impl Desk {
    pub(crate) fn window_tag_state(&self, id: WindowId) -> Option<vault::WindowTags> {
        self.tags.as_ref()?.windows.get(&id).map(View::snapshot)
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

    pub(crate) fn focus_tags(&self, window: Option<WindowId>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.tags.as_ref().and_then(|p| p.view(window))
            .and_then(|v| v.filter.input.as_ref()) {
            input.update(cx, |q, cx| q.focus(w, cx));
        }
    }

    pub(crate) fn close_tags(&mut self) {
        if self.workspace.navigation_inspectors.contains("tags") && self.split_inspector()
            && let Some(p) = self.tags.as_mut().filter(|p| p.main) {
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
                p.primary.rebuild(&p.catalog);
                p.main = true;
                p.companion = true;
            }
        } else if !self.workspace.navigation_inspectors.contains("tags")
            && self.tags.as_ref().is_some_and(|p| p.companion) {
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
        for (id, rail) in self
            .window_mentions
            .iter_mut()
            .filter(|(_, r)| r.visible && (r.kind == RightTab::Tags || r.companion == Some(RightTab::Tags)))
        {
            let p = self.tags.get_or_insert_with(Panel::default);
            p.windows.entry(*id).or_insert_with(|| {
                let mut view = View::default();
                if let Some(state) = rail.tags.take() {
                    view.restore(state);
                }
                view.rebuild(&p.catalog);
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
        p.primary.rebuild(&p.catalog);
        self.sync_tag_views(cx);
    }
    pub(super) fn scan_tags(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.tags else { return };
        p.cancel.store(true, Ordering::Relaxed);
        p.cancel = Arc::default();
        p.pending.clear();
        p.loading = true;
        p.watch = None;
        p.polling = false;
        p.source = Arc::downgrade(&self.v);
        let cancel = p.cancel.clone();
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            let result = v.watched_tags(|| cancel.load(Ordering::Relaxed));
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
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn poll_tag_changes(&mut self, cx: &mut Context<Self>) {
        if self.move_progress.is_some()
            || !(self.sidebar_visible() && (self.main_tags().is_some() || self.companion_tags()))
                && !self.window_mentions.values().any(|r| r.visible && (r.companion == Some(RightTab::Tags) || r.kind == RightTab::Tags))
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
        let job = cx.background_executor().spawn(async move {
            let result = watch.refresh(&v, || cancel.load(Ordering::Relaxed));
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
        if !self.workspace.search_enabled {
            self.status = "Поиск выключен".into();
            cx.notify();
            return;
        }
        let query = self.q.read(cx);
        if query.is_composing() {
            return;
        }
        let term = tag_query(&query.value(), name, toggle);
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
                None => self.sidebar_visible() && (self.main_tags().is_some() || self.companion_tags()),
                Some(id) => self
                    .window_mentions
                    .get(&id)
                    .is_some_and(|r| r.visible && (r.kind == RightTab::Tags || r.companion == Some(RightTab::Tags))),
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
            Tool::Tree => p.tree = !p.tree,
            Tool::Sort => p.frequency = !p.frequency,
            Tool::Reverse => p.reverse = !p.reverse,
            Tool::Expand => p.collapsed.clear(),
            Tool::Fold => p.collapsed = panel.catalog.branches(),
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
        p.rebuild(&panel.catalog);
        cx.notify();
    }
    pub(super) fn tag_view(
        &self,
        panel: &Panel,
        window: Option<WindowId>,
        term: &str,
        cx: &Context<Self>,
    ) -> Div {
        let Some(p) = panel.view(window) else {
            return div().child("Обновление…");
        };
        let color = self.panel_active();
        let hover = self.chrome_hover();
        let button = |id: &'static str, label: &'static str, tool: Tool| {
            let stamp = p.stamp.clone();
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(match tool {
                    Tool::Refresh => "Обновить теги",
                    Tool::Reverse => "Изменить направление сортировки",
                    Tool::Tree => "Переключить дерево и список",
                    Tool::Sort => "Сменить поле сортировки",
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
                    .child(div().px_2().text_xs().child("ТЕГИ"))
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
                            "Дерево"
                        } else {
                            "Список"
                        },
                        Tool::Tree,
                    ))
                    .child(button(
                        "sort-tags",
                        if p.frequency {
                            "По частоте"
                        } else {
                            "По имени"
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
                        d.child(button("fold-tags", "Свернуть", Tool::Fold))
                            .child(button("expand-tags", "Раскрыть", Tool::Expand))
                    }),
            );
        if let Some(q) = &p.filter.input {
            list = list.child(div().px_2().child(Input::new(q).cleanable(true)));
        }
        if panel.loading {
            list = list.child(div().px_2().child("Обновление…"));
        } else if p.rows.is_empty() {
            list = list.child(div().px_2().child(if p.filter.query.is_empty() {
                "Нет тегов"
            } else {
                "Ничего не найдено"
            }));
        }
        if panel.catalog.skipped != 0 {
            list = list.child(
                div()
                    .px_2()
                    .text_xs()
                    .child(format!("Пропущено файлов · {}", panel.catalog.skipped)),
            );
        }
        let selected = selected_tags(term);
        for (i, row) in p.rows.iter().take(p.limit).enumerate() {
            let name = row.name.clone();
            let key = row.key.clone();
            let title = if p.tree {
                name.rsplit('/').next().unwrap_or(&name).to_owned()
            } else {
                name.clone()
            };
            let mut item = div()
                .flex()
                .items_center()
                .pl(px(12. * row.depth.min(6) as f32));
            if row.branch {
                let stamp = p.stamp.clone();
                item = item.child(
                    div()
                        .id(("fold-tag", i))
                        .role(Role::Button)
                        .aria_label(format!(
                            "{} #{}",
                            if p.collapsed.contains(&key) {
                                "Раскрыть"
                            } else {
                                "Свернуть"
                            },
                            name
                        ))
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .rounded_md()
                        .hover(move |d| d.bg(hover))
                        .child(if p.collapsed.contains(&key) {
                            "▸"
                        } else {
                            "▾"
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.tag_tool(window, &stamp, Tool::Branch(key.clone()), cx)
                        })),
                );
            } else {
                item = item.child(
                    div()
                        .w(px(23.))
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
            let tip = format!("#{name} · {modifier}+клик для выбора нескольких тегов");
            list = list.child(
                item.child(
                    div()
                        .id(("select-tag", i))
                        .role(Role::Button)
                        .aria_label(format!("#{} · {}", name, row.count))
                        .flex()
                        .items_center()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .py_1()
                        .px_2()
                        .rounded_md()
                        .when(selected.contains(&row.key), |d| d.bg(color))
                        .when(!selected.contains(&row.key), |d| {
                            d.hover(move |d| d.bg(hover))
                        })
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        })
                        .child(div().flex_1().min_w_0().truncate().child(title))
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
                                    s.defer_tag_search(&name, toggle, stamp.clone(), w, cx);
                                }
                            } else {
                                s.select_tag(&name, toggle, w, cx)
                            }
                        })),
                ),
            );
        }
        if p.limit < p.rows.len() {
            list = list.child(button("more-tags", "Ещё теги", Tool::More));
        }
        list
    }
}

fn selected_tags(term: &str) -> BTreeSet<String> {
    term.split_whitespace()
        .filter_map(|s| s.strip_prefix("tag:"))
        .map(|s| s.trim_start_matches('#').to_lowercase())
        .collect()
}

pub(crate) fn tag_query(raw: &str, name: &str, toggle: bool) -> String {
    let new = format!("tag:#{name}");
    let mut terms = vec![];
    if toggle && raw.split_whitespace().all(|t| t.starts_with("tag:")) {
        terms = raw.split_whitespace().map(str::to_owned).collect();
    }
    let key = name.to_lowercase();
    let old = terms.len();
    terms.retain(|t| {
        t.trim_start_matches("tag:")
            .trim_start_matches('#')
            .to_lowercase()
            != key
    });
    if old == terms.len() {
        terms.push(new);
    }
    terms.join(" ")
}
