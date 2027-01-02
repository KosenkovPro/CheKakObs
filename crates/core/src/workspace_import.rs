//! Import central and floating document trees explicitly supplied by the user.
//! The vault index is the allowlist. No source paths are opened during review.
use crate::{
    BaseState, BlankWindow, BoardState, FileView, GroupGrid, Layout, Layouts, PdfState, Placement,
    Split, UiLanguage, Vault, View, Visit, Workspace,
};
use crate::{
    ribbon_import::RibbonImport,
    sidebar_import::{Node as SidebarNode, Sidebars},
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct Panels {
    left: Option<Panel>,
    right: Option<Panel>,
    #[serde(rename = "left-ribbon")]
    ribbon: Option<Ribbon>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Panel {
    Tree(Box<SidebarNode>),
    Unsupported(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Ribbon {
    Buttons {
        #[serde(rename = "hiddenItems")]
        buttons: RibbonImport,
    },
    Unsupported(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct Envelope {
    main: Option<Node>,
    floating: Option<Node>,
    #[serde(flatten)]
    panels: Panels,
    active: Option<String>,
    workspaces: Option<Collection>,
}

struct Collection(BTreeMap<String, Source>);

impl<'de> Deserialize<'de> for Collection {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Named;
        impl<'de> serde::de::Visitor<'de> for Named {
            type Value = Collection;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("one to 32 uniquely named workspaces")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Collection, M::Error> {
                let mut entries = BTreeMap::new();
                while let Some(name) = map.next_key::<String>()? {
                    if entries.len() == 32 || entries.contains_key(&name) {
                        return Err(serde::de::Error::custom("duplicate or excess workspace"));
                    }
                    entries.insert(name, map.next_value::<Source>()?);
                }
                Ok(Collection(entries))
            }
        }
        d.deserialize_map(Named)
    }
}

#[derive(Deserialize)]
struct Source {
    main: Node,
    floating: Option<Node>,
    #[serde(flatten)]
    panels: Panels,
    active: Option<String>,
}
mod panels;

#[derive(Default, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    #[serde(skip_serializing)]
    left: Option<Box<Panel>>,
    #[serde(skip_serializing)]
    right: Option<Box<Panel>>,
    #[serde(rename = "type")]
    kind: String,
    id: Option<String>,
    direction: Option<String>,
    #[serde(default)]
    children: Vec<Node>,
    current_tab: Option<usize>,
    dimension: Option<f64>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    #[serde(alias = "maximized")]
    maximize: Option<bool>,
    pinned: Option<bool>,
    stacked: Option<bool>,
    collapsed: Option<bool>,
    state: Option<Leaf>,
}
#[derive(Deserialize, serde::Serialize)]
struct Leaf {
    #[serde(rename = "type")]
    kind: String,
    state: Option<Box<serde_json::value::RawValue>>,
    pinned: Option<bool>,
}
#[derive(Deserialize)]
struct Document {
    file: Option<String>,
    mode: Option<String>,
    source: Option<bool>,
    page: Option<u32>,
    view: Option<BaseView>,
    #[serde(rename = "viewName")]
    view_name: Option<BaseView>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BaseView {
    Name(String),
    Index(usize),
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct Destination {
    #[serde(alias = "src")]
    url: Option<String>,
    file: Option<String>,
    subpath: Option<String>,
}

struct Tab {
    destination: Option<crate::PageState>,
    graph: Option<Box<crate::GraphState>>,
    path: String,
    kind: &'static str,
    pinned: bool,
    reading: Option<bool>,
    live: Option<bool>,
    page: u32,
    base: (usize, Option<String>),
}
impl Tab {
    fn note(&self) -> View {
        View {
            path: self.path.clone(),
            reading: self.reading,
            live_override: self.live,
            pinned: self.pinned,
            revision: String::new(),
            selections: vec![],
            scroll: (0, 0),
            scroll_anchor: None,
            block_scroll: false,
            reading_y: 0,
            reading_anchor: None,
            window: None,
            window_order: None,
            window_tab: None,
            detached: false,
            detached_reading: None,
            reading_folds: None,
            editor_folds: None,
            outline: None,
            table_anchor_right: None,
        }
    }
    fn file(&self, active: bool) -> FileView {
        let path = self.path.clone();
        match self.kind {
            "canvas" => FileView::Board(BoardState {
                path,
                active,
                selection: None,
                zoom: 1.,
                pan: [0.; 2],
            }),
            "base" => FileView::Base(BaseState {
                path,
                active,
                view: self.base.0,
                view_revision: None,
                view_name: self.base.1.clone(),
                display: None,
                position: None,
            }),
            _ => FileView::Pdf(PdfState {
                path,
                active,
                page: self.page,
                continuous: false,
                spread: Default::default(),
                zoom: 0,
                scroll: [0; 2],
                width_top: None,
                region: None,
                text_selection: None,
                sidebar: None,
                link: None,
            }),
        }
    }
}
struct Group {
    tabs: Vec<Tab>,
    selected: usize,
    focused: bool,
    stacked: bool,
}

enum Tree {
    Tabs(Group),
    Split(bool, Vec<(f64, Tree)>),
}
struct Reader<'a> {
    vault: &'a Vault,
    settings: &'a Workspace,
    active: Option<&'a str>,
    skipped: usize,
    count: usize,
    include_pages: bool,
    ignored_graph_fields: usize,
}
impl Reader<'_> {
    fn page_tab(&self, node: &Node, leaf: &Leaf) -> Option<Tab> {
        use crate::{LocalMedia, MediaTime, PageState};
        if !self.include_pages {
            return None;
        }
        let state: Destination = serde_json::from_str(leaf.state.as_ref()?.get()).ok()?;
        let (target, video_time) = match leaf.kind.as_str() {
            "webviewer" if self.settings.web && state.file.is_none() && state.subpath.is_none() => {
                (crate::web::address(state.url.as_deref()?).ok()?, None)
            }
            "image" | "audio" | "video" if state.url.is_none() => {
                let file = state.file?;
                let (path, fragment) = if self.vault.indexed_page_source(&file) {
                    (file.as_str(), state.subpath.as_deref().unwrap_or(""))
                } else {
                    if state.subpath.is_some() {
                        return None;
                    }
                    let (path, _) = file.rsplit_once("#t=")?;
                    (path, &file[path.len()..])
                };
                let kind = self.vault.local_media(path)?;
                let valid = match leaf.kind.as_str() {
                    "image" => kind == LocalMedia::Picture && fragment.is_empty(),
                    "audio" => kind == LocalMedia::Audio || crate::mixed_container(path),
                    "video" => self.vault.indexed_video_source(path),
                    _ => false,
                };
                if !valid
                    || (!fragment.is_empty()
                        && (!fragment.starts_with("#t=")
                            || fragment.len() > 64
                            || fragment[3..].contains(['#', '&', '|'])))
                {
                    return None;
                }
                let time = MediaTime::parse(&format!("video{fragment}")).ok()?;
                (path.to_owned(), Some(time.fragment()))
            }
            _ => return None,
        };
        let pinned = node.pinned.or(leaf.pinned).unwrap_or(false);
        let destination = PageState {
            window: None,
            group: 1,
            selected: false,
            pinned,
            target,
            video_time,
            playback: None,
        };
        destination.valid(1).then_some(Tab {
            destination: Some(destination),
            graph: None,
            path: String::new(),
            kind: "page",
            pinned,
            reading: None,
            live: None,
            page: 1,
            base: Default::default(),
        })
    }

    fn graph_tab(&mut self, node: &Node, leaf: &Leaf) -> Option<Tab> {
        use crate::shortcut_import::UniqueEntries;
        use serde_json::value::RawValue;
        if !self.settings.graph {
            return None;
        }
        let text = leaf.state.as_deref().map_or("{}", RawValue::get);
        let UniqueEntries(mut fields) =
            serde_json::from_str::<UniqueEntries<Box<RawValue>>>(text).ok()?;
        let anchor = if leaf.kind == "localgraph" {
            let path: String = serde_json::from_str(fields.remove("file")?.get()).ok()?;
            if !self.vault.contains_note(&path) {
                return None;
            }
            Some(path)
        } else {
            None
        };
        let options = fields.remove("options");
        let nested = options.as_ref().map(|v| v.get());
        let plan = crate::graph::GraphImport::workspace(anchor, nested.unwrap_or(text)).ok()?;
        self.ignored_graph_fields += plan.ignored + if nested.is_some() { fields.len() } else { 0 };
        let mut graph = plan.next;
        graph.tab_pinned = node.pinned.or(leaf.pinned).unwrap_or(false);
        Some(Tab {
            pinned: graph.tab_pinned,
            graph: Some(Box::new(graph)),
            destination: None,
            path: String::new(),
            kind: "graph",
            reading: None,
            live: None,
            page: 1,
            base: Default::default(),
        })
    }

    fn tab(&mut self, node: &Node) -> Option<Tab> {
        let leaf = node.state.as_ref()?;
        if node.kind == "leaf"
            && matches!(
                leaf.kind.as_str(),
                "webviewer" | "image" | "audio" | "video"
            )
        {
            return self.page_tab(node, leaf);
        }
        if node.kind == "leaf" && matches!(leaf.kind.as_str(), "graph" | "localgraph") {
            return self.graph_tab(node, leaf);
        }
        if node.kind == "leaf" && leaf.kind == "empty" {
            return Some(Tab {
                graph: None,
                destination: None,
                path: String::new(),
                kind: "empty",
                pinned: false,
                reading: None,
                live: None,
                page: 1,
                base: Default::default(),
            });
        }
        let state: Document = serde_json::from_str(leaf.state.as_ref()?.get()).ok()?;
        let path = state.file.as_deref()?;
        if node.kind != "leaf"
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || path.contains(['\\', ':'])
            || path.split('/').any(|p| p.is_empty() || p.starts_with('.'))
        {
            return None;
        }
        let kind = self.vault.document_kind_at(path)?;
        match (kind, leaf.kind.as_str()) {
            ("markdown", "markdown") | ("pdf", "pdf") => {}
            ("canvas", "canvas") if self.settings.canvas => {}
            ("base", "bases" | "base") if self.settings.bases => {}
            _ => return None,
        }
        let reading = match state.mode.as_deref() {
            Some("preview") => Some(true),
            Some("source") => Some(false),
            _ => None,
        };
        let mut base = (0, None);
        if kind == "base" {
            for view in state.view.iter().chain(&state.view_name) {
                match view {
                    BaseView::Name(name) if crate::bases::valid_saved_name(name) => {
                        base.1 = Some(name.clone())
                    }
                    BaseView::Index(index) if *index < 128 => base.0 = *index,
                    _ => {}
                }
            }
        }
        Some(Tab {
            graph: None,
            destination: None,
            base,
            path: path.to_owned(),
            kind,
            pinned: node.pinned.or(leaf.pinned).unwrap_or(false),
            reading,
            live: state.source.map(|v| !v),
            page: state.page.filter(|p| *p > 0).unwrap_or(1),
        })
    }

    fn tree(&mut self, node: &Node) -> Option<Tree> {
        if node.kind == "split" {
            let mut children = Vec::new();
            for child in &node.children {
                if let Some(tree) = self.tree(child) {
                    children.push((
                        child
                            .dimension
                            .filter(|n| (0.01..=10000.).contains(n))
                            .unwrap_or(50.),
                        tree,
                    ));
                }
            }
            return match children.len() {
                0 => None,
                1 => children.pop().map(|(_, tree)| tree),
                _ => Some(Tree::Split(
                    node.direction.as_deref() == Some("horizontal"),
                    children,
                )),
            };
        }
        let leaves = match node.kind.as_str() {
            "tabs" => node.children.as_slice(),
            "leaf" => std::slice::from_ref(node),
            _ => {
                self.skipped += 1;
                return None;
            }
        };
        let mut tabs = Vec::new();
        let mut paths = BTreeSet::new();
        let mut focused = None;
        let mut selected = 0;
        for (i, leaf) in leaves.iter().enumerate() {
            let Some(tab) = self
                .tab(leaf)
                .filter(|tab| tab.path.is_empty() || paths.insert(tab.path.clone()))
            else {
                self.skipped += 1;
                continue;
            };
            if self.active.is_some() && self.active == leaf.id.as_deref() {
                focused = Some(tabs.len());
            }
            if node.current_tab == Some(i) {
                selected = tabs.len();
            }
            tabs.push(tab);
            self.count += 1;
        }
        if tabs.is_empty() {
            return None;
        }
        Some(Tree::Tabs(Group {
            tabs,
            selected: focused.unwrap_or(selected),
            focused: focused.is_some(),
            stacked: node.stacked.unwrap_or(false),
        }))
    }
}

// Each cut keeps its first child at the parent slot. The remainder is
// split recursively so sibling widths stay proportional after skipped tabs.
type Cut = (usize, bool, u16);
impl Tree {
    fn flatten(self, slot: usize, groups: &mut Vec<Option<Group>>, cuts: &mut Vec<Cut>) {
        match self {
            Self::Tabs(g) => groups[slot] = Some(g),
            Self::Split(down, children) => {
                let mut total: f64 = children.iter().map(|(weight, _)| weight).sum();
                let mut at = slot;
                let n = children.len();
                for (i, (weight, tree)) in children.into_iter().enumerate() {
                    if i + 1 == n {
                        tree.flatten(at, groups, cuts);
                        break;
                    }
                    let ratio = (weight * 1000. / total).round().clamp(150., 850.) as u16;
                    total -= weight;
                    let next = groups.len();
                    groups.push(None);
                    cuts.push((at, down, ratio));
                    tree.flatten(at, groups, cuts);
                    at = next;
                }
            }
        }
    }
}

impl Tree {
    fn blank() -> Self {
        Tree::Tabs(Group {
            selected: 0,
            stacked: false,
            focused: false,
            tabs: vec![Tab {
                graph: None,
                destination: None,
                path: String::new(),
                kind: "empty",
                pinned: false,
                reading: None,
                live: None,
                page: 1,
                base: Default::default(),
            }],
        })
    }

    fn collect_windows(self, node: &Node, cascade: &mut i32, out: &mut Vec<(Group, Placement)>) {
        match self {
            Self::Split(_, children) => {
                for (_, child) in children {
                    child.collect_windows(node, cascade, out);
                }
            }
            Self::Tabs(group) => {
                let offset = [node.x, node.y]
                    .map(|v| v.unwrap_or(48.).round().clamp(-65536., 65536.) as i32 + *cascade);
                let size = [node.width.unwrap_or(900.), node.height.unwrap_or(640.)]
                    .map(|n| n.round().clamp(240., 65536.) as u32);
                let documents = group
                    .tabs
                    .iter()
                    .filter(|tab| !matches!(tab.kind, "markdown" | "empty"))
                    .count();
                *cascade += 28 * (documents + usize::from(documents < group.tabs.len())) as i32;
                out.push((
                    group,
                    Placement {
                        display: None,
                        offset,
                        size,
                        maximized: node.maximize.unwrap_or(false),
                    },
                ));
            }
        }
    }
}

impl Group {
    // Saved destinations belong to main-window groups. Preserve each
    // detached strip's page order without requesting a new web surface.
    fn extract_pages(&mut self, placement: &mut Placement) -> Option<Group> {
        if !self.tabs.iter().any(|t| t.destination.is_some()) {
            return None;
        }
        let mut pages = Vec::new();
        let mut selected = None;
        let mut remaining = 0;
        for (index, mut tab) in std::mem::take(&mut self.tabs).into_iter().enumerate() {
            if let Some(page) = &mut tab.destination {
                page.window = Some(placement.clone());
                placement.offset = placement.offset.map(|v| v + 28);
                if index == self.selected {
                    selected = Some(pages.len());
                }
                pages.push(tab);
            } else {
                if index == self.selected {
                    remaining = self.tabs.len();
                }
                self.tabs.push(tab);
            }
        }
        self.selected = remaining;
        Some(Group {
            tabs: pages,
            selected: selected.unwrap_or(0),
            focused: self.focused && selected.is_some(),
            stacked: self.stacked,
        })
    }

    // A window docks back into a particular strip. Reserve its slot before
    // building the split so the normal shared-view logic preserves each page.
    fn reserve_documents(
        &mut self,
        placement: &mut Placement,
        groups: &mut Vec<Option<Group>>,
        layout: &mut Layout,
    ) -> usize {
        let mut windows = 0;
        let mut selected = 0;
        for (i, tab) in std::mem::take(&mut self.tabs).into_iter().enumerate() {
            if matches!(tab.kind, "empty" | "markdown") {
                if self.selected == i {
                    selected = self.tabs.len();
                }
                self.tabs.push(tab);
                continue;
            }
            if let Some(graph) = tab.graph {
                layout.graph_windows.push(crate::GraphWindowState {
                    panel: graph.panel_open.unwrap_or(false),
                    graph: *graph,
                    placement: Some(placement.clone()),
                });
                placement.offset = placement.offset.map(|v| v + 28);
                windows += 1;
                continue;
            }
            let slot = groups
                .iter()
                .position(|g| {
                    g.as_ref()
                        .is_some_and(|g| g.tabs.iter().all(|other| other.path != tab.path))
                })
                .unwrap_or(groups.len());
            if layout.file_windows.contains_key(&tab.path) {
                layout
                    .extra_file_windows
                    .entry(tab.path.clone())
                    .or_default()
                    .push((slot, placement.clone()));
            } else {
                layout.canvas_window_groups.insert(tab.path.clone(), slot);
                layout
                    .file_windows
                    .insert(tab.path.clone(), placement.clone());
            }
            if let Some(Some(group)) = groups.get_mut(slot) {
                group.tabs.push(tab);
            } else {
                groups.push(Some(Group {
                    tabs: vec![tab],
                    selected: 0,
                    focused: false,
                    stacked: false,
                }));
            }
            placement.offset = placement.offset.map(|v| v + 28);
            windows += 1;
        }
        self.selected = selected;
        windows
    }

    fn attach(
        self,
        layout: &mut Layout,
        placement: Placement,
        notes: &mut BTreeSet<String>,
    ) -> usize {
        let start = layout.tabs.len();
        let mut leader = start;
        let mut blanks = Vec::new();
        let mut slots = crate::EmptySlots::default();
        let mut mirrors = BTreeMap::new();
        for (i, tab) in self.tabs.into_iter().enumerate() {
            if tab.kind == "empty" || tab.kind == "markdown" && !notes.insert(tab.path.clone()) {
                if tab.kind == "markdown" {
                    mirrors.insert(blanks.len(), Visit::Path(tab.path));
                }
                slots.insert(layout.tabs.len() - start);
                blanks.push(i == self.selected);
            } else {
                let index = layout.tabs.len();
                if i == self.selected {
                    leader = index;
                }
                if let Some(split) = &mut layout.split {
                    if split.current.is_empty() {
                        layout.active = index;
                    }
                    split.current.push(tab.path.clone());
                }
                if tab.pinned {
                    layout.window_pins.insert(index, true);
                }
                let mut view = tab.note();
                view.detached = true;
                view.window_order = Some(index - start);
                layout.tabs.push(view);
            }
        }
        if start == layout.tabs.len() {
            if !blanks.is_empty() {
                if !blanks.contains(&true) {
                    blanks[0] = true;
                }
                layout.blank_windows.push(BlankWindow {
                    stacked: self.stacked,
                    quick_tabs: Default::default(),
                    search: None,
                    panel: None,
                    mirrors,
                    window: Some(placement),
                    tabs: blanks,
                });
                return 1;
            }
            return 0;
        }
        for view in &mut layout.tabs[start..] {
            view.window = Some(placement.clone());
            view.window_tab = Some(leader);
        }
        if self.stacked {
            layout.window_stacked.insert(leader);
        }
        if !blanks.is_empty() {
            slots.retain_notes(layout.tabs.len() - start);
            layout.window_blanks.insert(leader, blanks);
            layout.window_slots.insert(leader, slots);
        }
        if !mirrors.is_empty() {
            layout.window_mirrors.insert(leader, mirrors);
        }
        1
    }
}

// Source groups are reordered to put the focused pane at strip zero.
// Graph ownership is stored in visual pane numbers, available only once
// the entire split tree (including docking groups) has been constructed.
#[derive(Default)]
struct GraphTabs(Vec<(usize, bool, crate::GraphState)>);

impl GraphTabs {
    fn install(self, layout: &mut Layout) {
        if self.0.is_empty() {
            return;
        }
        let primary = self
            .0
            .iter()
            .position(|(strip, selected, _)| *strip == 0 && *selected)
            .unwrap_or(0);
        layout.graph_slot = (self.0.len() > 1).then_some(primary);
        for (i, (strip, selected, mut graph)) in self.0.into_iter().enumerate() {
            let group = layout.visual_group(strip);
            graph.active = strip == 0 && selected;
            let index = if i == primary {
                if graph.active {
                    layout.right = graph.panel_open.unwrap_or(false);
                } else if layout.split.is_some() {
                    layout.graph_group = Some(group);
                }
                layout.graph = Some(graph);
                0
            } else {
                layout.extra_graphs.push((group, graph));
                layout.extra_graphs.len()
            };
            if strip != 0 && selected {
                layout.peer_graphs.insert(index);
            }
        }
    }
}

pub struct ImportedWorkspace {
    pub sidebars: Option<Sidebars>,
    pub ribbon: Option<RibbonImport>,
    pub skipped_panels: usize,
    pub skipped_buttons: usize,
    pub layout: Layout,
    pub skipped: usize,
    pub tabs: usize,
    pub windows: usize,
    pub docking_groups: usize,
    pub ignored_graph_fields: usize,
    pub docked_pages: usize,
}

impl Vault {
    pub fn preview_workspace_import(
        &self,
        json: &str,
        settings: &Workspace,
        lang: UiLanguage,
    ) -> crate::Result<ImportedWorkspace> {
        let mut plans = self.preview_workspace_set(json, settings, lang)?;
        match plans.pop() {
            Some((None, plan)) => Ok(plan),
            _ => Err(lang
                .text(
                    "Нужна одна раскладка workspace.json",
                    "Supply one workspace.json layout",
                )
                .into()),
        }
    }

    pub fn preview_workspace_set(
        &self,
        json: &str,
        settings: &Workspace,
        lang: UiLanguage,
    ) -> crate::Result<Vec<(Option<String>, ImportedWorkspace)>> {
        self.preview_workspace_destinations(json, settings, lang, false)
    }

    /// The caller explicitly chooses whether the saved layout may contain
    /// HTTP(S) addresses and local media paths. This never loads a destination.
    pub fn preview_workspace_destinations(
        &self,
        json: &str,
        settings: &Workspace,
        lang: UiLanguage,
        include_pages: bool,
    ) -> crate::Result<Vec<(Option<String>, ImportedWorkspace)>> {
        let invalid = lang.text(
            "Нужна копия workspace.json или workspaces.json до 1 МиБ с 1–32 раскладками без повторов имён",
            "Supply workspace.json or workspaces.json up to 1 MiB with 1–32 uniquely named layouts",
        );
        if json.len() > 1024 * 1024 {
            return Err(invalid.into());
        }
        let envelope: Envelope =
            serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|_| invalid)?;
        match (envelope.main, envelope.workspaces) {
            (Some(main), None) => {
                let source = Source {
                    main,
                    floating: envelope.floating,
                    panels: envelope.panels,
                    active: envelope.active,
                };
                Ok(vec![(
                    None,
                    self.import_source(source, include_pages, settings, lang)?,
                )])
            }
            (None, Some(Collection(entries)))
                if !entries.is_empty() && envelope.floating.is_none() =>
            {
                let mut plans = Vec::new();
                let mut total = 0;
                for (name, source) in entries {
                    let name = Layouts::default().available_name_in(&name, None, lang)?;
                    let plan = self
                        .import_source(source, include_pages, settings, lang)
                        .map_err(|e| format!("«{name}» · {e}"))?;
                    total += plan.tabs;
                    if total > 1024 {
                        return Err(lang
                            .text(
                                "В наборе больше 1024 вкладок",
                                "The collection exceeds 1024 tabs",
                            )
                            .into());
                    }
                    plans.push((Some(name), plan));
                }
                Ok(plans)
            }
            _ => Err(invalid.into()),
        }
    }

    fn import_source(
        &self,
        source: Source,
        include_pages: bool,
        settings: &Workspace,
        lang: UiLanguage,
    ) -> crate::Result<ImportedWorkspace> {
        let invalid = lang.text("Некорректная группа вкладок", "Invalid tab group");
        let mut reader = Reader {
            vault: self,
            settings,
            active: source.active.as_deref(),
            include_pages,
            skipped: 0,
            count: 0,
            ignored_graph_fields: 0,
        };
        let tree = reader.tree(&source.main);
        let mut detached = Vec::new();
        let mut skipped_panels = 0;
        let mut panel_sources = BTreeMap::new();
        if let Some(root) = source.floating {
            if root.kind == "floating" {
                for mut window in root.children {
                    if window.kind != "window" {
                        reader.skipped += 1;
                        continue;
                    }
                    let input =
                        panels::take(&mut window, reader.active, settings, &mut skipped_panels);
                    let start = detached.len();
                    let mut cascade = 0;
                    for child in &window.children {
                        if let Some(tree) = reader.tree(child) {
                            tree.collect_windows(&window, &mut cascade, &mut detached);
                        }
                    }
                    if let Some(input) = input {
                        let mut host = None;
                        for (i, (g, _)) in detached.iter().enumerate().skip(start) {
                            if g.tabs
                                .iter()
                                .any(|t| matches!(t.kind, "markdown" | "empty"))
                            {
                                host.get_or_insert(i);
                                if g.focused {
                                    host = Some(i);
                                    break;
                                }
                            }
                        }
                        let i = host.unwrap_or_else(|| {
                            let i = detached.len();
                            Tree::blank().collect_windows(&window, &mut cascade, &mut detached);
                            i
                        });
                        panel_sources.insert(i, input);
                    }
                }
            } else {
                reader.skipped += 1;
            }
        }
        let mut docked = detached
            .iter_mut()
            .filter_map(|(g, placement)| g.extract_pages(placement))
            .collect::<Vec<_>>();
        let docked_pages = docked.iter().map(|g| g.tabs.len()).sum();
        let mut detached = detached
            .into_iter()
            .enumerate()
            .filter(|(_, (group, _))| !group.tabs.is_empty())
            .map(|(i, (group, placement))| (group, placement, panel_sources.remove(&i)))
            .collect::<Vec<_>>();
        let tree = tree
            .or_else(|| (!docked.is_empty()).then(|| Tree::Tabs(docked.remove(0))))
            .or_else(|| (!detached.is_empty()).then(Tree::blank))
            .ok_or(lang.text(
                "Нет доступных вкладок для переноса",
                "No available tabs to import",
            ))?;
        let mut groups = vec![None];
        let mut cuts = Vec::new();
        tree.flatten(0, &mut groups, &mut cuts);
        for group in docked {
            cuts.push((0, false, 850));
            groups.push(Some(group));
        }
        if groups.len() + detached.len() > 32 || reader.count > 256 {
            return Err(lang
                .text(
                    "Предел импорта — 32 группы и 256 вкладок",
                    "Import supports up to 32 groups and 256 tabs",
                )
                .into());
        }
        let active = groups
            .iter()
            .position(|g| g.as_ref().is_some_and(|g| g.focused))
            .unwrap_or(0);
        let mut order: Vec<_> = (0..groups.len()).collect();
        order.swap(0, active);
        groups.swap(0, active);
        let mut layout = Layout::default();
        let original_groups = groups.len();
        let mut windows = 0;
        for (group, placement, _) in &mut detached {
            windows += group.reserve_documents(placement, &mut groups, &mut layout);
        }
        let docking_groups = groups.len() - original_groups;
        for i in original_groups..groups.len() {
            order.push(i);
            cuts.push((0, false, 850));
        }
        let mut notes = BTreeSet::new();
        let mut files = BTreeSet::new();
        let mut branches = Vec::new();
        let mut main_notes = Vec::new();
        let mut graphs = GraphTabs::default();
        let mut pages = Vec::new();
        for (i, group) in groups.into_iter().enumerate() {
            let g = group.ok_or(invalid)?;
            let mut other = Vec::new();
            let mut empty_tabs = Vec::new();
            let mut empty_slots = crate::EmptySlots::default();
            let mut slots = Vec::new();
            let mut shared = Vec::new();
            let mut current = Vec::new();
            let mut chosen = None;
            let mut selected_file = None;
            let mut pins = BTreeSet::new();
            for (j, tab) in g.tabs.iter().enumerate() {
                let selected = j == g.selected;
                if let Some(page) = &tab.destination {
                    let mut page = page.clone();
                    page.selected = selected;
                    pages.push((i, page));
                } else if let Some(graph) = &tab.graph {
                    graphs.0.push((i, selected, (**graph).clone()));
                } else if tab.kind == "empty" {
                    empty_slots.insert(other.len());
                    empty_tabs.push(selected);
                } else if tab.kind == "markdown" {
                    let view = tab.note();
                    if notes.insert(tab.path.clone()) {
                        layout.tabs.push(view.clone());
                    }
                    if selected {
                        chosen = Some(other.len());
                    }
                    current.push(tab.path.clone());
                    other.push(view);
                } else {
                    slots.push((tab.path.clone(), other.len() + empty_tabs.len()));
                    if selected {
                        selected_file = Some(tab.path.clone());
                    }
                    if tab.pinned {
                        pins.insert(tab.path.clone());
                    }
                    let file = tab.file(i == 0 && selected);
                    let first = files.insert(tab.path.clone());
                    if first {
                        match &file {
                            FileView::Board(b) => layout.boards.push(b.clone()),
                            FileView::Base(b) => layout.bases.push(b.clone()),
                            FileView::Pdf(p) => layout.pdfs.push(p.clone()),
                        }
                    }
                    if i >= 2 || !first {
                        shared.push(file);
                    }
                }
            }
            if !pins.is_empty() {
                layout.group_file_pins.insert(i, pins);
            }
            // Peer graphs and pages need a destination underneath them.
            if i != 0 && other.is_empty() && matches!(g.tabs[g.selected].kind, "graph" | "page") {
                if let Some(blank) = empty_tabs.first_mut() {
                    *blank = true;
                } else if let Some((path, _)) = slots.first() {
                    selected_file = Some(path.clone());
                } else {
                    empty_slots.insert(0);
                    empty_tabs.push(true);
                }
            }
            empty_slots.retain_notes(other.len());
            let index = chosen.unwrap_or(0);
            let reading = chosen.and_then(|j| other[j].reading).unwrap_or(false);
            if i == 0 {
                main_notes = current;
                layout.file_slots = slots;
                layout.empty_tabs = empty_tabs;
                layout.empty_slots = empty_slots;
                layout.active = index;
                layout.reading = reading;
                layout.stacked = g.stacked;
                continue;
            }
            let (parent, down, ratio) = cuts[i - 1];
            let split = Split {
                shared,
                selected_file,
                file_slots: slots,
                empty_tabs,
                empty_slots,
                stacked: g.stacked,
                reading,
                ratio,
                down,
                second_active: i == 1 && order.len() == 2 && active == 1,
                current: if i == 1 {
                    std::mem::take(&mut main_notes)
                } else {
                    vec![]
                },
                selected: current.get(index).cloned().unwrap_or_default(),
                other,
                back: vec![],
                ahead: vec![],
            };
            if i == 1 {
                layout.split = Some(split);
            } else {
                branches.push((parent, split));
            }
        }
        if !branches.is_empty() {
            layout.grid = Some(GroupGrid { order, branches });
        }
        graphs.install(&mut layout);
        if pages.len() > 64 {
            return Err(lang
                .text(
                    "Допускается до 64 веб- и медиавкладок в раскладке",
                    "At most 64 web and media tabs per workspace",
                )
                .into());
        }
        for (strip, mut page) in pages {
            page.group = layout.visual_group(strip);
            layout.pages.push(page);
        }
        let mut pending = Vec::new();
        for (group, placement, input) in detached {
            let start = layout.tabs.len();
            let blank = layout.blank_windows.len();
            windows += group.attach(&mut layout, placement, &mut notes);
            if let Some(input) = input {
                let leader = layout.tabs.get(start).and_then(|t| t.window_tab);
                pending.push((leader, blank, input));
            }
        }
        for (leader, blank, input) in pending {
            if let Some(nav) = input.navigation(settings, &mut skipped_panels) {
                if let Some(i) = leader {
                    layout.window_searches.insert(i, nav);
                } else if let Some(w) = layout.blank_windows.get_mut(blank) {
                    w.search = Some(nav);
                } else {
                    skipped_panels += 1;
                }
            }
            if let Some(panel) = input.resolve(&layout, settings, &mut skipped_panels) {
                if let Some(i) = leader {
                    layout.window_panels.insert(i, panel);
                } else if let Some(w) = layout.blank_windows.get_mut(blank) {
                    w.panel = Some(panel);
                } else {
                    skipped_panels += 1;
                }
            }
        }
        if windows > 32 || original_groups + docking_groups > 32 {
            return Err(lang
                .text(
                    "Предел импорта — 32 отдельных окна и 32 группы",
                    "Import supports up to 32 detached windows and 32 groups",
                )
                .into());
        }
        let panels = source.panels;
        let mut read = |panel| match panel {
            Some(Panel::Tree(tree)) => Some(*tree),
            Some(Panel::Unsupported(_)) => {
                skipped_panels += 1;
                None
            }
            None => None,
        };
        let left = read(panels.left);
        let right = read(panels.right);
        let present = left.is_some() || right.is_some();
        let sidebars = Sidebars::from_nodes(left, right, reader.active, &mut layout, settings);
        if let Some(sidebars) = &sidebars {
            layout.main_panel.file_order = sidebars.display.file_order;
            layout.main_panel.follow_file = sidebars.display.follow_file;
            layout.main_panel.search_display = sidebars.display.search_display();
        }
        skipped_panels += sidebars
            .as_ref()
            .map_or(usize::from(present), |s| s.ignored);
        let (ribbon, skipped_buttons) = match panels.ribbon {
            Some(Ribbon::Buttons { buttons }) => {
                let ignored = buttons.ignored;
                ((!buttons.buttons.is_empty()).then_some(buttons), ignored)
            }
            Some(Ribbon::Unsupported(_)) => (None, 1),
            None => (None, 0),
        };
        Layouts {
            last: Some(layout.clone()),
            ..Default::default()
        }
        .validate()?;
        Ok(ImportedWorkspace {
            sidebars,
            ribbon,
            skipped_panels,
            skipped_buttons,
            layout,
            skipped: reader.skipped,
            docked_pages,
            ignored_graph_fields: reader.ignored_graph_fields,
            tabs: reader.count,
            windows,
            docking_groups,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floating_navigation_remembers_collapsed_tab_without_importing_query() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("A.md"), "A").unwrap();
        let v = Vault::open(root.path()).unwrap();
        let mut settings = Workspace {
            files_enabled: true,
            search_enabled: true,
            bookmarks_enabled: true,
            ..Default::default()
        };
        let source = json!({
            "main":{"type":"leaf","state":{"type":"empty"}},
            "left":{"type":"tabs","children":[{"type":"leaf","state":{"type":"search","state":{
                "sortOrder":"byModifiedTime","extraContext":true,"explainSearch":true
            }}}]},
            "active":"focused-search",
            "floating":{"type":"floating","children":[
                {"type":"window","children":[
                    {"type":"tabs","currentTab":0,"width":314,"collapsed":true,"children":[
                        {"type":"leaf","state":{"type":"file-explorer","state":{"sortOrder":"byCreatedTimeReverse","autoReveal":false}}},
                        {"type":"leaf","state":{"type":"markdown","state":{"file":"A.md"}}},
                        {"type":"leaf","id":"focused-search","state":{"type":"search","state":{"query":"private-marker","matchingCase":true,
                        "sortOrder":"alphabeticalReverse","extraContext":false,"collapseAll":true}}}
                    ]}
                ]},
                {"type":"window","right":{"type":"tabs","width":275,"children":[
                    {"type":"leaf","state":{"type":"bookmarks"}}
                ]}}
            ]}
        });
        let plan = v
            .preview_workspace_import(&source.to_string(), &settings, UiLanguage::En)
            .unwrap();
        let layout = &plan.layout;
        let nav = layout.window_searches.values().next().unwrap();
        assert_eq!(nav.navigation_key(), Some("search"));
        assert_eq!(nav.width, Some(314));
        assert_eq!(nav.file_order, Some(crate::TreeOrder::CreatedOldest));
        let base = layout.main_panel.search_display;
        let local = nav.search_display;
        assert_eq!(local.explain, None);
        assert_eq!(local.extended, Some(false));
        let effective = local.over(base).resolve(&settings.search);
        assert_eq!(effective.order, crate::SearchOrder::NameDescending);
        assert!(effective.collapsed && effective.explain && !effective.extended);
        let round_trip: Layout =
            serde_json::from_str(&serde_json::to_string(layout).unwrap()).unwrap();
        assert_eq!(
            round_trip
                .window_searches
                .values()
                .next()
                .unwrap()
                .search_display,
            local
        );
        assert_eq!(nav.follow_file, Some(false));
        assert_eq!(layout.main_panel.file_order, None);
        assert_eq!(layout.main_panel.follow_file, None);
        assert!(nav.case_sensitive && !nav.visible && !nav.files_visible && !nav.bookmarks_visible);
        assert!(nav.query.is_empty());
        assert!(
            !serde_json::to_string(layout)
                .unwrap()
                .contains("private-marker")
        );
        let marks = layout.blank_windows[0].search.as_ref().unwrap();
        assert_eq!(marks.file_order, None);
        assert!(marks.search_display.inherited());
        assert_eq!(marks.search_display.over(base), base);
        assert_eq!(marks.follow_file, None);
        assert!(marks.bookmarks_visible && marks.width == Some(275));
        assert_eq!(plan.windows, 2);
        assert_eq!(plan.skipped_panels, 0);
        settings.search_enabled = false;
        settings.bookmarks_enabled = false;
        let plan = v
            .preview_workspace_import(&source.to_string(), &settings, UiLanguage::En)
            .unwrap();
        assert_eq!(plan.windows, 1);
        assert_eq!(
            plan.layout
                .window_searches
                .values()
                .next()
                .unwrap()
                .navigation_key(),
            Some("files")
        );
        assert_eq!(plan.skipped_panels, 2);
    }

    #[test]
    fn floating_inspectors_keep_their_own_sources_and_selection() {
        let root = tempfile::tempdir().unwrap();
        for path in ["A.md", "B.md", "C.md"] {
            std::fs::write(root.path().join(path), "note").unwrap();
        }
        let v = Vault::open(root.path()).unwrap();
        let settings = Workspace {
            backlinks: true,
            outgoing: true,
            outline: true,
            ..Default::default()
        };
        let source = json!({
            "main":{"type":"leaf","state":{"type":"markdown","state":{"file":"A.md"}}},
            "floating":{"type":"floating","children":[
                {"type":"window","children":[{"type":"split","children":[
                    {"type":"tabs","currentTab":1,"children":[
                        {"type":"leaf","pinned":true,"state":{"type":"outgoing-link","state":{"file":"C.md","linksCollapsed":true}}},
                        {"type":"leaf","state":{"type":"markdown","state":{"file":"B.md"}}}
                    ]},
                    {"type":"tabs","children":[
                        {"type":"leaf","state":{"type":"backlink","pinned":true,"state":{"file":"A.md","extraContext":true}}}
                    ]}
                ]}]},
                {"type":"window","children":[{"type":"leaf","state":{"type":"markdown","state":{"file":"C.md"}}}]},
                {"type":"window","children":[{"type":"tabs","width":285,"children":[
                    {"type":"leaf","state":{"type":"outline","pinned":true,"state":{"file":"B.md"}}}
                ]}]}
            ]}
        });
        let plan = v
            .preview_workspace_import(&source.to_string(), &settings, UiLanguage::En)
            .unwrap();
        let layout = &plan.layout;
        assert_eq!((plan.windows, plan.skipped, plan.skipped_panels), (3, 0, 0));
        let b = layout.tabs.iter().position(|t| t.path == "B.md").unwrap();
        let panel = &layout.window_panels[&b];
        assert_eq!(panel.target(crate::RightTab::Backlinks).unwrap(), "A.md");
        assert_eq!(panel.target(crate::RightTab::Outgoing).unwrap(), "C.md");
        assert!(panel.outgoing_folded && panel.backlink_options.expanded);
        let blank = layout.blank_windows[0].panel.as_ref().unwrap();
        assert_eq!(blank.width, Some(285));
        assert_eq!(blank.target(crate::RightTab::Outline).unwrap(), "B.md");
        assert!(layout.link_pin.is_none() && layout.outgoing_pin.is_none());
    }

    #[test]
    fn inspector_pins_require_explicit_matching_imported_notes() {
        let root = tempfile::tempdir().unwrap();
        for path in ["A.md", "B.md", "Closed.md"] {
            std::fs::write(root.path().join(path), "note").unwrap();
        }
        let v = Vault::open(root.path()).unwrap();
        let mut settings = Workspace {
            backlinks: true,
            outgoing: true,
            outline: true,
            properties: true,
            footnotes: true,
            ..Default::default()
        };
        let mut source = json!({
            "main":{"type":"tabs","children":[
                {"type":"leaf","state":{"type":"markdown","state":{"file":"A.md"}}},
                {"type":"leaf","state":{"type":"markdown","state":{"file":"B.md"}}}
            ]},
            "right":{"type":"tabs","children":[
                {"type":"leaf","state":{"type":"backlink","pinned":true,"state":{"file":"A.md"}}},
                {"type":"leaf","pinned":true,"state":{"type":"outgoing-link","state":{"file":"A.md"}}},
                {"type":"leaf","pinned":true,"state":{"type":"outline","state":{"file":"B.md"}}},
                {"type":"leaf","state":{"type":"file-properties","state":{"file":"A.md"}}},
                {"type":"leaf","pinned":true,"state":{"type":"footnotes","state":{"file":"Closed.md"}}}
            ]}
        });
        let standalone = Sidebars::parse(&source.to_string()).unwrap();
        assert!(!format!("{standalone:?}").contains(".md"));
        let plan = v
            .preview_workspace_import(&source.to_string(), &settings, UiLanguage::En)
            .unwrap();
        assert_eq!(plan.layout.link_pin.as_deref(), Some("A.md"));
        assert_eq!(plan.layout.outline_pin.as_deref(), Some("B.md"));
        assert!(plan.layout.property_pin.is_none() && plan.layout.footnote_pin.is_none());
        assert_eq!(plan.skipped_panels, 1);
        assert_eq!(plan.layout.tabs.len(), 2);

        settings.outline = false;
        let panels = &mut source["right"]["children"];
        panels[1]["state"]["state"]["file"] = json!("B.md");
        panels[3]["pinned"] = json!(true);
        panels[4]["state"]["state"]["file"] = json!("A.md");
        let plan = v
            .preview_workspace_import(&source.to_string(), &settings, UiLanguage::En)
            .unwrap();
        assert_eq!(plan.layout.link_pin.as_deref(), Some("A.md"));
        assert_eq!(
            plan.layout.outgoing_target().map(String::as_str),
            Some("B.md")
        );
        assert!(plan.layout.outline_pin.is_none());
        assert_eq!(plan.layout.property_pin.as_deref(), Some("A.md"));
        assert_eq!(plan.layout.footnote_pin.as_deref(), Some("A.md"));
        assert_eq!(plan.skipped_panels, 1);
    }

    #[test]
    fn layout_search_keeps_only_display_options_and_inherits_missing_fields() {
        let root = tempfile::tempdir().unwrap();
        let v = Vault::open(root.path()).unwrap();
        let mut settings = Workspace::default();
        settings.search.explain = true;
        settings.search.extended = true;
        settings.search.excluded = "private-folder".into();
        settings.search.recent.push("personal-history".into());
        let source = json!({
            "main":{"type":"leaf","state":{"type":"empty"}},
            "left":{"type":"tabs","children":[{"type":"leaf","state":{"type":"search","state":{
                "sortOrder":"alphabeticalReverse","explainSearch":false,"collapseAll":true,
                "query":"private-marker","excluded":"ignored"
            }}}]}
        });
        let plan = v
            .preview_workspace_import(&source.to_string(), &settings, UiLanguage::En)
            .unwrap();
        let saved = serde_json::to_string(&plan.layout).unwrap();
        for marker in ["private-marker", "private-folder", "personal-history"] {
            assert!(!saved.contains(marker));
        }
        let restored: Layout = serde_json::from_str(&saved).unwrap();
        let local = restored.main_panel.search_display;
        assert_eq!(local.extended, None);
        assert_eq!(local.explain, Some(false));
        let effective = local.preferences(&settings.search);
        assert_eq!(effective.order, crate::SearchOrder::NameDescending);
        assert!(!effective.explain && effective.collapsed && effective.extended);
        assert_eq!(effective.excluded, settings.search.excluded);
        assert_eq!(effective.recent, settings.search.recent);
        settings.search.extended = false;
        assert!(!local.resolve(&settings.search).extended);
        assert!(settings.search.explain);
        let old: crate::MainPanel = serde_json::from_str("{}").unwrap();
        assert_eq!(
            old.search_display.preferences(&settings.search),
            settings.search
        );
        assert!(
            serde_json::to_value(old)
                .unwrap()
                .get("search_display")
                .is_none()
        );
    }

    #[test]
    fn explorer_preferences_belong_to_each_imported_layout() {
        let root = tempfile::tempdir().unwrap();
        let v = Vault::open(root.path()).unwrap();
        let current = Workspace {
            tree_order: Some(crate::TreeOrder::Reverse),
            follow_active_file: true,
            ..Default::default()
        };
        let source = json!({"workspaces":{
            "A":{"main":{"type":"leaf","state":{"type":"empty"}},"left":{"type":"tabs","children":[
                {"type":"leaf","state":{"type":"file-explorer","state":{"sortOrder":"alphabetical","autoReveal":false}}}
            ]}},
            "B":{"main":{"type":"leaf","state":{"type":"empty"}},"right":{"type":"tabs","children":[
                {"type":"leaf","state":{"type":"file-explorer","state":{"sortOrder":"byCreatedTime"}}}
            ]}},
            "C":{"main":{"type":"leaf","state":{"type":"empty"}}}
        }});
        let plans = v
            .preview_workspace_set(&source.to_string(), &current, UiLanguage::En)
            .unwrap();
        for ((_, plan), expected) in plans.iter().zip([
            (Some(crate::TreeOrder::Name), Some(false)),
            (Some(crate::TreeOrder::CreatedNewest), None),
            (None, None),
        ]) {
            let serialized = serde_json::to_string(&plan.layout).unwrap();
            let saved: Layout = serde_json::from_str(&serialized).unwrap();
            assert_eq!(
                (saved.main_panel.file_order, saved.main_panel.follow_file),
                expected
            );
        }
        let legacy: crate::MainPanel = serde_json::from_str("{}").unwrap();
        assert_eq!((legacy.file_order, legacy.follow_file), (None, None));
        assert_eq!(current.tree_order, Some(crate::TreeOrder::Reverse));
        assert!(current.follow_active_file);
    }

    #[test]
    fn destinations_require_opt_in_and_keep_group_and_time() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("clip.mp4"), b"synthetic").unwrap();
        let v = Vault::open(root.path()).unwrap();
        let settings = Workspace {
            web: true,
            ..Default::default()
        };
        let source = json!({
            "active":"web",
            "main":{"type":"tabs","children":[
                {"type":"leaf","state":{"type":"empty"}},
                {"type":"leaf","id":"web","pinned":true,"state":{"type":"webviewer","state":{"url":"https://example.invalid/a#section"}}},
                {"type":"leaf","state":{"type":"webviewer","state":{"url":"https://name:pw@example.invalid"}}},
                {"type":"leaf","state":{"type":"webviewer","state":{"url":"file:///local"}}},
                {"type":"leaf","state":{"type":"video","state":{"file":"missing.mp4"}}},
                {"type":"leaf","state":{"type":"video","state":{"file":"clip.mp4#t=7,1"}}}
            ]},
            "floating":{"type":"floating","children":[{"type":"window","children":[
                {"type":"tabs","currentTab":1,"children":[
                    {"type":"leaf","state":{"type":"webviewer","state":{"url":"https://example.invalid/a#section"}}},
                    {"type":"leaf","state":{"type":"video","state":{"file":"clip.mp4","subpath":"#t=2,5"}}}
                ]}
            ]}]}
        }).to_string();
        let plain = v
            .preview_workspace_import(&source, &settings, UiLanguage::En)
            .unwrap();
        assert_eq!((plain.tabs, plain.skipped), (1, 7));
        assert!(plain.layout.pages.is_empty());
        let plans = v
            .preview_workspace_destinations(&source, &settings, UiLanguage::En, true)
            .unwrap();
        let plan = &plans[0].1;
        assert_eq!((plan.tabs, plan.skipped, plan.docked_pages), (4, 4, 2));
        let pages = &plan.layout.pages;
        assert_eq!(pages.len(), 3);
        assert!(pages[0].pinned && pages[0].selected);
        assert!(pages[0].window.is_none());
        assert_eq!(pages[1].window.as_ref().unwrap().offset, [48, 48]);
        assert_eq!(pages[2].window.as_ref().unwrap().offset, [76, 76]);
        assert_eq!(pages[0].target, pages[1].target);
        assert_eq!((pages[0].group, pages[1].group, pages[2].group), (1, 2, 2));
        assert!(!pages[1].selected && pages[2].selected);
        assert_eq!(pages[2].video_time.as_deref(), Some("#t=2.000,5.000"));
        let disabled = Workspace {
            web: false,
            ..settings
        };
        let plans = v
            .preview_workspace_destinations(&source, &disabled, UiLanguage::En, true)
            .unwrap();
        assert_eq!(plans[0].1.layout.pages.len(), 1);
        assert_eq!(plans[0].1.layout.pages[0].target, "clip.mp4");
    }

    #[test]
    fn destination_limit_rejects_the_whole_workspace_set() {
        let root = tempfile::tempdir().unwrap();
        let v = Vault::open(root.path()).unwrap();
        let settings = Workspace {
            web: true,
            ..Default::default()
        };
        let leaf = json!({"type":"leaf","state":{"type":"webviewer","state":{"url":"https://example.invalid/"}}});
        for count in [64, 65] {
            let source=json!({"workspaces":{"A":{"main":{"type":"tabs","children":vec![leaf.clone();count]}}}}).to_string();
            let plans = v.preview_workspace_destinations(&source, &settings, UiLanguage::En, true);
            assert_eq!(plans.is_ok(), count == 64);
        }
    }

    #[test]
    fn graphs_keep_their_pane_selection_order_and_detached_placement() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("A.md"), "A").unwrap();
        let v = Vault::open(root.path()).unwrap();
        let settings = Workspace {
            graph: true,
            ..Default::default()
        };
        let source = json!({
            "active":"local",
            "main":{"type":"split","direction":"vertical","children":[
                {"type":"leaf","state":{"type":"graph","state":{"search":"left"}}},
                {"type":"tabs","children":[
                    {"type":"leaf","state":{"type":"graph","state":{}}},
                    {"type":"leaf","id":"local","state":{"type":"localgraph","pinned":true,"state":{
                        "file":"A.md","options":{"localJumps":3,"localBacklinks":false,"close":false}
                    }}}
                ]}
            ]},
            "floating":{"type":"floating","children":[{"type":"window","x":71,"y":122,
                "children":[{"type":"leaf","state":{"type":"graph","state":{"scale":1.5,"future":true}}}]
            }]}
        });
        let plan = v
            .preview_workspace_import(&source.to_string(), &settings, UiLanguage::En)
            .unwrap();
        assert_eq!(
            (
                plan.tabs,
                plan.skipped,
                plan.windows,
                plan.ignored_graph_fields
            ),
            (4, 0, 1, 1)
        );
        let layout = plan.layout;
        let local = layout.graph.as_ref().unwrap();
        assert!(local.active && local.tab_pinned && layout.right);
        assert_eq!(local.options.local.as_deref(), Some("A.md"));
        assert_eq!(local.options.depth, 3);
        assert!(!local.options.incoming);
        assert_eq!(layout.active_group(), 2);
        assert_eq!(layout.graph_slot, Some(1));
        assert_eq!(layout.extra_graphs[0].0, 2);
        assert_eq!(layout.extra_graphs[1].0, 1);
        assert_eq!(layout.extra_graphs[1].1.options.query, "left");
        assert_eq!(layout.peer_graphs, BTreeSet::from([2]));
        let detached = &layout.graph_windows[0];
        assert_eq!(detached.graph.zoom, 1.5);
        assert_eq!(detached.placement.as_ref().unwrap().offset, [71, 122]);
    }

    #[test]
    fn workspace_set_skips_bad_graphs_without_discarding_notes() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("A.md"), "A").unwrap();
        let v = Vault::open(root.path()).unwrap();
        let source = json!({"workspaces":{"One":{"main":{"type":"tabs","children":[
            {"type":"leaf","state":{"type":"markdown","state":{"file":"A.md"}}},
            {"type":"leaf","state":{"type":"localgraph","state":{"file":"missing.md"}}},
            {"type":"leaf","state":{"type":"localgraph","state":{"file":"A.md","localJumps":0}}},
            {"type":"leaf","state":{"type":"graph","state":{"scale":-1}}},
            {"type":"leaf","state":{"type":"localgraph","state":{"file":"A.md","localJumps":4}}}
        ]}}}});
        for graph in [true, false] {
            let settings = Workspace {
                graph,
                ..Default::default()
            };
            let plans = v
                .preview_workspace_set(&source.to_string(), &settings, UiLanguage::En)
                .unwrap();
            let plan = &plans[0].1;
            assert_eq!(plan.layout.tabs[0].path, "A.md");
            assert_eq!(plan.skipped, if graph { 3 } else { 4 });
            assert_eq!(plan.layout.graph.is_some(), graph);
            if let Some(g) = &plan.layout.graph {
                assert!(!g.active);
                assert_eq!(g.options.depth, 4);
            }
        }
    }
}
