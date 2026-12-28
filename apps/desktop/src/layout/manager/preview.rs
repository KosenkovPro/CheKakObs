use super::*;
use std::collections::BTreeMap;

pub(super) struct Document<'a> {
    pub page: Option<(usize, web::RestorePage)>,
    pub kind: &'static str,
    pub path: &'a str,
    pub indexed: bool,
    pub groups: Vec<usize>,
    pub detached: bool,
    pub detail: String,
}

fn page_detail(page: &vault::PageState) -> String {
    let mut label = page.video_time.as_ref().map_or_else(|| "Веб".to_owned(), |t| format!("Видео{t}"));
    if page.pinned { label.push_str(" · закреплена"); }
    if page.selected { label.push_str(" · выбрана"); }
    label
}

fn paths(data: &Layout) -> impl Iterator<Item = &str> {
    data.tabs
        .iter()
        .map(|t| t.path.as_str())
        .chain(data.mirror_sources.keys().map(String::as_str))
        .chain(data.boards.iter().map(|t| t.path.as_str()))
        .chain(data.bases.iter().map(|t| t.path.as_str()))
        .chain(data.pdfs.iter().map(|t| t.path.as_str()))
        .chain(data.media_windows.keys().map(String::as_str))
}
pub(super) fn matches(name: &str, data: &Layout, q: &str) -> bool {
    q.is_empty()
        || name.to_lowercase().contains(q)
        || paths(data).any(|p| p.to_lowercase().contains(q))
        || data.pages.iter().any(|page| page.target.to_lowercase().contains(q))
        || graphs(data).any(|g| {
            g.state
                .options
                .local
                .as_ref()
                .is_some_and(|p| p.to_lowercase().contains(q))
                || g.state.options.query.to_lowercase().contains(q)
        })
}
pub(super) struct GraphPreview<'a> {
    pub state: &'a vault::GraphState,
    pub window: Option<usize>,
    tab: Option<usize>,
    visible: bool,
    group: Option<usize>,
    panel: bool,
    placement: Option<&'a vault::Placement>,
}

pub(super) fn graphs(data: &Layout) -> impl Iterator<Item = GraphPreview<'_>> {
    let group = data.graph_group.unwrap_or_else(|| data.active_group());
    let primary = data.graph_slot.unwrap_or(0).min(data.extra_graphs.len());
    let extras = || {
        data.extra_graphs
            .iter()
            .enumerate()
            .map(move |(i, (owner, state))| GraphPreview {
                state,
                window: None,
                group: Some(*owner),
                tab: Some(i + 1 + usize::from(i >= primary)),
                visible: data.peer_graphs.contains(&(i + 1)),
                panel: false,
                placement: None,
            })
    };
    extras()
        .take(primary)
        .chain(data.graph.iter().map(move |state| GraphPreview {
            state,
            window: None,
            group: Some(group),
            tab: Some(primary + 1),
            visible: state.active || data.peer_graphs.contains(&0),
            panel: data.right && state.active,
            placement: None,
        }))
        .chain(extras().skip(primary))
        .chain(
            data.graph_windows
                .iter()
                .enumerate()
                .map(|(i, item)| GraphPreview {
                    state: &item.graph,
                    window: Some(i + 1),
                    tab: None,
                    visible: true,
                    group: None,
                    panel: item.panel,
                    placement: item.placement.as_ref(),
                }),
        )
}

impl GraphPreview<'_> {
    pub fn detail(&self) -> String {
        let options = &self.state.options;
        let mut line = match self.window {
            Some(n) => format!("Граф · отдельное окно {n}"),
            None => format!(
                "Граф · группа {} · вкладка {}{}",
                self.group.unwrap_or(1),
                self.tab.unwrap_or(1),
                if self.state.active {
                    " · активна"
                } else if self.visible {
                    " · видна"
                } else {
                    " · в фоне"
                }
            ),
        };
        if self.state.tab_pinned {
            line.push_str(" · вкладка закреплена");
        }
        if let Some(path) = &options.local {
            line.push_str(&format!(" · {path} · глубина {}", options.depth));
            if self.state.follow_note {
                match self.state.follow_editor {
                    None => line.push_str(" · активное окно"),
                    Some(0) => line.push_str(" · главное окно"),
                    Some(slot) => line.push_str(&format!(" · окно редактора в раскладке №{slot}")),
                }
            }
        } else {
            line.push_str(" · глобальный");
        }
        if !options.query.is_empty() {
            line.push_str(&format!(" · фильтр «{}»", options.query));
        }
        line.push_str(&format!(
            " · {:.0}% · закреплено {} · панель {}",
            self.state.zoom * 100.,
            options.pins.len(),
            if self.panel {
                "открыта"
            } else {
                "скрыта"
            }
        ));
        line
    }

    fn differences(&self, other: &Self) -> String {
        let (a, b) = (self.state, other.state);
        let (x, y) = (&a.options, &b.options);
        let fields = [
            (
                a.follow_note != b.follow_note || a.follow_editor != b.follow_editor,
                "следование за заметкой",
            ),
            (self.placement != other.placement, "положение окна"),
            (
                self.panel != other.panel || a.sections != b.sections,
                "панель",
            ),
            (
                self.group != other.group || a.active != b.active || self.visible != other.visible,
                "вкладка",
            ),
            (a.tab_pinned != b.tab_pinned, "закрепление вкладки"),
            (a.pan != b.pan || a.zoom != b.zoom, "область просмотра"),
            (x.pins != y.pins, "закрепления"),
            (
                a.groups != b.groups || a.colors != b.colors,
                "цветовые группы",
            ),
            (
                (a.arrows, a.radius, a.thickness, a.fade)
                    != (b.arrows, b.radius, b.thickness, b.fade),
                "отображение",
            ),
            (
                (x.center, x.repel, x.strength, x.distance)
                    != (y.center, y.repel, y.strength, y.distance),
                "силы",
            ),
            (
                (&x.local, x.depth, x.incoming, x.outgoing, x.neighbor_links)
                    != (&y.local, y.depth, y.incoming, y.outgoing, y.neighbor_links),
                "локальные связи",
            ),
            (
                (&x.query, x.tags, x.attachments, x.existing_only, x.orphans)
                    != (&y.query, y.tags, y.attachments, y.existing_only, y.orphans),
                "фильтры",
            ),
        ];
        fields
            .into_iter()
            .filter_map(|(changed, label)| changed.then_some(label))
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn record(&self) -> serde_json::Value {
        serde_json::json!({"windowIndex":self.window,"tabIndex":self.tab,"visible":self.visible,"detached":self.window.is_some(),"visualGroup":self.group,
            "panel":self.panel,"placement":self.placement,"state":self.state})
    }
}

pub(super) fn linked_panels(data: &Layout) -> BTreeMap<&str, String> {
    let order = data.grid.as_ref().map_or_else(
        || vec![0, 1],
        |grid| crate::grid::visual_slots(&grid.branches),
    );
    let windows = data
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, t)| t.detached)
        .map(|(i, t)| (t.path.as_str(), t.window_tab.unwrap_or(i)))
        .collect::<BTreeMap<_, _>>();
    let mut selected = std::collections::BTreeSet::new();
    data.linked_backlinks
        .iter()
        .rev()
        .map(|path| {
            let group = data
                .linked_slots
                .get(path)
                .and_then(|slot| order.iter().position(|v| v == slot))
                .map(|i| i + 1);
            let anchor = data.linked_windows.get(path);
            let window = anchor.and_then(|p| windows.get(p.as_str()).copied());
            let mut detail = if let Some(name) = anchor {
                format!("окно редактора «{name}»")
            } else if let Some(n) = group {
                format!("группа {n}")
            } else {
                "справа".to_owned()
            };
            if selected.insert((group, window)) {
                detail.push_str(" · выбрана");
            }
            if let Some(size) = data.linked_sizes.get(path) {
                if let Some(w) = size.width {
                    detail.push_str(&format!(" · ширина справа {w} пкс"));
                }
                for (name, value) in [
                    ("в группе", size.group_height),
                    ("в окне", size.window_height),
                ] {
                    if let Some(h) = value {
                        detail.push_str(&format!(" · высота {name} {:.1}%", f32::from(h) / 10.));
                    }
                }
            }
            (path.as_str(), detail)
        })
        .collect()
}

#[derive(PartialEq)]
pub(super) enum Change {
    Linked {
        added: bool,
        path: String,
        detail: String,
    },
    Path(bool, String),
    Page { added: bool, slot: usize, state: vault::PageState, detail: String },
    Graph {
        window: Option<usize>,
        tab: Option<usize>,
        added: bool,
        detail: String,
        digest: String,
    },
}

impl Change {
    pub fn caption(&self) -> String {
        let (added, text) = match self {
            Self::Path(added, path) => (added, path),
            Self::Page { added, detail, .. } | Self::Linked { added, detail, .. } | Self::Graph { added, detail, .. } => {
                (added, detail)
            }
        };
        format!("{} {text}", if *added { "+" } else { "−" })
    }
}

pub(super) fn changes(before: &Layout, after: &Layout) -> Vec<Change> {
    let old = paths(before).collect::<std::collections::BTreeSet<_>>();
    let new = paths(after).collect::<std::collections::BTreeSet<_>>();
    let mut result: Vec<_> = old
        .difference(&new)
        .map(|p| Change::Path(false, (*p).to_owned()))
        .chain(
            new.difference(&old)
                .map(|p| Change::Path(true, (*p).to_owned())),
        )
        .collect();
    for (added, current, other) in [(false, before, after), (true, after, before)] {
        for (index, page) in current.pages.iter().enumerate() {
            if other.pages.get(index) == Some(page) { continue; }
            let slot = index + 1;
            let detail = format!("{} · группа {} · вкладка {slot} · {}", page_detail(page), page.group, page.target);
            result.push(Change::Page {added, slot, state:page.clone(), detail});
        }
    }
    let old_panels = linked_panels(before);
    let new_panels = linked_panels(after);
    for (added, current, other) in [
        (false, &old_panels, &new_panels),
        (true, &new_panels, &old_panels),
    ] {
        for (&path, detail) in current {
            if other.get(path) != Some(detail) {
                result.push(Change::Linked {
                    added,
                    path: path.to_owned(),
                    detail: format!("Обратные ссылки · {path} · {detail}"),
                });
            }
        }
    }
    let mut slots = BTreeMap::new();
    for graph in graphs(before) {
        slots.insert((graph.window, graph.tab), (Some(graph), None));
    }
    for graph in graphs(after) {
        let slot = (graph.window, graph.tab);
        slots.entry(slot).or_default().1 = Some(graph);
    }
    for ((window, tab), (old, new)) in slots {
        if let (Some(a), Some(b)) = (&old, &new)
            && a.state == b.state
            && a.visible == b.visible
            && a.panel == b.panel
            && a.group == b.group
            && a.placement == b.placement
        {
            continue;
        }
        let fields = old
            .as_ref()
            .zip(new.as_ref())
            .map(|(a, b)| a.differences(b));
        for (added, graph) in [(false, old), (true, new)] {
            if let Some(graph) = graph {
                result.push(Change::Graph {
                    window,
                    tab,
                    added,
                    detail: match &fields {
                        Some(fields) => format!("Изменено ({fields}) · {}", graph.detail()),
                        None => graph.detail(),
                    },
                    digest: crate::mcp_session::digest_hex(&graph.record().to_string()),
                });
            }
        }
    }
    result
}

pub(super) fn groups(data: &Layout) -> impl Iterator<Item = &vault::Split> {
    data.split.iter().chain(
        data.grid
            .iter()
            .flat_map(|grid| grid.branches.iter().map(|(_, g)| g)),
    )
}

impl Desk {
    pub(super) fn graph_indexed(&self, graph: &GraphPreview<'_>) -> bool {
        graph
            .state
            .options
            .local
            .as_ref()
            .is_none_or(|p| self.v.contains_note(p))
    }

    pub(super) fn layout_documents<'a>(&self, data: &'a Layout) -> Vec<Document<'a>> {
        let mut membership: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut add = |path: &'a str, index: usize| {
            let list = membership.entry(path).or_default();
            if list.last() != Some(&index) {
                list.push(index)
            }
        };
        if let Some(split) = &data.split {
            for path in &split.current {
                add(path, 1)
            }
        } else {
            for t in &data.tabs {
                if !t.detached {
                    add(&t.path, 1)
                }
            }
        }
        for (path, _) in &data.file_slots {
            add(path, 1)
        }
        if let Some(split) = &data.split {
            for shared in &split.shared {
                add(shared.path(), 1)
            }
        }
        for (i, pane) in groups(data).enumerate() {
            for t in &pane.other {
                add(&t.path, i + 2)
            }
            for (path, _) in &pane.file_slots {
                add(path, i + 2)
            }
        }
        let mut docs = Vec::new();
        let panels = linked_panels(data);
        for t in &data.tabs {
            let mode = if t.reading.unwrap_or(data.reading) {
                "Чтение"
            } else {
                "Редактор"
            };
            let pin = if t.pinned {
                " · закреплено"
            } else {
                ""
            };
            docs.push(Document {
                page: None,
                kind: "note",
                path: &t.path,
                indexed: self.v.contains_note(&t.path),
                groups: membership.remove(t.path.as_str()).unwrap_or_default(),
                detached: t.detached,
                detail: panels.get(t.path.as_str()).map_or_else(
                    || format!("{mode}{pin}"),
                    |p| format!("{mode}{pin} · Обратные ссылки · {p}"),
                ),
            });
        }
        for path in data.mirror_sources.keys() {
            docs.push(Document {
                page: None,
                kind: "source",
                path,
                indexed: self.v.contains_note(path),
                groups: vec![],
                detached: false,
                detail: "Источник связанной вкладки".into(),
            });
        }
        let mut file = |path: &'a str, kind: &'static str, indexed: bool, detail: String| {
            let detached = data.file_windows.contains_key(path);
            let mut locations = membership.remove(path).unwrap_or_default();
            if locations.is_empty() && !detached {
                locations.push(1)
            }
            docs.push(Document {
                page: None,
                kind,
                path,
                indexed,
                groups: locations,
                detached,
                detail,
            });
        };
        for item in &data.boards {
            file(
                &item.path,
                "canvas",
                self.v.is_board(&item.path),
                "Холст".into(),
            )
        }
        for item in &data.bases {
            file(
                &item.path,
                "base",
                self.v.is_base(&item.path),
                format!("База · вид {}", item.view.saturating_add(1)),
            )
        }
        for item in &data.pdfs {
            file(
                &item.path,
                "pdf",
                matches!(self.v.local_media(&item.path), Some(vault::LocalMedia::Pdf)),
                {
                    let mut detail = format!("PDF · стр. {}", item.page);
                    if let Some(link) = &item.link {
                        detail.push_str(&format!(" · ссылка на стр. {}", link.page()));
                    }
                    if item.region.is_some() {
                        detail.push_str(" · выделена область");
                    }
                    if let Some(text) = &item.text_selection {
                        detail.push_str(&format!(" · выделен текст на стр. {}", text.page()));
                    }
                    detail
                },
            )
        }
        let panes = panes(data);
        let plan = self.saved_page_plan(&data.pages, panes.len().max(1));
        for (index, (page, action)) in data.pages.iter().zip(plan).enumerate() {
            let video = page.video_time.is_some();
            let group = panes.iter().find(|p| p.visual_group == page.group).map_or(page.group, |p| p.group);
            docs.push(Document {
                page: Some((index, action)),
                kind: if video { "video" } else { "web" },
                path: &page.target,
                indexed: !video || matches!(self.v.local_media(&page.target), Some(vault::LocalMedia::Video)),
                groups: vec![group],
                detached: false,
                detail: format!("{} · {}", page_detail(page), action.label(self.appearance.language)),
            });
        }
        for (path, state) in &data.media_windows {
            let (kind, detail) = match self.v.local_media(path) {
                Some(vault::LocalMedia::Picture) => (
                    "picture",
                    state.zoom_milli.map_or_else(
                        || "Изображение · вписать".to_string(),
                        |zoom| format!("Изображение · {:.1}%", f32::from(zoom) / 10.),
                    ),
                ),
                Some(vault::LocalMedia::Audio) => ("audio", "Аудио".into()),
                _ => ("media", "Медиа".into()),
            };
            docs.push(Document {
                page: None,
                kind,
                path,
                indexed: kind != "media",
                groups: vec![],
                detached: true,
                detail,
            });
        }
        docs
    }
}

pub(super) struct Pane<'a> {
    pub group: usize,
    pub visual_group: usize,
    pub rect: [f32; 4],
    pub selected: &'a str,
}

// A branch cuts one existing slot. Focus can swap the first two logical
// groups, and the saved grid maps physical slots to those logical groups.
pub(super) fn panes(data: &Layout) -> Vec<Pane<'_>> {
    let Some(split) = &data.split else {
        return vec![];
    };
    let mut slots = vec![[0., 0., 1., 1.]];
    let cuts = std::iter::once((0, split)).chain(
        data.grid
            .iter()
            .flat_map(|grid| grid.branches.iter().map(|(i, g)| (*i, g))),
    );
    for (slot, g) in cuts {
        let Some(first) = slots.get_mut(slot) else {
            return vec![];
        };
        let mut second = *first;
        let axis = usize::from(g.down);
        let size = axis + 2;
        first[size] *= f32::from(g.ratio) / 1000.;
        second[axis] += first[size];
        second[size] -= first[size];
        slots.push(second);
    }
    let primary = if data.graph.as_ref().is_some_and(|g| g.active) {
        "Граф"
    } else if let Some(b) = data.boards.iter().find(|b| b.active) {
        &b.path
    } else if let Some(b) = data.bases.iter().find(|b| b.active) {
        &b.path
    } else if let Some(b) = data.pdfs.iter().find(|b| b.active) {
        &b.path
    } else if let Some(i) = data.empty_tabs.iter().position(|v| *v) {
        data.main_mirrors
            .get(&i)
            .map_or("Пустая вкладка", vault::Visit::path)
    } else {
        data.tabs
            .get(data.active)
            .map_or("Пустая вкладка", |t| t.path.as_str())
    };
    let mut titles = vec![primary];
    for (i, g) in groups(data).enumerate() {
        let mirrors = if i == 0 {
            Some(&data.secondary_mirrors)
        } else {
            data.branch_mirrors.get(&(i - 1))
        };
        let selected = if let Some(path) = &g.selected_file {
            path.as_str()
        } else if let Some(slot) = g.empty_tabs.iter().position(|v| *v) {
            mirrors
                .and_then(|m| m.get(&slot))
                .map_or("Пустая вкладка", vault::Visit::path)
        } else {
            g.selected.as_str()
        };
        titles.push(selected);
    }
    let mut result = Vec::new();
    let order = data.grid.as_ref().map_or_else(
        || vec![0, 1],
        |grid| crate::grid::visual_slots(&grid.branches),
    );
    for (slot, rect) in slots.into_iter().enumerate() {
        let id = data
            .grid
            .as_ref()
            .and_then(|g| g.order.get(slot))
            .copied()
            .unwrap_or(slot);
        let index = if id < 2 && split.second_active {
            1 - id
        } else {
            id
        };
        if let Some(&selected) = titles.get(index) {
            let visual_group = 1 + order.iter().position(|&s| s == slot).unwrap_or(slot);
            let selected = if graphs(data).any(|g| g.visible && g.group == Some(visual_group)) {
                "Граф"
            } else if let Some(page) = data.pages.iter().find(|p| p.group == visual_group && p.selected) {
                page.target.as_str()
            } else {
                selected
            };
            result.push(Pane {
                group: index + 1,
                visual_group,
                rect,
                selected,
            });
        }
    }
    result.sort_by_key(|p| p.group);
    result
}

impl Desk {
    pub(super) fn layout_map(&self, panes: &[Pane<'_>]) -> Div {
        let mut diagram = div()
            .relative()
            .flex_none()
            .w(px(150.))
            .h(px(84.))
            .rounded_md()
            .overflow_hidden();
        let mut legend = div().flex().flex_col().min_w_0().flex_1().gap_1();
        for p in panes {
            let [x, y, width, height] = p.rect;
            let label = format!("Группа {} · {}", p.visual_group, p.selected);
            let tooltip = label.clone();
            let caption = label.clone();
            diagram = diagram.child(
                div()
                    .absolute()
                    .left(relative(x))
                    .top(relative(y))
                    .w(relative(width))
                    .h(relative(height))
                    .p(px(1.))
                    .child(
                        div()
                            .id(("layout-group", p.group))
                            .size_full()
                            .overflow_hidden()
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(self.selected())
                            .when(p.group == 1, |d| {
                                d.border_1()
                                    .border_color(self.accent())
                                    .text_color(self.accent())
                            })
                            .text_xs()
                            .child(p.visual_group.to_string())
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                            }),
                    ),
            );
            legend = legend.child(
                div()
                    .id(("layout-selection", p.group))
                    .truncate()
                    .text_xs()
                    .when(p.group == 1, |d| d.text_color(self.accent()))
                    .child(label)
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(caption.clone()).build(w, cx)
                    }),
            );
        }
        div()
            .flex()
            .items_center()
            .py_1()
            .gap_3()
            .child(diagram)
            .child(legend)
    }
}
