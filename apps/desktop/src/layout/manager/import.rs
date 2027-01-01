use super::*;

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Counts {
    pub tabs: usize,
    pub skipped: usize,
    pub windows: usize,
    pub docking_groups: usize,
    pub graphs: usize,
    pub web_pages: usize,
    pub media_tabs: usize,
    pub docked_pages: usize,
    pub ignored_graph_fields: usize,
    pub panel_pins: usize,
    pub skipped_panels: usize,
    pub skipped_buttons: usize,
}

impl Counts {
    pub(super) fn include(&mut self, plan: &vault::ImportedWorkspace) {
        self.tabs += plan.tabs;
        self.docked_pages += plan.docked_pages;
        let web = plan
            .layout
            .pages
            .iter()
            .filter(|p| p.video_time.is_none())
            .count();
        self.web_pages += web;
        self.media_tabs += plan.layout.pages.len() - web;
        self.graphs += usize::from(plan.layout.graph.is_some())
            + plan.layout.extra_graphs.len()
            + plan.layout.graph_windows.len();
        self.ignored_graph_fields += plan.ignored_graph_fields;
        self.skipped += plan.skipped;
        self.windows += plan.windows;
        self.docking_groups += plan.docking_groups;
        let layout = &plan.layout;
        self.panel_pins += [
            &layout.link_pin,
            &layout.outgoing_pin,
            &layout.outline_pin,
            &layout.property_pin,
            &layout.footnote_pin,
        ]
        .into_iter()
        .filter(|p| p.is_some())
        .count();
        self.panel_pins += layout
            .window_panels
            .values()
            .chain(layout.blank_windows.iter().filter_map(|w| w.panel.as_ref()))
            .map(|p| p.pins.len())
            .sum::<usize>();
        self.skipped_panels += plan.skipped_panels;
        self.skipped_buttons += plan.skipped_buttons;
    }
}

impl Desk {
    pub(super) fn import_panels(&self, plan: &mut vault::ImportedWorkspace) {
        let layout = &mut plan.layout;
        if let Some(input) = plan.ribbon.take() {
            let mut ribbon = self.layout_ribbon_snapshot();
            ribbon.position = None;
            ribbon.order = input.reorder(&ribbon.order);
            for (id, hidden) in input.buttons {
                if !ribbon.order.iter().any(|key| key == id) {
                    plan.skipped_buttons += 1;
                } else if hidden {
                    ribbon.hidden.insert(id.to_owned());
                } else {
                    ribbon.hidden.remove(id);
                }
            }
            layout.ribbon = Some(ribbon);
        }
        let Some(input) = plan.sidebars.take() else {
            return;
        };
        let swapped = input
            .navigation_right
            .unwrap_or_else(|| self.sidebars_swapped());
        layout.swapped_sidebars = Some(swapped);
        layout.navigation_percent = input.navigation_percent;
        let mut tabs = self.sidebar_tabs_snapshot();
        tabs.navigation = input.reorder(&tabs.navigation, true);
        tabs.inspector = input.reorder(&tabs.inspector, false);
        for &(id, right) in &input.inspector {
            if right == swapped {
                tabs.docked.insert(id.into());
            } else {
                tabs.docked.remove(id);
            }
        }
        layout.sidebar_tabs = Some(tabs);
        for (i, geo) in input.geometry(swapped).into_iter().enumerate() {
            if let Some(width) = geo.width_px() {
                layout.widths[i] = width;
            }
            if let Some(collapsed) = geo.collapsed {
                if i == 0 {
                    layout.left = !collapsed;
                } else {
                    layout.right = !collapsed;
                }
            }
        }
        let options = input.display;
        options.apply_links(&mut layout.main_panel);
        if let Some(case) = options.match_case {
            layout.case_sensitive = case;
        }
        if let Some((count, reverse)) = options.property_order {
            layout.main_panel.catalog_by_count = count;
            layout.main_panel.catalog_reverse = reverse;
        }
        if options.tag_tree.is_some() || options.tag_order.is_some() {
            let (tree, order) = self.main_tag_options();
            let (frequency, reverse) = options.tag_order.unwrap_or(order);
            layout.main_panel.tags = Some(vault::WindowTags {
                tree: options.tag_tree.unwrap_or(tree),
                frequency,
                reverse,
                limit: 150,
                collapsed: vec![],
                position: None,
                filtered: None,
                controls_scroll_y: None,
            });
        }
        // Physical left/right are independent from navigation/inspector sides.
        // Keep one active inspector on each side when both groups are present.
        let p = &self.workspace;
        let mut nav = None;
        let mut inspector = None;
        let mut docked = None;
        for (id, right) in input.active {
            if vault::SidebarTabs::NAVIGATION.contains(&id) {
                let enabled = match id {
                    "files" => p.files_enabled,
                    "search" => p.search_enabled,
                    "bookmarks" => p.bookmarks_enabled,
                    _ => false,
                };
                if enabled && nav.is_none() {
                    nav = Some(id);
                } else {
                    plan.skipped_panels += 1;
                }
                continue;
            }
            let kind = match id {
                "properties" | "all-properties" if p.properties => vault::RightTab::Properties,
                "outline" if p.outline => vault::RightTab::Outline,
                "tags" if p.tags => vault::RightTab::Tags,
                "outgoing" if p.outgoing => vault::RightTab::Outgoing,
                "backlinks" if p.backlinks => vault::RightTab::Backlinks,
                "footnotes" if p.footnotes => vault::RightTab::Footnotes,
                _ => {
                    plan.skipped_panels += 1;
                    continue;
                }
            };
            let slot = if right == swapped {
                &mut docked
            } else {
                &mut inspector
            };
            if slot.is_some() {
                plan.skipped_panels += 1;
            } else {
                *slot = Some(kind);
                if kind == vault::RightTab::Properties {
                    layout.main_panel.catalog_active = id == "all-properties";
                }
            }
        }
        if let Some(nav) = nav {
            layout.bookmarks = nav == "bookmarks";
            layout.search_open = Some(nav == "search");
        }
        layout.right_tab = inspector;
        layout.main_panel.companion = docked;
    }
}
