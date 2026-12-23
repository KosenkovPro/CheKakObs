use super::*;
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
    pending: std::collections::BTreeMap<String, vault::tags::NoteTags>,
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
            pending: Default::default(),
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
#[derive(Clone, Copy)]
enum Tool {
    Tree,
    Sort,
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
        if self.loading {
            self.pending.insert(path.to_owned(), tags);
        } else if self.catalog.update(path, tags) {
            self.rebuild();
        }
    }
    fn rebuild(&mut self) {
        self.rows = self
            .catalog
            .rows(self.tree, self.frequency, &self.collapsed);
    }
    fn fold(&mut self, key: &str) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.into());
        }
        self.rebuild();
    }
}

impl Desk {
    pub(super) fn toggle_tags(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.tags {
            return;
        }
        let close = self.tags.is_some() && self.right && self.graph.is_none();
        if close {
            self.tags = None;
            return;
        }
        self.leave_graph();
        self.right = true;
        self.drafts = None;
        self.trash = None;
        self.history = None;
        self.tags.get_or_insert_with(Panel::default);
        self.scan_tags(cx);
    }
    pub(super) fn scan_tags(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.tags else { return };
        p.cancel.store(true, Ordering::Relaxed);
        p.cancel = Arc::default();
        p.pending.clear();
        p.loading = true;
        p.source = Arc::downgrade(&self.v);
        let cancel = p.cancel.clone();
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            let result = v.tag_catalog(|| cancel.load(Ordering::Relaxed));
            (cancel, result)
        });
        cx.spawn(async move |this, cx| {
            let (flag, Some(catalog)) = job.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.tags
                    && Arc::ptr_eq(&flag, &p.cancel)
                {
                    p.catalog = catalog;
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
        let new = format!("tag:#{name}");
        let mut terms = vec![];
        if toggle {
            let raw = query.value();
            if raw.split_whitespace().all(|t| t.starts_with("tag:")) {
                terms = raw.split_whitespace().map(str::to_owned).collect();
            }
        }
        let old = terms.len();
        terms.retain(|t| {
            t.trim_start_matches("tag:")
                .trim_start_matches('#')
                .to_lowercase()
                != name.to_lowercase()
        });
        if old == terms.len() {
            terms.push(new);
        }
        self.parked_query = None;
        self.search_open = true;
        self.term = terms.join(" ");
        self.q
            .update(cx, |q, cx| q.set_value(self.term.clone(), w, cx));
        self.bookmarks = false;
        self.left = true;
        self.offset = 0;
        self.refresh(cx);
    }

    fn tag_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let Some(p) = &mut self.tags else { return };
        match tool {
            Tool::Tree => p.tree = !p.tree,
            Tool::Sort => p.frequency = !p.frequency,
            Tool::Expand => p.collapsed.clear(),
            Tool::Fold => p.collapsed = p.catalog.branches(),
            Tool::Refresh => {
                self.scan_tags(cx);
                cx.notify();
                return;
            }
            Tool::More => {
                p.limit += 150;
                cx.notify();
                return;
            }
        }
        p.rebuild();
        cx.notify();
    }
    pub(super) fn tag_view(&self, p: &Panel, cx: &Context<Self>) -> impl IntoElement {
        let color = self.selected();
        let button = |id: &'static str, label: &'static str, tool: Tool| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .cursor_pointer()
                .rounded_md()
                .hover(move |d| d.bg(color))
                .child(label)
                .on_click(cx.listener(move |s, _, _, cx| s.tag_tool(tool, cx)))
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
                    .child(self.btn(80103, "×".into(), Cmd::Tags, cx)),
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
                    .when(p.tree, |d| {
                        d.child(button("fold-tags", "Свернуть", Tool::Fold))
                            .child(button("expand-tags", "Раскрыть", Tool::Expand))
                    }),
            );
        if p.loading {
            list = list.child(div().px_2().child("Обновление…"));
        } else if p.rows.is_empty() {
            list = list.child(div().px_2().child("Нет тегов"));
        }
        if p.catalog.skipped != 0 {
            list = list.child(
                div()
                    .px_2()
                    .text_xs()
                    .child(format!("Пропущено файлов · {}", p.catalog.skipped)),
            );
        }
        let selected = self
            .term
            .split_whitespace()
            .filter_map(|s| s.strip_prefix("tag:"))
            .map(|s| s.trim_start_matches('#').to_lowercase())
            .collect::<BTreeSet<_>>();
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
                item = item.child(
                    div()
                        .id(("fold-tag", i))
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .rounded_md()
                        .hover(move |d| d.bg(color))
                        .child(if p.collapsed.contains(&key) {
                            "▸"
                        } else {
                            "▾"
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.tags {
                                p.fold(&key);
                                cx.notify();
                            }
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
            let tip = format!("#{name} · Ctrl+клик для выбора нескольких тегов");
            list = list.child(
                item.child(
                    div()
                        .id(("select-tag", i))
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
                        .hover(move |d| d.bg(color))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        })
                        .child(div().flex_1().min_w_0().truncate().child(title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(self.accent())
                                .child(row.count.to_string()),
                        )
                        .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                            s.select_tag(&name, e.modifiers().control, w, cx)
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
