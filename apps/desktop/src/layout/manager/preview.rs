use super::*;
use std::collections::BTreeMap;

pub(super) struct Document<'a> {
    pub page: Option<(usize, web::PagePlan)>,
    pub kind: &'static str,
    pub path: &'a str,
    pub indexed: bool,
    pub groups: Vec<usize>,
    pub detached: bool,
    pub detail: String,
}

impl Document<'_> {
    pub(super) fn module_disabled(&self, desk: &Desk) -> bool {
        (self.kind == "canvas" && !desk.workspace.canvas)
            || (self.kind == "base" && !desk.workspace.bases)
    }
}

fn page_detail(page: &vault::PageState, lang: vault::UiLanguage) -> String {
    let mut label = page.video_time.as_ref().map_or_else(
        || lang.text("Веб", "Web").to_owned(),
        |t| match page.kind() {
            "image" => lang.text("Изображение", "Image").to_owned(),
            "audio" => format!("{}{t}", lang.text("Аудио", "Audio")),
            "media" => format!("{}{t}", lang.text("Медиафайл", "Media")),
            _ => format!("{}{t}", lang.text("Видео", "Video")),
        },
    );
    if let Some(state) = page.playback {
        label.push_str(" · ");
        label.push_str(&web::playback_caption(state, lang));
    }
    if page.pinned {
        label.push_str(lang.text(" · закреплена", " · pinned"));
    }
    if page.selected {
        label.push_str(lang.text(" · выбрана", " · selected"));
    }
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
        || searches::matches(data, q)
        || paths(data).any(|p| p.to_lowercase().contains(q))
        || data
            .pages
            .iter()
            .any(|page| page.target.to_lowercase().contains(q))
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
    pub(super) visible: bool,
    pub(super) group: Option<usize>,
    panel: bool,
    placement: Option<&'a vault::Placement>,
}

pub(super) fn graphs(data: &Layout) -> impl Iterator<Item = GraphPreview<'_>> {
    crate::saved_tabs::group_graphs(data)
        .enumerate()
        .map(move |(i, graph)| GraphPreview {
            state: graph.state,
            window: None,
            group: Some(graph.group),
            tab: Some(i + 1),
            visible: graph.selected,
            panel: data.right && graph.state.active,
            placement: None,
        })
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

// Saved tab numbers include the primary graph in visual order. peer_graphs
// instead uses 0 for the primary and one-based indices into extra_graphs.
fn graph_slot(tab: usize, primary: usize) -> usize {
    if tab == primary {
        0
    } else {
        tab - usize::from(tab > primary)
    }
}

impl Desk {
    pub(super) fn graph_fallbacks(&self, data: &Layout) -> BTreeMap<usize, usize> {
        let mut choices = BTreeMap::new();
        if !self.workspace.graph {
            return choices;
        }
        let mut groups = BTreeMap::<usize, Vec<_>>::new();
        for graph in graphs(data) {
            if let (Some(owner), Some(tab)) = (graph.group, graph.tab) {
                groups.entry(owner).or_default().push((
                    tab,
                    graph.visible,
                    self.graph_indexed(&graph),
                ));
            }
        }
        for tabs in groups.values() {
            if let Some(i) = tabs
                .iter()
                .position(|&(_, visible, indexed)| visible && !indexed)
                && let Some(&(replacement, _, _)) = tabs[i + 1..]
                    .iter()
                    .chain(tabs[..i].iter().rev())
                    .find(|entry| entry.2)
            {
                choices.insert(tabs[i].0, replacement);
            }
        }
        choices
    }

    pub(in crate::layout) fn prepare_graph_restore(&self, data: &mut Layout) -> usize {
        if !self.workspace.graph {
            return graphs(data).count();
        }
        let choices = self.graph_fallbacks(data);
        if choices.is_empty() {
            return 0;
        }
        let primary = data.graph_slot.unwrap_or(0) + 1;
        let mut peers = std::mem::take(&mut data.peer_graphs);
        for (old, next) in &choices {
            if peers.remove(&graph_slot(*old, primary)) {
                peers.insert(graph_slot(*next, primary));
            }
        }
        // Only a foreground graph must become the primary. Keep all other
        // identities and positions stable when removing the missing graph.
        if data.graph.as_ref().is_some_and(|g| g.active)
            && let Some(&next) = choices.get(&primary)
        {
            let slot = graph_slot(next, primary);
            let (_, mut replacement) = data.extra_graphs.remove(slot - 1);
            replacement.active = true;
            data.graph = Some(replacement);
            data.graph_slot = (!data.extra_graphs.is_empty()).then_some(slot - 1);
            data.peer_graphs = peers
                .into_iter()
                .map(|n| n - usize::from(n > slot))
                .collect();
            return 1;
        }
        data.peer_graphs = peers;
        0
    }

    pub(in crate::layout) fn needs_peer_for_views(
        &self,
        data: &Layout,
        plan: &[web::PagePlan],
    ) -> bool {
        if data.split.is_none() {
            return false;
        }
        if data
            .grid
            .as_ref()
            .is_some_and(|grid| !grid.branches.is_empty())
        {
            return true;
        }
        // Even a page in the active pane can have visual group number 2.
        // Keep both identities until all saved owners have been resolved.
        let active = data.active_group();
        let needs_split = |group: usize| group != active || group == 2;
        if self.workspace.graph
            && graphs(data).any(|g| g.group.is_some_and(needs_split) && self.graph_indexed(&g))
        {
            return true;
        }
        data.pages
            .iter()
            .zip(plan)
            .any(|(page, entry)| needs_split(page.group) && entry.action.restorable())
    }
}

impl GraphPreview<'_> {
    pub(super) fn fallback(&self, choices: &BTreeMap<usize, usize>) -> Option<usize> {
        self.tab.and_then(|tab| choices.get(&tab).copied())
    }
    pub fn detail(&self, lang: vault::UiLanguage) -> String {
        let options = &self.state.options;
        let mut line = match self.window {
            Some(n) => format!(
                "{}{n}",
                lang.text("Граф · отдельное окно ", "Graph · separate window ")
            ),
            None => format!(
                "{} {} · {} {}{}",
                lang.text("Граф · группа", "Graph · group"),
                self.group.unwrap_or(1),
                lang.text("вкладка", "tab"),
                self.tab.unwrap_or(1),
                if self.state.active {
                    lang.text(" · активна", " · active")
                } else if self.visible {
                    lang.text(" · видна", " · visible")
                } else {
                    lang.text(" · в фоне", " · background")
                }
            ),
        };
        if self.state.tab_pinned {
            line.push_str(lang.text(" · вкладка закреплена", " · tab pinned"));
        }
        if let Some(path) = &options.local {
            line.push_str(&format!(
                " · {path} · {} {}",
                lang.text("глубина", "depth"),
                options.depth
            ));
            if self.state.follow_note {
                match self.state.follow_editor {
                    None => line.push_str(lang.text(" · активное окно", " · active window")),
                    Some(0) => line.push_str(lang.text(" · главное окно", " · main window")),
                    Some(slot) => line.push_str(&format!(
                        " · {}{slot}",
                        lang.text("окно редактора в раскладке №", "workspace editor window #")
                    )),
                }
            }
        } else {
            line.push_str(lang.text(" · глобальный", " · global"));
        }
        if !options.query.is_empty() {
            line.push_str(&format!(
                " · {} «{}»",
                lang.text("фильтр", "filter"),
                options.query
            ));
        }
        line.push_str(&format!(
            " · {:.0}% · {} {} · {} {}",
            self.state.zoom * 100.,
            lang.text("закреплено", "pinned"),
            options.pins.len(),
            lang.text("панель", "panel"),
            if self.panel {
                lang.text("открыта", "open")
            } else {
                lang.text("скрыта", "hidden")
            }
        ));
        line
    }

    fn differences(&self, other: &Self, lang: vault::UiLanguage) -> String {
        let (a, b) = (self.state, other.state);
        let (x, y) = (&a.options, &b.options);
        let fields = [
            (
                a.follow_note != b.follow_note || a.follow_editor != b.follow_editor,
                lang.text("следование за заметкой", "follow note"),
            ),
            (
                self.placement != other.placement,
                lang.text("положение окна", "window placement"),
            ),
            (
                self.panel != other.panel || a.sections != b.sections,
                lang.text("панель", "panel"),
            ),
            (
                self.group != other.group || a.active != b.active || self.visible != other.visible,
                lang.text("вкладка", "tab"),
            ),
            (
                a.tab_pinned != b.tab_pinned,
                lang.text("закрепление вкладки", "tab pin"),
            ),
            (
                a.pan != b.pan || a.zoom != b.zoom,
                lang.text("область просмотра", "viewport"),
            ),
            (x.pins != y.pins, lang.text("закрепления", "pins")),
            (
                a.groups != b.groups || a.colors != b.colors,
                lang.text("цветовые группы", "color groups"),
            ),
            (
                (a.arrows, a.highlight, a.radius, a.thickness, a.fade)
                    != (b.arrows, b.highlight, b.radius, b.thickness, b.fade),
                lang.text("отображение", "display"),
            ),
            (
                (x.center, x.repel, x.strength, x.distance)
                    != (y.center, y.repel, y.strength, y.distance),
                lang.text("силы", "forces"),
            ),
            (
                (&x.local, x.depth, x.incoming, x.outgoing, x.neighbor_links)
                    != (&y.local, y.depth, y.incoming, y.outgoing, y.neighbor_links),
                lang.text("локальные связи", "local links"),
            ),
            (
                (&x.query, x.tags, x.attachments, x.existing_only, x.orphans)
                    != (&y.query, y.tags, y.attachments, y.existing_only, y.orphans),
                lang.text("фильтры", "filters"),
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

pub(super) fn linked_panels(data: &Layout, lang: vault::UiLanguage) -> BTreeMap<&str, String> {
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
                format!("{} «{name}»", lang.text("окно редактора", "editor window"))
            } else if let Some(n) = group {
                format!("{} {n}", lang.text("группа", "group"))
            } else {
                lang.text("справа", "right side").to_owned()
            };
            if selected.insert((group, window)) {
                detail.push_str(lang.text(" · выбрана", " · selected"));
            }
            if let Some(size) = data.linked_sizes.get(path) {
                if let Some(w) = size.width {
                    detail.push_str(&format!(
                        " · {} {w} {}",
                        lang.text("ширина справа", "right width"),
                        lang.text("пкс", "px")
                    ));
                }
                for (name, value) in [
                    (lang.text("в группе", "in group"), size.group_height),
                    (lang.text("в окне", "in window"), size.window_height),
                ] {
                    if let Some(h) = value {
                        detail.push_str(&format!(
                            " · {} {name} {:.1}%",
                            lang.text("высота", "height"),
                            f32::from(h) / 10.
                        ));
                    }
                }
            }
            (path.as_str(), detail)
        })
        .collect()
}

#[derive(PartialEq)]
pub(super) struct Panels {
    swapped: Option<bool>,
    tabs: Option<vault::SidebarTabs>,
    positions: std::collections::BTreeMap<usize, vault::SidebarPositions>,
    navigation_visible: bool,
    inspector_visible: bool,
    navigation_width: u16,
    inspector_width: u16,
    navigation_percent: Option<u8>,
}

impl Panels {
    pub(super) fn record(&self, default_swapped: bool) -> serde_json::Value {
        serde_json::json!({
            "swapped": self.swapped,
            "tabs": self.tabs,
            "headerPositions": self.positions,
            "effectiveSwapped": self.swapped.unwrap_or(default_swapped),
            "navigationVisible": self.navigation_visible,
            "inspectorVisible": self.inspector_visible,
            "navigationWidth": self.navigation_width,
            "inspectorWidth": self.inspector_width,
            "navigationPercent": self.navigation_percent.unwrap_or(50),
        })
    }

    pub(super) fn from_layout(data: &Layout) -> Self {
        Self {
            swapped: data.swapped_sidebars,
            tabs: data.sidebar_tabs.clone(),
            positions: data.sidebar_positions.clone(),
            navigation_visible: data.left,
            inspector_visible: data.right,
            navigation_width: data.widths[0],
            inspector_width: data.widths[1],
            navigation_percent: data.navigation_percent,
        }
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let side = match self.swapped {
            Some(true) => lang.text("Навигация справа", "Navigation on the right"),
            Some(false) => lang.text("Навигация слева", "Navigation on the left"),
            None => lang.text("Стороны из настроек хранилища", "Sides from vault settings"),
        };
        let width = |visible, size| {
            if visible {
                format!("{size} px")
            } else {
                format!(
                    "{} ({size} px)",
                    lang.text(lang.text("скрыта", "hidden"), "hidden")
                )
            }
        };
        let mut caption = format!(
            "{side} · {} {} · {} {} · {} {}%",
            lang.text("Навигация", "Navigation"),
            width(self.navigation_visible, self.navigation_width),
            lang.text("Инспектор", "Inspector"),
            width(self.inspector_visible, self.inspector_width),
            lang.text("Разделитель", "Divider"),
            self.navigation_percent.unwrap_or(50)
        );
        let label = |key: &String| match key.as_str() {
            "files" => lang.text("Файлы", "Files"),
            "search" => lang.text("Поиск", "Search"),
            "bookmarks" => lang.text("Закладки", "Bookmarks"),
            "properties" => lang.text("Свойства", "Properties"),
            "outline" => lang.text("Структура", "Outline"),
            "backlinks" => lang.text("Обратные ссылки", "Backlinks"),
            "outgoing" => lang.text("Исходящие ссылки", "Outgoing links"),
            "mentions" => lang.text("Без ссылки", "Unlinked mentions"),
            "tags" => lang.text("Теги", "Tags"),
            "footnotes" => lang.text("Сноски", "Footnotes"),
            "history" => lang.text("История версий", "Version history"),
            _ => "?",
        };
        for (owner, headers) in &self.positions {
            let window = if *owner == 0 {
                lang.text("Главное окно", "Main window").to_owned()
            } else {
                format!(
                    "{} {owner}",
                    lang.text("Позиция окна в раскладке", "Window layout slot")
                )
            };
            for (name, pos) in headers {
                let title = match name.as_str() {
                    "navigation" => lang.text("Навигация", "Navigation"),
                    "docked" => lang.text("Под навигацией", "Below navigation"),
                    _ => lang.text("Инспектор", "Inspector"),
                };
                let axis = if pos.vertical { "↓" } else { "→" };
                caption.push_str(&format!(
                    "\n{window} · {title} {axis} {} · {} px",
                    label(&pos.first),
                    pos.clipped
                ));
            }
        }
        if let Some(tabs) = &self.tabs {
            for (title, names) in [
                (
                    lang.text("Навигация", "Navigation"),
                    tabs.navigation.iter().map(label).collect::<Vec<_>>(),
                ),
                (
                    lang.text("Под навигацией", "Below navigation"),
                    tabs.inspector
                        .iter()
                        .filter(|key| tabs.docked.contains(*key))
                        .map(label)
                        .collect(),
                ),
                (
                    lang.text("Инспектор", "Inspector"),
                    tabs.inspector
                        .iter()
                        .filter(|key| !tabs.docked.contains(*key))
                        .map(label)
                        .collect(),
                ),
            ] {
                if !names.is_empty() {
                    caption.push_str(&format!("\n{title} · {}", names.join(" → ")));
                }
            }
        } else {
            caption.push_str(lang.text(
                "\nВкладки из настроек хранилища",
                "\nTabs from vault settings",
            ));
        }
        caption
    }
}

pub(super) fn ribbon_caption(
    ribbon: Option<&vault::LayoutRibbon>,
    lang: vault::UiLanguage,
) -> String {
    let Some(state) = ribbon else {
        return lang
            .text("Лента из настроек", "Ribbon from settings")
            .into();
    };
    let title = if state.shown {
        lang.text("Лента включена", "Ribbon shown")
    } else {
        lang.text("Лента скрыта", "Ribbon hidden")
    };
    let buttons = state
        .order
        .iter()
        .map(|id| {
            let name = hotkeys::COMMANDS
                .iter()
                .find(|c| c.id == id)
                .map_or(id.as_str(), |c| c.title_in(lang));
            if state.hidden.contains(id) {
                format!(
                    "{name} ({})",
                    lang.text(lang.text("скрыта", "hidden"), "hidden")
                )
            } else {
                name.to_owned()
            }
        })
        .collect::<Vec<_>>();
    let position = match &state.position {
        Some(p) if p.bottom => lang.text(" · в конце", " · at bottom").to_owned(),
        Some(p) => {
            let name = p
                .anchor
                .as_deref()
                .and_then(|id| hotkeys::COMMANDS.iter().find(|c| c.id == id))
                .map(|c| c.title_in(lang));
            if let Some(name) = name {
                format!(" · {} {name} (+{} px)", lang.text("Сверху", "Top"), p.inset)
            } else {
                format!(" · {} px", p.scroll_y)
            }
        }
        None => String::new(),
    };
    format!("{title}{position} · {}", buttons.join(" → "))
}

#[derive(PartialEq)]
pub(super) struct ReadingFind {
    detached: bool,
    index: usize,
    path: String,
    visual_group: Option<usize>,
    search: vault::ReadingSearch,
}

pub(super) fn reading_finds(data: &Layout) -> impl Iterator<Item = ReadingFind> + '_ {
    let groups = panes(data);
    data.group_reading_searches
        .iter()
        .map(|(i, s)| (false, *i, s))
        .chain(
            data.window_reading_searches
                .iter()
                .map(|(i, s)| (true, *i, s)),
        )
        .map(move |(detached, index, search)| {
            let view = if detached {
                data.tabs.get(index)
            } else {
                reading_search::selected(data, index)
            };
            ReadingFind {
                detached,
                index,
                path: view.map(|v| v.path.clone()).unwrap_or_default(),
                visual_group: if detached {
                    None
                } else if data.split.is_none() {
                    Some(1)
                } else {
                    groups
                        .iter()
                        .find(|p| p.group == index + 1)
                        .map(|p| p.visual_group)
                },
                search: search.clone(),
            }
        })
}

impl ReadingFind {
    pub(super) fn record(&self) -> serde_json::Value {
        let s = &self.search;
        serde_json::json!({
            "kind":"readingSearch", "path":self.path, "visualGroup":self.visual_group,
            "group":(!self.detached).then_some(self.index + 1),
            "leaderTab":self.detached.then_some(self.index + 1),
            "query":s.query, "caseSensitive":s.sensitive, "wholeWord":s.whole,
            "bodyOnly":s.body_only, "matchNumber":s.selected + 1
        })
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let target = if self.detached {
            lang.text("Вкладка отдельного окна", "Detached leader tab")
        } else {
            lang.text("Группа", "Group")
        };
        let position = self
            .visual_group
            .filter(|&n| n != self.index + 1)
            .map(|n| format!(" ({} {n})", lang.text("на экране", "on screen")))
            .unwrap_or_default();
        let s = &self.search;
        let scope = if s.body_only {
            lang.text("только текст", "body only")
        } else {
            lang.text("вся заметка", "whole note")
        };
        let case = if s.sensitive { " · Aa" } else { "" };
        let whole = if s.whole {
            lang.text(" · слово целиком", " · whole word")
        } else {
            ""
        };
        format!(
            "{target} {}{position} · {} · {} «{}» · {scope}{case}{whole} · №{}",
            self.index + 1,
            self.path,
            lang.text("Поиск при чтении", "Reading search"),
            s.query,
            s.selected + 1
        )
    }
}

fn media_caption(path: &str, state: &vault::MediaWindowState, lang: vault::UiLanguage) -> String {
    let [width, height] = state.window.size;
    let [x, y] = state.window.offset;
    let mode = if state.window.maximized {
        lang.text(" · развёрнуто", " · maximized")
    } else {
        ""
    };
    let view = if let Some(time) = state.segment() {
        format!("{} · {}", lang.text("Аудио", "Audio"), time.segment_label())
    } else if let Some(zoom) = state.zoom_milli {
        format!(
            "{:.1}% · {}, {}",
            f32::from(zoom) / 10.,
            state.scroll[0],
            state.scroll[1]
        )
    } else {
        lang.text("Окно вложения", "Attachment window").to_owned()
    };
    let resume = state
        .audio_position
        .map(|pos| format!(" · {} {}", lang.text("Продолжить", "Resume"), pos.label()))
        .unwrap_or_default();
    format!("{view}{resume} · {width}×{height} ({x}, {y}){mode} · {path}")
}

#[derive(PartialEq)]
pub(super) enum Change {
    Placement {
        added: bool,
        state: Box<placements::Entry>,
    },
    Navigation {
        added: bool,
        state: Box<navigation_history::Delta>,
    },
    NoteState {
        added: bool,
        state: Box<note_states::Difference>,
    },
    Inspector {
        added: bool,
        state: Box<inspectors::Inspector>,
    },
    Media {
        added: bool,
        path: String,
        state: vault::MediaWindowState,
    },
    FileTree {
        added: bool,
        state: Box<trees::Tree>,
    },
    VaultSearch {
        added: bool,
        state: Box<searches::Search>,
        fields: Vec<&'static str>,
    },
    Divider {
        added: bool,
        state: grid::Divider,
    },
    DocumentTab {
        added: bool,
        state: strips::Slot,
    },
    StripPosition {
        added: bool,
        state: strips::Anchor,
    },
    ReadingFind {
        added: bool,
        state: ReadingFind,
    },
    Ribbon {
        added: bool,
        state: Option<vault::LayoutRibbon>,
    },
    Panels {
        added: bool,
        state: Panels,
    },
    Linked {
        added: bool,
        path: String,
        detail: String,
    },
    Path(bool, String),
    Page {
        added: bool,
        slot: usize,
        state: vault::PageState,
        detail: String,
    },
    Graph {
        window: Option<usize>,
        tab: Option<usize>,
        added: bool,
        detail: String,
        digest: String,
    },
}

impl Change {
    pub fn caption(&self, lang: vault::UiLanguage) -> String {
        let (added, text) = match self {
            Self::Placement { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::Navigation { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::NoteState { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::Inspector { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::FileTree { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::VaultSearch {
                added,
                state,
                fields,
            } => {
                return format!(
                    "{} {}",
                    if *added { "+" } else { "−" },
                    state.change_caption(lang, fields)
                );
            }
            Self::Divider { added, state } => {
                return format!(
                    "{} {}",
                    if *added { "+" } else { "−" },
                    divider_caption(state, lang)
                );
            }
            Self::StripPosition { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::DocumentTab { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::ReadingFind { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::Ribbon { added, state } => {
                return format!(
                    "{} {}",
                    if *added { "+" } else { "−" },
                    ribbon_caption(state.as_ref(), lang)
                );
            }
            Self::Panels { added, state } => {
                return format!("{} {}", if *added { "+" } else { "−" }, state.caption(lang));
            }
            Self::Media { added, path, state } => {
                return format!(
                    "{} {}",
                    if *added { "+" } else { "−" },
                    media_caption(path, state, lang)
                );
            }
            Self::Path(added, path) => (added, path),
            Self::Page { added, detail, .. }
            | Self::Linked { added, detail, .. }
            | Self::Graph { added, detail, .. } => (added, detail),
        };
        format!("{} {text}", if *added { "+" } else { "−" })
    }
}

pub(super) fn changes(before: &Layout, after: &Layout, lang: vault::UiLanguage) -> Vec<Change> {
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
        for (path, state) in &current.media_windows {
            if other.media_windows.get(path) != Some(state) {
                result.push(Change::Media {
                    added,
                    path: path.clone(),
                    state: state.clone(),
                });
            }
        }
        for (index, page) in current.pages.iter().enumerate() {
            if other.pages.get(index) == Some(page) {
                continue;
            }
            let slot = index + 1;
            let detail = format!(
                "{} · {} {} · {} {slot} · {}",
                page_detail(page, lang),
                lang.text("группа", "group"),
                page.group,
                lang.text("вкладка", "tab"),
                page.target
            );
            result.push(Change::Page {
                added,
                slot,
                state: page.clone(),
                detail,
            });
        }
    }
    result.extend(placements::differences(before, after));
    let old_dividers = grid::saved_dividers(before);
    let new_dividers = grid::saved_dividers(after);
    let changed = (0..old_dividers.len().max(new_dividers.len()))
        .map(|i| old_dividers.get(i) != new_dividers.get(i))
        .collect::<Vec<_>>();
    for (added, dividers) in [(false, old_dividers), (true, new_dividers)] {
        for state in dividers {
            if changed[state.index - 1] {
                result.push(Change::Divider { added, state });
            }
        }
    }
    result.extend(
        strips::anchor_changes(before, after)
            .into_iter()
            .map(|(added, state)| Change::StripPosition { added, state }),
    );
    result.extend(
        strips::differences(before, after)
            .map(|(added, state)| Change::DocumentTab { added, state }),
    );
    result.extend(trees::differences(before, after));
    result.extend(inspectors::differences(before, after, lang));
    result.extend(note_states::differences(before, after));
    result.extend(navigation_history::differences(before, after));
    result.extend(searches::differences(before, after));
    let finds = |data: &Layout| {
        reading_finds(data)
            .map(|f| ((f.detached, f.index), f))
            .collect::<BTreeMap<_, _>>()
    };
    let mut previous = finds(before);
    let mut next = finds(after);
    previous.retain(|key, state| {
        if next.get(key) == Some(state) {
            next.remove(key);
            false
        } else {
            true
        }
    });
    for (added, changed) in [(false, previous), (true, next)] {
        result.extend(
            changed
                .into_values()
                .map(|state| Change::ReadingFind { added, state }),
        );
    }
    if before.ribbon != after.ribbon {
        result.push(Change::Ribbon {
            added: false,
            state: before.ribbon.clone(),
        });
        result.push(Change::Ribbon {
            added: true,
            state: after.ribbon.clone(),
        });
    }
    let old = Panels::from_layout(before);
    let new = Panels::from_layout(after);
    if old != new {
        result.push(Change::Panels {
            added: false,
            state: old,
        });
        result.push(Change::Panels {
            added: true,
            state: new,
        });
    }
    let old_panels = linked_panels(before, lang);
    let new_panels = linked_panels(after, lang);
    for (added, current, other) in [
        (false, &old_panels, &new_panels),
        (true, &new_panels, &old_panels),
    ] {
        for (&path, detail) in current {
            if other.get(path) != Some(detail) {
                result.push(Change::Linked {
                    added,
                    path: path.to_owned(),
                    detail: format!(
                        "{} · {path} · {detail}",
                        lang.text("Обратные ссылки", "Backlinks")
                    ),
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
            .map(|(a, b)| a.differences(b, lang));
        for (added, graph) in [(false, old), (true, new)] {
            if let Some(graph) = graph {
                result.push(Change::Graph {
                    window,
                    tab,
                    added,
                    detail: match &fields {
                        Some(fields) => format!(
                            "{} ({fields}) · {}",
                            lang.text("Изменено", "Changed"),
                            graph.detail(lang)
                        ),
                        None => graph.detail(lang),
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
        let lang = self.appearance.language;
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
        let panels = linked_panels(data, lang);
        for t in &data.tabs {
            let mode = if t.reading.unwrap_or(data.reading) {
                lang.text("Чтение", "Reading")
            } else {
                lang.text("Редактор", "Editor")
            };
            let pin = if t.pinned {
                lang.text(" · закреплено", " · pinned")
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
                detail: {
                    let mut detail = format!("{mode}{pin}");
                    if let Some(p) = panels.get(t.path.as_str()) {
                        detail.push_str(&format!(
                            " · {} · {p}",
                            lang.text("Обратные ссылки", "Backlinks")
                        ));
                    }
                    if let Some(footer) = data.document_footers.get(&t.path).filter(|f| f.visible) {
                        detail.push_str(&format!(
                            " · {} {} px",
                            lang.text("Ссылки под заметкой", "In-document backlinks"),
                            footer.height
                        ));
                    }
                    detail
                },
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
                detail: lang
                    .text("Источник связанной вкладки", "Linked tab source")
                    .into(),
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
                lang.text("Холст", "Canvas").into(),
            )
        }
        for item in &data.bases {
            file(
                &item.path,
                "base",
                self.v.is_base(&item.path),
                format!(
                    "{} {}",
                    lang.text("База · вид", "Base · view"),
                    item.view.saturating_add(1)
                ),
            )
        }
        for item in &data.pdfs {
            file(
                &item.path,
                "pdf",
                matches!(self.v.local_media(&item.path), Some(vault::LocalMedia::Pdf)),
                {
                    let mut detail = format!("PDF · {} {}", lang.text("стр.", "page"), item.page);
                    if let Some(link) = &item.link {
                        detail.push_str(&format!(
                            " · {} {}",
                            lang.text("ссылка на стр.", "link to page"),
                            link.page()
                        ));
                    }
                    if item.region.is_some() {
                        detail.push_str(lang.text(" · выделена область", " · region selected"));
                    }
                    if let Some(text) = &item.text_selection {
                        detail.push_str(&format!(
                            " · {} {}",
                            lang.text("выделен текст на стр.", "text selected on page"),
                            text.page()
                        ));
                    }
                    detail
                },
            )
        }
        let panes = panes(data);
        let plan = self.saved_page_plan(&data.pages, panes.len().max(1));
        for (index, (page, entry)) in data.pages.iter().zip(plan).enumerate() {
            let mut detail = format!(
                "{} · №{} · {}",
                page_detail(page, lang),
                index + 1,
                entry.action.label(lang)
            );
            if let Some(j) = entry.fallback {
                detail.push_str(&format!(
                    " · {} №{}",
                    lang.text("Возможная замена", "Likely fallback"),
                    j + 1
                ));
            } else if entry.selected && !page.selected {
                detail.push_str(lang.text(" · будет выбрана", " · will be selected"));
            }
            let video = page.video_time.is_some();
            let group = panes
                .iter()
                .find(|p| p.visual_group == page.group)
                .map_or(page.group, |p| p.group);
            docs.push(Document {
                page: Some((index, entry)),
                kind: page.kind(),
                path: &page.target,
                indexed: !video || self.v.indexed_page_source(&page.target),
                groups: vec![group],
                detached: false,
                detail,
            });
        }
        for (path, state) in &data.media_windows {
            let (kind, detail) = match self.v.local_media(path) {
                Some(vault::LocalMedia::Picture) => (
                    "picture",
                    state.zoom_milli.map_or_else(
                        || {
                            lang.text("Изображение · вписать", "Image · fit")
                                .to_string()
                        },
                        |zoom| {
                            format!(
                                "{} · {:.1}%",
                                lang.text("Изображение", "Image"),
                                f32::from(zoom) / 10.
                            )
                        },
                    ),
                ),
                Some(vault::LocalMedia::Audio) => {
                    let mut label = lang.text("Аудио", "Audio").to_owned();
                    if let Some(time) = state.segment() {
                        label.push_str(" · ");
                        label.push_str(&time.segment_label());
                    }
                    if let Some(position) = state.audio_position {
                        label.push_str(&format!(
                            " · {} {}",
                            lang.text("Продолжить", "Resume"),
                            position.label()
                        ));
                    }
                    ("audio", label)
                }
                _ => ("media", lang.text("Медиа", "Media").into()),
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

pub(super) fn divider_caption(d: &grid::Divider, lang: vault::UiLanguage) -> String {
    let list = |groups: &std::ops::Range<usize>| {
        if groups.len() == 1 {
            groups.start.to_string()
        } else {
            format!("{}–{}", groups.start, groups.end - 1)
        }
    };
    let side = if d.down {
        lang.text("сверху", "top")
    } else {
        lang.text("слева", "left")
    };
    let other = if d.down {
        lang.text("снизу", "bottom")
    } else {
        lang.text(lang.text("справа", "right side"), "right")
    };
    let percent = |n: u16| {
        if n.is_multiple_of(10) {
            format!("{}%", n / 10)
        } else {
            format!("{}.{:01}%", n / 10, n % 10)
        }
    };
    format!(
        "{} {} · {side} {} ({}) · {other} {} ({})",
        lang.text("Разделитель", "Divider"),
        d.index,
        list(&d.first),
        percent(d.ratio),
        list(&d.second),
        percent(1000u16.saturating_sub(d.ratio))
    )
}

pub(super) struct Pane<T> {
    pub group: usize,
    pub visual_group: usize,
    pub rect: [f32; 4],
    pub selected: T,
}

// A branch cuts one existing slot. Focus can swap the first two logical
// groups, and the saved grid maps physical slots to those logical groups.
pub(super) fn panes(data: &Layout) -> Vec<Pane<&str>> {
    panes_in(data, vault::UiLanguage::Ru)
}

pub(super) fn panes_in(data: &Layout, lang: vault::UiLanguage) -> Vec<Pane<&str>> {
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
        lang.text("Граф", "Graph")
    } else if let Some(b) = data.boards.iter().find(|b| b.active) {
        &b.path
    } else if let Some(b) = data.bases.iter().find(|b| b.active) {
        &b.path
    } else if let Some(b) = data.pdfs.iter().find(|b| b.active) {
        &b.path
    } else if let Some(i) = data.empty_tabs.iter().position(|v| *v) {
        data.main_mirrors
            .get(&i)
            .map_or(lang.text("Пустая вкладка", "Empty tab"), vault::Visit::path)
    } else {
        data.tabs
            .get(data.active)
            .map_or(lang.text("Пустая вкладка", "Empty tab"), |t| {
                t.path.as_str()
            })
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
                .map_or(lang.text("Пустая вкладка", "Empty tab"), vault::Visit::path)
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
    let mut numbers = vec![0; slots.len()];
    for (i, slot) in order.into_iter().enumerate() {
        numbers[slot] = i + 1;
    }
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
            let visual_group = numbers[slot];
            let selected = if graphs(data).any(|g| g.visible && g.group == Some(visual_group)) {
                lang.text("Граф", "Graph")
            } else if let Some(page) = data
                .pages
                .iter()
                .find(|p| p.group == visual_group && p.selected)
            {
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
    pub(super) fn layout_map(&self, panes: &[Pane<impl AsRef<str>>], proposed: bool) -> Div {
        let lang = self.appearance.language;
        let cell_id = if proposed {
            "layout-new-group"
        } else {
            "layout-group"
        };
        let row_id = if proposed {
            "layout-new-selection"
        } else {
            "layout-selection"
        };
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
            let label = format!(
                "{} {} · {}",
                lang.text("Группа", "Group"),
                p.visual_group,
                p.selected.as_ref()
            );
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
                            .id((cell_id, p.group))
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
                    .id((row_id, p.group))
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
