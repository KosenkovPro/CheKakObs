use super::*;
use std::collections::BTreeMap;

pub(super) struct Document<'a> {
    pub kind: &'static str,
    pub path: &'a str,
    pub indexed: bool,
    pub groups: Vec<usize>,
    pub detached: bool,
    pub detail: String,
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
}
pub(super) fn changes(before: &Layout, after: &Layout) -> Vec<(bool, String)> {
    let old = paths(before).collect::<std::collections::BTreeSet<_>>();
    let new = paths(after).collect::<std::collections::BTreeSet<_>>();
    old.difference(&new)
        .map(|p| (false, (*p).to_owned()))
        .chain(new.difference(&old).map(|p| (true, (*p).to_owned())))
        .collect()
}
pub(super) fn groups(data: &Layout) -> impl Iterator<Item = &vault::Split> {
    data.split.iter().chain(
        data.grid
            .iter()
            .flat_map(|grid| grid.branches.iter().map(|(_, g)| g)),
    )
}

impl Desk {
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
                kind: "note",
                path: &t.path,
                indexed: self.v.contains_note(&t.path),
                groups: membership.remove(t.path.as_str()).unwrap_or_default(),
                detached: t.detached,
                detail: format!("{mode}{pin}"),
            });
        }
        for path in data.mirror_sources.keys() {
            docs.push(Document {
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
                format!("PDF · стр. {}", item.page),
            )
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
            result.push(Pane {
                group: index + 1,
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
            let label = format!("Группа {} · {}", p.group, p.selected);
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
                            .child(p.group.to_string())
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
