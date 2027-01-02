//! Import built-in inspector strips without opening the documents they name.
use super::*;
use crate::{MainPanel, RightTab, WindowPanel, WindowTags};

pub(super) struct Input {
    side: Sidebars,
    requests: Vec<(&'static str, String)>,
}

fn take_side(side: Option<Box<Panel>>, skipped: &mut usize) -> Option<SidebarNode> {
    match *side? {
        Panel::Tree(tree) => Some(*tree),
        Panel::Unsupported(_) => {
            *skipped += 1;
            None
        }
    }
}

fn navigation(node: &Node) -> bool {
    node.kind == "leaf"
        && node
            .state
            .as_ref()
            .is_some_and(|s| matches!(s.kind.as_str(), "file-explorer" | "search" | "bookmarks"))
}

fn enabled_navigation(key: &str, settings: &Workspace) -> bool {
    match key {
        "files" => settings.files_enabled,
        "search" => settings.search_enabled,
        "bookmarks" => settings.bookmarks_enabled,
        _ => false,
    }
}

fn inspector(node: &Node) -> bool {
    node.kind == "leaf"
        && node.state.as_ref().is_some_and(|s| {
            matches!(
                s.kind.as_str(),
                "backlink"
                    | "outgoing-link"
                    | "outline"
                    | "footnotes"
                    | "tag"
                    | "file-properties"
                    | "all-properties"
            )
        })
}

// A separate window can contain a regular split with dedicated inspector
// strips. Split mixed strips before the document reader sees them and
// translate the selected index separately for the two resulting lists.
fn extract(
    nodes: &mut Vec<Node>,
    matches: fn(&Node) -> bool,
    right: &mut Option<SidebarNode>,
    skipped: &mut usize,
) {
    nodes.retain_mut(|node| {
        if node.kind == "split" {
            extract(&mut node.children, matches, right, skipped);
            return !node.children.is_empty();
        }
        let mut strip = Node::default();
        let (input, keep) = if node.kind == "tabs" && node.children.iter().any(matches) {
            let at = node.current_tab.unwrap_or_default();
            strip.kind = "tabs".into();
            strip.width = node.width;
            strip.collapsed = node.collapsed;
            node.current_tab = None;
            for (i, child) in std::mem::take(&mut node.children).into_iter().enumerate() {
                let target = if matches(&child) {
                    &mut strip
                } else {
                    &mut *node
                };
                if i == at {
                    target.current_tab = Some(target.children.len());
                }
                target.children.push(child);
            }
            (&strip, !node.children.is_empty())
        } else if matches(node) {
            (&*node, false)
        } else {
            return true;
        };
        // Keep the original raw leaf JSON, including duplicate keys. The
        // sidebar parser applies the same allowlist as in the main window.
        match serde_json::to_vec(input)
            .and_then(|bytes| serde_json::from_slice::<SidebarNode>(&bytes))
        {
            Ok(strip) => {
                if let Some(root) = right.take() {
                    *right = Some(SidebarNode::join(root, strip));
                } else {
                    *right = Some(strip);
                }
            }
            Err(_) => *skipped += 1,
        }
        keep
    });
}

pub(super) fn take(
    window: &mut Node,
    active: Option<&str>,
    settings: &Workspace,
    skipped: &mut usize,
) -> Option<Input> {
    let mut left = take_side(window.left.take(), skipped);
    let mut right = take_side(window.right.take(), skipped);
    extract(&mut window.children, navigation, &mut left, skipped);
    extract(&mut window.children, inspector, &mut right, skipped);
    if left.is_none() && right.is_none() {
        return None;
    }
    let mut requests = Vec::new();
    let Some(side) = Sidebars::read_nodes(left, right, active, Some(&mut requests)) else {
        *skipped += 1;
        return None;
    };
    if !side
        .navigation
        .iter()
        .any(|key| enabled_navigation(key, settings))
        && !side
            .inspector
            .iter()
            .any(|&(id, _)| Sidebars::inspector_kind(id, settings).is_some())
    {
        *skipped += (side.ignored + side.navigation.len() + side.inspector.len()).max(1);
        return None;
    }
    Some(Input { side, requests })
}

impl Input {
    pub(super) fn navigation(
        &self,
        settings: &Workspace,
        skipped: &mut usize,
    ) -> Option<crate::WindowSearch> {
        let side = &self.side;
        *skipped += side
            .navigation
            .iter()
            .filter(|key| !enabled_navigation(key, settings))
            .count();
        let key = side
            .active
            .iter()
            .map(|&(key, _)| key)
            .chain(side.navigation.iter().copied())
            .find(|key| enabled_navigation(key, settings))?;
        let geo = side.geometry(false)[0];
        let open = !geo.collapsed.unwrap_or(false);
        Some(crate::WindowSearch {
            search_display: side.display.search_display(),
            file_order: side.display.file_order,
            follow_file: side.display.follow_file,
            width: geo.width_px(),
            last_navigation: (!open).then(|| key.to_owned()),
            visible: open && key == "search",
            bookmarks_visible: open && key == "bookmarks",
            files_visible: open && key == "files",
            case_sensitive: settings.search_enabled && side.display.match_case.unwrap_or(false),
            ..Default::default()
        })
    }

    pub(super) fn resolve(
        self,
        layout: &Layout,
        settings: &Workspace,
        skipped: &mut usize,
    ) -> Option<WindowPanel> {
        let mut side = self.side;
        let pins = side.resolve_pins(self.requests, layout, settings);
        *skipped += side.ignored;
        let enabled = |id| Sidebars::inspector_kind(id, settings);
        let nav_right = side.navigation_right.unwrap_or(false);
        let mut selected = [None, None];
        for &(id, right) in &side.active {
            if let Some(kind) = enabled(id) {
                let slot = &mut selected[usize::from(right != nav_right)];
                if slot.is_none() {
                    *slot = Some((kind, id == "all-properties"));
                }
            }
        }
        let mut docked = BTreeSet::new();
        for &(id, right) in &side.inspector {
            if let Some(kind) = enabled(id) {
                selected[usize::from(right != nav_right)].get_or_insert((kind, false));
                if right == nav_right {
                    docked.insert(id.to_owned());
                }
            } else {
                *skipped += 1;
            }
        }
        let [left, right] = selected;
        let (kind, catalog) = right.or(left)?;
        let companion = left.filter(|_| right.is_some()).map(|p| p.0);
        let geo = side.geometry(false)[usize::from(right.is_some())];
        let display = side.display;
        let mut main = MainPanel::default();
        display.apply_links(&mut main);
        let (catalog_by_count, catalog_reverse) = display.property_order.unwrap_or_default();
        let tags = (display.tag_tree.is_some() || display.tag_order.is_some()).then(|| {
            let (frequency, reverse) = display.tag_order.unwrap_or((true, false));
            WindowTags {
                tree: display.tag_tree.unwrap_or(true),
                frequency,
                reverse,
                limit: 150,
                collapsed: vec![],
                controls_scroll_y: None,
                position: None,
                filtered: None,
            }
        });
        Some(WindowPanel {
            kind,
            companion,
            docked,
            pins,
            pin: None,
            visible: !geo.collapsed.unwrap_or(false),
            width: geo.width_px(),
            navigation_percent: side.navigation_percent,
            tags,
            outgoing_folded: main.outgoing_folded,
            outgoing_position: None,
            suggestion_position: None,
            catalog_active: catalog
                || companion == Some(RightTab::Properties) && left.is_some_and(|p| p.1),
            catalog_by_count,
            catalog_reverse,
            catalog_filter: String::new(),
            catalog_position: None,
            backlink_options: main.backlink_options,
            mention_options: None,
            mention_filter: String::new(),
            show_mention_filter: false,
            filters: Default::default(),
            backlinks: String::new(),
            show_filter: false,
            outline: None,
        })
    }
}
