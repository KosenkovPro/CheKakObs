//! Read only sidebar structure from a supplied layout, without loading files or plugins.
use crate::{SearchOrder, SidebarTabs, TreeOrder, shortcut_import::UniqueEntries};
use serde::Deserialize;

#[derive(Deserialize)]
struct Source {
    left: Option<Node>,
    right: Option<Node>,
}

#[derive(Deserialize)]
pub(crate) struct Node {
    id: Option<serde_json::Value>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    children: Vec<Node>,
    state: Option<Leaf>,
    pinned: Option<serde_json::Value>,
    #[serde(rename = "currentTab")]
    current: Option<usize>,
    width: Option<f64>,
    dimension: Option<f64>,
    direction: Option<String>,
    collapsed: Option<bool>,
}

#[derive(Deserialize)]
struct Leaf {
    pinned: Option<serde_json::Value>,
    state: Option<LeafState>,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LeafState {
    Map(UniqueEntries<serde_json::Value>),
    Unsupported(serde::de::IgnoredAny),
}

/// Only presentation settings survive parsing. Never keep paths, search
/// terms, plugin payloads or filters from a supplied workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayOptions {
    pub file_order: Option<TreeOrder>,
    pub follow_file: Option<bool>,
    pub search_order: Option<SearchOrder>,
    pub backlink_order: Option<SearchOrder>,
    pub backlink_context: Option<bool>,
    pub backlink_collapse: Option<bool>,
    pub backlink_folded: Option<bool>,
    pub mentions_folded: Option<bool>,
    pub outgoing_folded: Option<bool>,
    pub match_case: Option<bool>,
    pub explain: Option<bool>,
    pub collapse: Option<bool>,
    pub context: Option<bool>,
    pub tag_tree: Option<bool>,
    /// (by frequency, reversed)
    pub tag_order: Option<(bool, bool)>,
    pub property_order: Option<(bool, bool)>,
}

fn document_order(order: &str) -> Option<(TreeOrder, SearchOrder)> {
    Some(match order {
        "alphabetical" => (TreeOrder::Name, SearchOrder::Name),
        "alphabeticalReverse" => (TreeOrder::Reverse, SearchOrder::NameDescending),
        "byModifiedTime" => (TreeOrder::ModifiedNewest, SearchOrder::ModifiedNewest),
        "byModifiedTimeReverse" => (TreeOrder::ModifiedOldest, SearchOrder::ModifiedOldest),
        "byCreatedTime" => (TreeOrder::CreatedNewest, SearchOrder::CreatedNewest),
        "byCreatedTimeReverse" => (TreeOrder::CreatedOldest, SearchOrder::CreatedOldest),
        _ => return None,
    })
}

impl DisplayOptions {
    pub(crate) fn search_display(&self) -> crate::LayoutSearch {
        crate::LayoutSearch {
            order: self.search_order,
            explain: self.explain,
            collapsed: self.collapse,
            extended: self.context,
        }
    }
    /// Only patch presentation. An independent mention panel keeps its own
    /// order, context, exceptions and query when linked results are changed.
    pub fn apply_links(&self, panel: &mut crate::MainPanel) {
        let linked = &mut panel.backlink_options;
        if let Some(order) = self.backlink_order {
            linked.order = order;
        }
        if let Some(expanded) = self.backlink_context {
            linked.expanded = expanded;
        }
        if let Some(collapsed) = self.backlink_collapse {
            linked.collapsed = collapsed;
        }
        if let Some(folded) = self.backlink_folded {
            linked.folded[0] = folded;
        }
        if let Some(folded) = self.mentions_folded {
            panel.mention_options.as_mut().unwrap_or(linked).folded[1] = folded;
        }
        if let Some(folded) = self.outgoing_folded {
            panel.outgoing_folded = folded;
        }
    }

    fn read(&mut self, key: &str, options: &LeafState) -> usize {
        let LeafState::Map(UniqueEntries(map)) = options else {
            return 1;
        };
        let mut ignored = 0;
        let mut flag = |name: &str| {
            let value = map.get(name)?;
            let result = value.as_bool();
            if result.is_none() {
                ignored += 1;
            }
            result
        };
        match key {
            "files" => self.follow_file = flag("autoReveal"),
            "search" => {
                self.match_case = flag("matchingCase");
                self.explain = flag("explainSearch");
                self.collapse = flag("collapseAll");
                self.context = flag("extraContext");
            }
            "backlinks" => {
                self.backlink_context = flag("extraContext");
                self.backlink_collapse = flag("collapseAll");
                self.backlink_folded = flag("backlinkCollapsed");
                self.mentions_folded = flag("unlinkedCollapsed");
            }
            "outgoing" => {
                self.outgoing_folded = flag("linksCollapsed");
                return ignored;
            }
            "tags" => self.tag_tree = flag("useHierarchy"),
            "all-properties" => (),
            _ => return 0,
        }
        let Some(order) = map.get("sortOrder") else {
            return ignored;
        };
        let order = order.as_str().unwrap_or_default();
        match key {
            "files" => self.file_order = document_order(order).map(|p| p.0),
            "search" if order == "byRelevance" => self.search_order = Some(SearchOrder::Relevance),
            "search" => self.search_order = document_order(order).map(|p| p.1),
            "backlinks" => self.backlink_order = document_order(order).map(|p| p.1),
            "tags" | "all-properties" => {
                let target = if key == "tags" {
                    &mut self.tag_order
                } else {
                    &mut self.property_order
                };
                *target = match order {
                    "alphabetical" => Some((false, false)),
                    "alphabeticalReverse" => Some((false, true)),
                    "frequency" => Some((true, false)),
                    "frequencyReverse" => Some((true, true)),
                    _ => None,
                }
            }
            _ => unreachable!(),
        }
        ignored
            + usize::from(match key {
                "files" => self.file_order.is_none(),
                "search" => self.search_order.is_none(),
                "backlinks" => self.backlink_order.is_none(),
                "tags" => self.tag_order.is_none(),
                _ => self.property_order.is_none(),
            })
    }
}

impl Node {
    pub(crate) fn join(mut root: Self, next: Self) -> Self {
        if root.kind == "split" {
            root.children.push(next);
            return root;
        }
        Self {
            id: None,
            kind: "split".to_owned(),
            width: root.width,
            collapsed: root.collapsed,
            children: vec![root, next],
            state: None,
            pinned: None,
            current: None,
            direction: None,
            dimension: None,
        }
    }

    fn navigation_share(&self) -> Option<u8> {
        if self.kind != "split" || self.direction.as_deref() != Some("horizontal") {
            return None;
        }
        let [first, second] = self.children.as_slice() else {
            return None;
        };
        let classify = |group: &Node| {
            if group.kind != "tabs" {
                return None;
            }
            let mut keys = group
                .children
                .iter()
                .filter_map(Node::key)
                .map(|key| SidebarTabs::NAVIGATION.contains(&key));
            let nav = keys.next()?;
            keys.all(|v| v == nav).then_some(nav)
        };
        let first_nav = classify(first)?;
        if first_nav == classify(second)? {
            return None;
        }
        let (nav, other) = if first_nav {
            (first, second)
        } else {
            (second, first)
        };
        let weight = |node: &Node| node.dimension.filter(|n| (0.01..=10000.).contains(n));
        let share = match (weight(nav), weight(other)) {
            (Some(a), Some(b)) => 100. * a / (a + b),
            (Some(a), None) if a < 100. => a,
            (None, Some(b)) if b < 100. => 100. - b,
            _ => return None,
        };
        Some(share.round().clamp(20., 80.) as u8)
    }

    fn key(&self) -> Option<&'static str> {
        if self.kind != "leaf" {
            return None;
        }
        Some(match self.state.as_ref()?.kind.as_str() {
            "file-explorer" => "files",
            "search" => "search",
            "bookmarks" => "bookmarks",
            "backlink" => "backlinks",
            "outgoing-link" => "outgoing",
            "tag" => "tags",
            "outline" => "outline",
            "file-properties" => "properties",
            "all-properties" => "all-properties",
            "footnotes" => "footnotes",
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Geometry {
    pub width: Option<f64>,
    pub collapsed: Option<bool>,
}

impl Geometry {
    pub fn width_px(self) -> Option<u16> {
        self.width
            .map(|width| width.round().clamp(160., 600.) as u16)
    }
}

#[derive(Debug, Default)]
pub struct Sidebars {
    physical: [Geometry; 2],
    pub display: DisplayOptions,
    inspected: Vec<&'static str>,
    pub navigation: Vec<&'static str>,
    pub inspector: Vec<(&'static str, bool)>,
    pub navigation_right: Option<bool>,
    pub navigation_percent: Option<u8>,
    /// Explicit leaf selections in source order. Keep the two property views
    /// distinct even though both occupy the same tab in the desktop.
    pub active: Vec<(&'static str, bool)>,
    pub ignored: usize,
}

impl Sidebars {
    pub fn parse(source: &str) -> Option<Self> {
        if source.len() > 65536 {
            return None;
        }
        let doc: Source =
            serde_json::from_str(source.strip_prefix('\u{feff}').unwrap_or(source)).ok()?;
        Self::read_nodes(doc.left, doc.right, None, None)
    }

    pub(crate) fn from_nodes(
        left: Option<Node>,
        right: Option<Node>,
        active: Option<&str>,
        layout: &mut crate::Layout,
        settings: &crate::Workspace,
    ) -> Option<Self> {
        use crate::RightTab::*;
        let mut requests = Vec::new();
        let mut out = Self::read_nodes(left, right, active, Some(&mut requests))?;
        let mut pins = out.resolve_pins(requests, layout, settings);
        layout.link_pin = pins.remove(&Backlinks);
        layout.outgoing_pin = pins.remove(&Outgoing);
        layout.outline_pin = pins.remove(&Outline);
        layout.property_pin = pins.remove(&Properties);
        layout.footnote_pin = pins.remove(&Footnotes);
        Some(out)
    }

    pub(crate) fn resolve_pins(
        &mut self,
        requests: Vec<(&'static str, String)>,
        layout: &crate::Layout,
        settings: &crate::Workspace,
    ) -> std::collections::BTreeMap<crate::RightTab, String> {
        let mut targets = std::collections::BTreeMap::<_, Vec<String>>::new();
        for (key, path) in requests {
            if let Some(kind) = Self::inspector_kind(key, settings) {
                targets.entry(kind).or_default().push(path);
            } else {
                self.ignored += 1;
            }
        }
        let mut pins = std::collections::BTreeMap::new();
        for (kind, paths) in targets {
            let Some(first) = paths.first() else { continue };
            if paths.iter().all(|p| p == first)
                && let Some(tab) = layout.tabs.iter().find(|t| t.path == *first)
            {
                pins.insert(kind, tab.path.clone());
            } else {
                self.ignored += paths.len();
            }
        }
        pins
    }

    pub(crate) fn inspector_kind(
        key: &str,
        settings: &crate::Workspace,
    ) -> Option<crate::RightTab> {
        use crate::RightTab::*;
        Some(match key {
            "backlinks" if settings.backlinks => Backlinks,
            "outgoing" if settings.outgoing => Outgoing,
            "outline" if settings.outline => Outline,
            "properties" | "all-properties" if settings.properties => Properties,
            "footnotes" if settings.footnotes => Footnotes,
            "tags" if settings.tags => Tags,
            _ => return None,
        })
    }

    pub(crate) fn read_nodes(
        left: Option<Node>,
        right: Option<Node>,
        active: Option<&str>,
        mut pins: Option<&mut Vec<(&'static str, String)>>,
    ) -> Option<Self> {
        let mut out = Self::default();
        for (root, right) in [(left, false), (right, true)] {
            if let Some(node) = root {
                if matches!(node.kind.as_str(), "split" | "tabs") {
                    if node
                        .width
                        .is_some_and(|width| !width.is_finite() || width <= 0.)
                    {
                        return None;
                    }
                    out.physical[usize::from(right)] = Geometry {
                        width: node.width,
                        collapsed: node.collapsed,
                    };
                }
                if let Some(percent) = node.navigation_share() {
                    out.navigation_percent = Some(percent);
                }
                out.visit(&node, right, 0, active, pins.as_deref_mut())?;
            }
        }
        (!out.navigation.is_empty()
            || !out.inspector.is_empty()
            || out.physical.iter().any(|g| *g != Geometry::default()))
        .then_some(out)
    }

    /// The desktop stores sizes by group, not screen edge. A partial input may
    /// omit the navigation tabs, in which case use the active layout's side.
    pub fn geometry(&self, current_navigation_right: bool) -> [Geometry; 2] {
        let right = self.navigation_right.unwrap_or(current_navigation_right);
        [
            self.physical[usize::from(right)],
            self.physical[usize::from(!right)],
        ]
    }

    fn visit(
        &mut self,
        node: &Node,
        right: bool,
        depth: usize,
        active: Option<&str>,
        mut pins: Option<&mut Vec<(&'static str, String)>>,
    ) -> Option<()> {
        if depth > 16 {
            return None;
        }
        match node.kind.as_str() {
            "split" | "tabs" => {
                if node.kind == "tabs" {
                    // Index unfiltered children. A focused built-in leaf takes
                    // precedence over a stale currentTab from the same strip.
                    let focused = active.filter(|id| !id.is_empty()).and_then(|id| {
                        node.children
                            .iter()
                            .find(|child| child.id.as_ref().and_then(|v| v.as_str()) == Some(id))
                            .and_then(Node::key)
                    });
                    if let Some(key) = focused {
                        self.active.insert(0, (key, right));
                    } else if let Some(index) = node
                        .current
                        .or_else(|| (pins.is_some() && !node.children.is_empty()).then_some(0))
                    {
                        match node.children.get(index) {
                            Some(child) => {
                                if let Some(key) = child.key() {
                                    self.active.push((key, right));
                                }
                            }
                            None => self.ignored += 1,
                        }
                    }
                }
                for child in &node.children {
                    self.visit(child, right, depth + 1, active, pins.as_deref_mut())?;
                }
            }
            "leaf" => {
                let Some(key) = node.key() else {
                    self.ignored += 1;
                    return Some(());
                };
                if let Some(requests) = pins
                    && matches!(
                        key,
                        "backlinks" | "outgoing" | "outline" | "properties" | "footnotes"
                    )
                    && let Some(leaf) = &node.state
                    && let Some(flag) = node.pinned.as_ref().or(leaf.pinned.as_ref())
                {
                    match flag.as_bool() {
                        Some(false) => (),
                        Some(true) => {
                            if let Some(LeafState::Map(UniqueEntries(fields))) = &leaf.state
                                && let Some(file) = fields.get("file").and_then(|v| v.as_str())
                            {
                                requests.push((key, file.to_owned()));
                            } else {
                                self.ignored += 1;
                            }
                        }
                        None => self.ignored += 1,
                    }
                }
                if !self.inspected.contains(&key) {
                    self.inspected.push(key);
                    if let Some(options) = node.state.as_ref().and_then(|leaf| leaf.state.as_ref())
                    {
                        self.ignored += self.display.read(key, options);
                    }
                }
                let key = if key == "all-properties" {
                    "properties"
                } else {
                    key
                };
                if SidebarTabs::NAVIGATION.contains(&key) {
                    if self.navigation_right.is_some_and(|side| side != right) {
                        return None;
                    }
                    self.navigation_right = Some(right);
                    if self.navigation.contains(&key) {
                        self.ignored += 1;
                    } else {
                        self.navigation.push(key);
                    }
                } else if let Some((_, side)) = self.inspector.iter().find(|(k, _)| *k == key) {
                    if *side != right {
                        return None;
                    }
                    self.ignored += 1;
                } else {
                    self.inspector.push((key, right));
                }
            }
            _ => self.ignored += 1,
        }
        Some(())
    }

    /// Keep unavailable modules and absent tabs in their own slots.
    pub fn reorder(&self, before: &[String], navigation: bool) -> Vec<String> {
        let ids = if navigation {
            self.navigation.clone()
        } else {
            self.inspector.iter().map(|(key, _)| *key).collect()
        };
        let mut replacements = ids
            .iter()
            .copied()
            .filter(|id| before.iter().any(|k| k == id));
        before
            .iter()
            .map(|key| {
                if ids.contains(&key.as_str()) {
                    replacements.next().unwrap_or(key).to_owned()
                } else {
                    key.clone()
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sidebar_tree_keeps_unlisted_slots_and_ignores_other_document_data() {
        let source = r#"{"main":{"type":"leaf","state":{"type":"bookmarks"}},
            "right":{"type":"split","children":[{"type":"tabs","children":[
                {"type":"leaf","state":{"type":"search","state":{"query":"ignored"}}},
                {"type":"leaf","state":{"type":"file-explorer"}},
                {"type":"leaf","state":{"type":"tag"}},
                {"type":"leaf","state":{"type":"custom"}}]}]}}"#;
        let s = Sidebars::parse(source).unwrap();
        assert_eq!(s.navigation_right, Some(true));
        assert_eq!(s.inspector, [("tags", true)]);
        assert_eq!(s.ignored, 1);
        assert_eq!(
            s.reorder(&["files".into(), "bookmarks".into(), "search".into()], true),
            ["search", "bookmarks", "files"]
        );
    }
    #[test]
    fn sidebar_geometry_follows_navigation_and_ignores_nested_sizes() {
        let input = Sidebars::parse(
            r#"{"left":{"type":"split","width":800,"collapsed":true},
          "right":{"type":"split","width":252.5,"collapsed":false,"children":[
          {"type":"tabs","width":170,"collapsed":true,"children":[
          {"type":"leaf","state":{"type":"search"}}]}]}}"#,
        )
        .unwrap();
        let [nav, inspector] = input.geometry(false);
        assert_eq!((nav.width_px(), nav.collapsed), (Some(253), Some(false)));
        assert_eq!(
            (inspector.width_px(), inspector.collapsed),
            (Some(600), Some(true))
        );
        let input = Sidebars::parse(r#"{"left":{"type":"split","width":80}}"#).unwrap();
        let [nav, inspector] = input.geometry(true);
        assert_eq!(nav, Geometry::default());
        assert_eq!(
            (inspector.width_px(), inspector.collapsed),
            (Some(160), None)
        );
        assert!(Sidebars::parse(r#"{"left":{"type":"split","width":-1}}"#).is_none());
        assert!(Sidebars::parse(r#"{"left":{"type":"split","collapsed":"false"}}"#).is_none());
    }

    #[test]
    fn current_tab_uses_source_indices_without_loading_leaf_data() {
        let source = r#"{"left":{"type":"tabs","currentTab":1,"children":[
            {"type":"leaf","state":{"type":"custom"}},
            {"type":"leaf","state":{"type":"search","state":{"query":"ignored"}}}]},
            "right":{"type":"tabs","currentTab":0,"children":[
            {"type":"leaf","state":{"type":"all-properties"}}]}}"#;
        let parsed = Sidebars::parse(source).unwrap();
        assert_eq!(parsed.active, [("search", false), ("all-properties", true)]);
        assert_eq!(parsed.inspector, [("properties", true)]);
        let invalid = source.replace("Tab\":1", "Tab\":9");
        let parsed = Sidebars::parse(&invalid).unwrap();
        assert_eq!(parsed.active, [("all-properties", true)]);
        assert_eq!(parsed.ignored, 2);
    }

    #[test]
    fn sidebar_options_are_typed_and_omit_private_filter_text() {
        let source = r#"{"left":{"type":"tabs","children":[
          {"type":"leaf","state":{"type":"file-explorer","state":{"sortOrder":"byModifiedTimeReverse","autoReveal":true}}},
          {"type":"leaf","state":{"type":"search","state":{"query":"private-marker","matchingCase":false,"sortOrder":"byCreatedTime","collapseAll":"bad","extraContext":true}}},
          {"type":"leaf","state":{"type":"tag","state":{"useHierarchy":false,"sortOrder":"frequencyReverse","searchQuery":"private-marker"}}},
          {"type":"leaf","state":{"type":"all-properties","state":{"sortOrder":"unsupported"}}}
        ]}}"#;
        let parsed = Sidebars::parse(source).unwrap();
        assert_eq!(parsed.ignored, 2);
        assert_eq!(
            parsed.display,
            DisplayOptions {
                file_order: Some(TreeOrder::ModifiedOldest),
                follow_file: Some(true),
                search_order: Some(SearchOrder::CreatedNewest),
                match_case: Some(false),
                context: Some(true),
                tag_order: Some((true, true)),
                tag_tree: Some(false),
                ..Default::default()
            }
        );
        assert!(!format!("{parsed:?}").contains("private-marker"));
    }

    #[test]
    fn link_display_import_is_scoped_and_excludes_query_text() {
        let input = Sidebars::parse(
            r#"{"right":{"type":"tabs","children":[
            {"type":"leaf","state":{"type":"backlink","state":{
                "sortOrder":"byModifiedTimeReverse","extraContext":true,"collapseAll":true,
                "backlinkCollapsed":true,"unlinkedCollapsed":true,"searchQuery":"private-text"}}},
            {"type":"leaf","state":{"type":"outgoing-link","state":{
                "linksCollapsed":true,"searchQuery":"private-text"}}}
        ]}}"#,
        )
        .unwrap();
        assert_eq!(input.ignored, 0);
        assert!(!format!("{input:?}").contains("private-text"));
        let mut panel = crate::MainPanel {
            backlinks: "keep".into(),
            mention_options: Some(crate::WindowBacklinks {
                order: SearchOrder::Name,
                ..Default::default()
            }),
            ..Default::default()
        };
        input.display.apply_links(&mut panel);
        assert_eq!(panel.backlinks, "keep");
        assert_eq!(panel.backlink_options.order, SearchOrder::ModifiedOldest);
        assert!(panel.backlink_options.expanded && panel.backlink_options.collapsed);
        assert!(panel.backlink_options.folded[0] && panel.outgoing_folded);
        let plain = panel.mention_options.unwrap();
        assert_eq!(plain.order, SearchOrder::Name);
        assert!(!plain.expanded && !plain.collapsed && plain.folded[1]);
        let mut inherited = crate::MainPanel::default();
        input.display.apply_links(&mut inherited);
        assert_eq!(inherited.backlink_options.folded, [true, true]);
    }

    #[test]
    fn invalid_link_flags_are_counted_without_affecting_valid_siblings() {
        let input = Sidebars::parse(
            r#"{"right":{"type":"tabs","children":[
            {"type":"leaf","state":{"type":"backlink","state":{
                "sortOrder":"byRelevance","extraContext":true,"collapseAll":2}}},
            {"type":"leaf","state":{"type":"outgoing-link","state":{"linksCollapsed":"yes"}}}
        ]}}"#,
        )
        .unwrap();
        assert_eq!(input.ignored, 3);
        assert_eq!(
            input.display,
            DisplayOptions {
                backlink_context: Some(true),
                ..Default::default()
            }
        );
    }

    #[test]
    fn property_order_import() {
        for (id, expected) in [
            ("alphabetical", (false, false)),
            ("alphabeticalReverse", (false, true)),
            ("frequency", (true, false)),
            ("frequencyReverse", (true, true)),
        ] {
            let source = r#"{"right":{"type":"leaf","state":{"type":"all-properties","state":{"sortOrder":"ORDER"}}}}"#.replace("ORDER",id);
            let parsed = Sidebars::parse(&source).unwrap();
            assert_eq!(parsed.display.property_order, Some(expected));
            assert_eq!(parsed.display.tag_order, None);
        }
    }

    #[test]
    fn reject_ambiguous_sidebars() {
        for source in [
            r#"{"left":{"type":"leaf","state":{"type":"search"}},"right":{"type":"leaf","state":{"type":"bookmarks"}}}"#,
            r#"{"left":{"type":"leaf","state":{"type":"file-properties"}},"right":{"type":"leaf","state":{"type":"all-properties"}}}"#,
            r#"{"left":{"type":"tabs","children":[]}}"#,
        ] {
            assert!(Sidebars::parse(source).is_none());
        }
    }
}
