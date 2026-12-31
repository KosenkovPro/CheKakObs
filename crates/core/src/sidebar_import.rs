//! Read only sidebar structure from a supplied layout, without loading files or plugins.
use crate::{SearchOrder, SidebarTabs, TreeOrder, shortcut_import::UniqueEntries};
use serde::Deserialize;

#[derive(Deserialize)]
struct Source {
    left: Option<Node>,
    right: Option<Node>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    children: Vec<Node>,
    state: Option<Leaf>,
    #[serde(rename = "currentTab")]
    current: Option<usize>,
    width: Option<f64>,
    collapsed: Option<bool>,
}

#[derive(Deserialize)]
struct Leaf {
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
                "tags" => self.tag_order.is_none(),
                _ => self.property_order.is_none(),
            })
    }
}

impl Node {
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
        let mut out = Self::default();
        for (root, right) in [(doc.left, false), (doc.right, true)] {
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
                out.visit(&node, right, 0)?;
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

    fn visit(&mut self, node: &Node, right: bool, depth: usize) -> Option<()> {
        if depth > 16 {
            return None;
        }
        match node.kind.as_str() {
            "split" | "tabs" => {
                if node.kind == "tabs"
                    && let Some(index) = node.current
                {
                    // Index the unfiltered children; unknown plugin panels still
                    // occupy their original positions.
                    match node.children.get(index) {
                        Some(child) => {
                            if let Some(key) = child.key() {
                                self.active.push((key, right));
                            }
                        }
                        None => self.ignored += 1,
                    }
                }
                for child in &node.children {
                    self.visit(child, right, depth + 1)?;
                }
            }
            "leaf" => {
                let Some(key) = node.key() else {
                    self.ignored += 1;
                    return Some(());
                };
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
