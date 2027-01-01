use super::*;
use serde_json::{Value, json};
use vault::SidebarTabs;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Display {
    backlink_order: vault::SearchOrder,
    backlink_context: bool,
    backlink_collapse: bool,
    backlink_folded: bool,
    mentions_folded: bool,
    outgoing_folded: bool,
    file_order: vault::TreeOrder,
    follow_file: bool,
    search_order: vault::SearchOrder,
    match_case: bool,
    explain: bool,
    collapse: bool,
    context: bool,
    tag_tree: bool,
    tag_order: (bool, bool),
    property_order: (bool, bool),
}

#[derive(Clone, Debug, PartialEq)]
struct State {
    explorer_local: (bool, bool),
    search_local: vault::LayoutSearch,
    display: Display,
    tabs: SidebarTabs,
    swapped: bool,
    widths: [u16; 2],
    expanded: [bool; 2],
    active: [&'static str; 2],
}

impl State {
    fn read(d: &Desk, cx: &App) -> Vec<Self> {
        fn ordered(keys: &[&str], order: &[String]) -> Vec<String> {
            let mut keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
            keys.sort_by_key(|key| order.iter().position(|k| k == key).unwrap_or(usize::MAX));
            keys
        }
        let p = &d.workspace;
        let nav = if d.bookmarks {
            "bookmarks"
        } else if p.search_enabled
            && (!p.files_enabled
                || d.search_open
                || !d.term.is_empty()
                || !d.q.read(cx).value().is_empty())
        {
            "search"
        } else {
            "files"
        };
        let inspector = if d.right_tab() == RightTab::Properties && d.sidebar.catalog.active {
            "all-properties"
        } else {
            d.right_tabs()
                .into_iter()
                .find(|(_, (kind, _, _))| *kind == d.right_tab())
                .map(|(key, _)| key)
                .unwrap_or("properties")
        };
        let active = [nav, inspector];
        let (tag_tree, tag_order) = d.main_tag_options();
        let (linked, plain, outgoing) = d.sidebar_link_options();
        let display = Display {
            backlink_order: linked.order,
            backlink_context: linked.expanded,
            backlink_collapse: linked.collapsed,
            backlink_folded: linked.folded[0],
            mentions_folded: plain.folded[1],
            outgoing_folded: outgoing,
            file_order: p.tree_order.unwrap_or_default(),
            follow_file: p.follow_active_file,
            search_order: p.search.order,
            match_case: d.case_sensitive,
            explain: p.search.explain,
            collapse: p.search.collapsed,
            context: p.search.extended,
            tag_tree,
            tag_order,
            property_order: (d.sidebar.catalog.by_count, d.sidebar.catalog.reverse),
        };
        let mut states = vec![Self {
            explorer_local: (false, false),
            search_local: Default::default(),
            swapped: p.swapped_sidebars,
            widths: d.widths,
            expanded: [d.left, d.right],
            active,
            display,
            tabs: SidebarTabs {
                navigation: ordered(SidebarTabs::NAVIGATION, &p.left_tab_order),
                inspector: ordered(SidebarTabs::INSPECTOR, &p.right_tab_order),
                docked: p.navigation_inspectors.clone(),
            },
        }];
        let (order, follow) = d.explorer_overrides();
        let search_local = d.sidebar.saved.search_display;
        if d.layout_sidebar_tabs.is_some()
            || d.layout_swapped.is_some()
            || order.is_some()
            || follow.is_some()
            || !search_local.inherited()
        {
            let view = d.search_presentation();
            let display = Display {
                search_order: view.order,
                explain: view.explain,
                collapse: view.collapsed,
                context: view.extended,
                file_order: d.explorer_order(),
                follow_file: d.explorer_follows(),
                ..display
            };
            states.push(Self {
                explorer_local: (order.is_some(), follow.is_some()),
                search_local,
                tabs: d.sidebar_tabs_snapshot(),
                swapped: d.sidebars_swapped(),
                widths: d.widths,
                expanded: [d.left, d.right],
                active,
                display,
            });
        }
        states
    }
}

#[derive(Clone, Copy, Debug)]
enum Field {
    BacklinkOrder,
    BacklinkContext,
    BacklinkCollapse,
    BacklinkFolded,
    MentionsFolded,
    OutgoingFolded,
    FileOrder,
    FollowFile,
    SearchOrder,
    MatchCase,
    Explain,
    Collapse,
    Context,
    TagTree,
    TagOrder,
    PropertyOrder,
    Active(usize),
    Width(usize, f64),
    Expanded(usize),
    Navigation,
    Inspector,
    Swapped,
    Dock(&'static str),
}

impl Field {
    fn window_only(self) -> bool {
        matches!(
            self,
            Self::Width(..)
                | Self::Expanded(_)
                | Self::Active(_)
                | Self::BacklinkOrder
                | Self::BacklinkContext
                | Self::BacklinkCollapse
                | Self::BacklinkFolded
                | Self::MentionsFolded
                | Self::OutgoingFolded
                | Self::MatchCase
                | Self::TagTree
                | Self::TagOrder
                | Self::PropertyOrder
        )
    }

    fn value(self, s: &State) -> Value {
        match self {
            Self::BacklinkOrder => json!(s.display.backlink_order),
            Self::BacklinkContext => json!(s.display.backlink_context),
            Self::BacklinkCollapse => json!(s.display.backlink_collapse),
            Self::BacklinkFolded => json!(s.display.backlink_folded),
            Self::MentionsFolded => json!(s.display.mentions_folded),
            Self::OutgoingFolded => json!(s.display.outgoing_folded),
            Self::FileOrder => json!(s.display.file_order),
            Self::FollowFile => json!(s.display.follow_file),
            Self::SearchOrder => json!(s.display.search_order),
            Self::MatchCase => json!(s.display.match_case),
            Self::Explain => json!(s.display.explain),
            Self::Collapse => json!(s.display.collapse),
            Self::Context => json!(s.display.context),
            Self::TagTree => json!(s.display.tag_tree),
            Self::TagOrder => json!(catalog_order_id(s.display.tag_order)),
            Self::PropertyOrder => json!(catalog_order_id(s.display.property_order)),
            Self::Active(i) => json!(s.active[i]),
            Self::Width(i, _) => json!(s.widths[i]),
            Self::Expanded(i) => json!(s.expanded[i]),
            Self::Navigation => json!(s.tabs.navigation),
            Self::Inspector => json!(s.tabs.inspector),
            Self::Swapped => json!(s.swapped),
            Self::Dock(id) => json!(s.tabs.docked.contains(id)),
        }
    }

    fn copy(self, src: &State, dst: &mut State) {
        match self {
            Self::BacklinkOrder => dst.display.backlink_order = src.display.backlink_order,
            Self::BacklinkContext => dst.display.backlink_context = src.display.backlink_context,
            Self::BacklinkCollapse => dst.display.backlink_collapse = src.display.backlink_collapse,
            Self::BacklinkFolded => dst.display.backlink_folded = src.display.backlink_folded,
            Self::MentionsFolded => dst.display.mentions_folded = src.display.mentions_folded,
            Self::OutgoingFolded => dst.display.outgoing_folded = src.display.outgoing_folded,
            Self::FileOrder => dst.display.file_order = src.display.file_order,
            Self::FollowFile => dst.display.follow_file = src.display.follow_file,
            Self::SearchOrder => dst.display.search_order = src.display.search_order,
            Self::MatchCase => dst.display.match_case = src.display.match_case,
            Self::Explain => dst.display.explain = src.display.explain,
            Self::Collapse => dst.display.collapse = src.display.collapse,
            Self::Context => dst.display.context = src.display.context,
            Self::TagTree => dst.display.tag_tree = src.display.tag_tree,
            Self::TagOrder => dst.display.tag_order = src.display.tag_order,
            Self::PropertyOrder => dst.display.property_order = src.display.property_order,
            Self::Active(i) => dst.active[i] = src.active[i],
            Self::Width(i, _) => dst.widths[i] = src.widths[i],
            Self::Expanded(i) => dst.expanded[i] = src.expanded[i],
            Self::Navigation => dst.tabs.navigation.clone_from(&src.tabs.navigation),
            Self::Inspector => dst.tabs.inspector.clone_from(&src.tabs.inspector),
            Self::Swapped => dst.swapped = src.swapped,
            Self::Dock(id) => {
                if src.tabs.docked.contains(id) {
                    dst.tabs.docked.insert(id.into());
                } else {
                    dst.tabs.docked.remove(id);
                }
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Plan {
    session: Arc<()>,
    before: Vec<State>,
    after: Vec<State>,
    fields: Vec<Field>,
    selected: Vec<bool>,
    pub(super) ignored: usize,
}

fn active_command(d: &Desk, key: &str) -> Option<Cmd> {
    let cmd = match key {
        "files" => Cmd::FilesPane,
        "search" => Cmd::SearchPane,
        "bookmarks" if d.workspace.bookmarks_enabled => Cmd::Bookmarks,
        _ if d.graph.is_some() => return None,
        "all-properties" => Cmd::AllProperties,
        "properties" => Cmd::Properties,
        "backlinks" => Cmd::Backlinks,
        "outgoing" => Cmd::Outgoing,
        "tags" => Cmd::Tags,
        "outline" => Cmd::Outline,
        "footnotes" => Cmd::Footnotes,
        _ => return None,
    };
    d.enabled(&cmd).then_some(cmd)
}

impl Plan {
    pub(super) fn build(d: &Desk, source: &str, cx: &App) -> Result<Self, &'static str> {
        if d.v.name().is_none() {
            return Err("Open a vault first");
        }
        let input = vault::sidebar_import::Sidebars::parse(source)
            .ok_or("Expected unambiguous left or right sidebar trees")?;
        let before = State::read(d, cx);
        let mut after = before.clone();
        let mut fields = Vec::new();
        if input.navigation_right.is_some() {
            fields.push(Field::Swapped);
        }
        if input.navigation.len() > 1 {
            fields.push(Field::Navigation);
        }
        if input.inspector.len() > 1 {
            fields.push(Field::Inspector);
        }
        fields.extend(input.inspector.iter().map(|(key, _)| Field::Dock(key)));
        for s in &mut after {
            s.swapped = input.navigation_right.unwrap_or(s.swapped);
            s.tabs.navigation = input.reorder(&s.tabs.navigation, true);
            s.tabs.inspector = input.reorder(&s.tabs.inspector, false);
            for &(id, right) in &input.inspector {
                if right == s.swapped {
                    s.tabs.docked.insert(id.into());
                } else {
                    s.tabs.docked.remove(id);
                }
            }
        }
        // Window geometry is independent of persistent vault preferences.
        // Capture the source grouping once so deselecting the swap keeps the
        // width and expansion attached to the group shown in the preview.
        for (i, geometry) in input.geometry(d.sidebars_swapped()).into_iter().enumerate() {
            if let (Some(raw), Some(px)) = (geometry.width, geometry.width_px()) {
                fields.push(Field::Width(i, raw));
                for s in &mut after {
                    s.widths[i] = px;
                }
            }
            if let Some(collapsed) = geometry.collapsed {
                fields.push(Field::Expanded(i));
                for s in &mut after {
                    s.expanded[i] = !collapsed;
                }
            }
        }
        // Flattened groups have one primary selection each. Prefer the
        // inspector opposite navigation, then the first supported source tab.
        let nav_right = input.navigation_right.unwrap_or(d.sidebars_swapped());
        let mut ignored = input.ignored;
        for group in 0..2 {
            let mut candidates = input
                .active
                .iter()
                .copied()
                .filter(|(key, _)| SidebarTabs::NAVIGATION.contains(key) == (group == 0))
                .collect::<Vec<_>>();
            if group == 1 {
                candidates.sort_by_key(|(_, right)| *right == nav_right);
            }
            let chosen = candidates
                .iter()
                .find(|(key, _)| active_command(d, key).is_some());
            ignored += candidates.len() - usize::from(chosen.is_some());
            if let Some(&(key, _)) = chosen {
                fields.push(Field::Active(group));
                for s in &mut after {
                    s.active[group] = key;
                }
            }
        }
        if let Some(value) = input.display.backlink_order {
            fields.push(Field::BacklinkOrder);
            for state in &mut after {
                state.display.backlink_order = value;
            }
        }
        if let Some(value) = input.display.backlink_context {
            fields.push(Field::BacklinkContext);
            for state in &mut after {
                state.display.backlink_context = value;
            }
        }
        if let Some(value) = input.display.backlink_collapse {
            fields.push(Field::BacklinkCollapse);
            for state in &mut after {
                state.display.backlink_collapse = value;
            }
        }
        if let Some(value) = input.display.backlink_folded {
            fields.push(Field::BacklinkFolded);
            for state in &mut after {
                state.display.backlink_folded = value;
            }
        }
        if let Some(value) = input.display.mentions_folded {
            fields.push(Field::MentionsFolded);
            for state in &mut after {
                state.display.mentions_folded = value;
            }
        }
        if let Some(value) = input.display.outgoing_folded {
            fields.push(Field::OutgoingFolded);
            for state in &mut after {
                state.display.outgoing_folded = value;
            }
        }
        if let Some(value) = input.display.file_order {
            fields.push(Field::FileOrder);
            for state in &mut after {
                state.display.file_order = value;
            }
        }
        if let Some(value) = input.display.follow_file {
            fields.push(Field::FollowFile);
            for state in &mut after {
                state.display.follow_file = value;
            }
        }
        if let Some(value) = input.display.search_order {
            fields.push(Field::SearchOrder);
            for state in &mut after {
                state.display.search_order = value;
            }
        }
        if let Some(value) = input.display.match_case {
            fields.push(Field::MatchCase);
            for state in &mut after {
                state.display.match_case = value;
            }
        }
        if let Some(value) = input.display.explain {
            fields.push(Field::Explain);
            for state in &mut after {
                state.display.explain = value;
            }
        }
        if let Some(value) = input.display.collapse {
            fields.push(Field::Collapse);
            for state in &mut after {
                state.display.collapse = value;
            }
        }
        if let Some(value) = input.display.context {
            fields.push(Field::Context);
            for state in &mut after {
                state.display.context = value;
            }
        }
        if let Some(value) = input.display.tag_tree {
            fields.push(Field::TagTree);
            for state in &mut after {
                state.display.tag_tree = value;
            }
        }
        if let Some(value) = input.display.tag_order {
            fields.push(Field::TagOrder);
            for state in &mut after {
                state.display.tag_order = value;
            }
        }
        if let Some(value) = input.display.property_order {
            fields.push(Field::PropertyOrder);
            for state in &mut after {
                state.display.property_order = value;
            }
        }
        let mut plan = Self {
            session: d.vault_session.clone(),
            before,
            after,
            selected: vec![false; fields.len()],
            fields,
            ignored,
        };
        plan.select_all(true);
        Ok(plan)
    }

    fn selectable(&self, i: usize) -> bool {
        self.fields.get(i).is_some_and(|field| {
            self.before
                .iter()
                .zip(&self.after)
                .any(|(a, b)| field.value(a) != field.value(b))
        })
    }

    pub(super) fn select_all(&mut self, select: bool) {
        for i in 0..self.fields.len() {
            self.selected[i] = select && self.selectable(i);
        }
    }
    pub(super) fn set_row(&mut self, i: usize, select: bool) -> Result<(), &'static str> {
        if !self.selectable(i) {
            return Err("Unavailable sidebar row");
        }
        self.selected[i] = select;
        Ok(())
    }
    pub(super) fn token(&self) -> String {
        crate::mcp_session::digest_hex(&format!(
            "sidebars/{:p}/{:?}/{:?}/{:?}/{:?}/{}",
            Arc::as_ptr(&self.session),
            self.before,
            self.after,
            self.fields,
            self.selected,
            self.ignored
        ))
    }
    pub(super) fn count(&self) -> usize {
        self.selected.iter().filter(|v| **v).count()
    }
    pub(super) fn scope(&self) -> &'static str {
        let window = self.fields.iter().any(|f| f.window_only());
        let vault = self.fields.iter().any(|f| !f.window_only());
        match (vault, window) {
            (true, true) => "vaultAndWindow",
            (false, true) => "window",
            _ => "vault",
        }
    }

    fn comparisons(&self, field: Field) -> impl Iterator<Item = (&'static str, &State, &State)> {
        self.before
            .iter()
            .zip(&self.after)
            .enumerate()
            .filter_map(move |(n, (a, b))| {
                if n != 0 {
                    match field {
                        Field::FileOrder if !a.explorer_local.0 => return None,
                        Field::FollowFile if !a.explorer_local.1 => return None,
                        Field::SearchOrder if a.search_local.order.is_none() => return None,
                        Field::Explain if a.search_local.explain.is_none() => return None,
                        Field::Collapse if a.search_local.collapsed.is_none() => return None,
                        Field::Context if a.search_local.extended.is_none() => return None,
                        _ => {}
                    }
                }
                let scope = if field.window_only() {
                    if n != 0 {
                        return None;
                    }
                    "window"
                } else if n == 0 {
                    "vault"
                } else {
                    "layout"
                };
                Some((scope, a, b))
            })
    }

    pub(super) fn rows(&self) -> Vec<Value> {
        self.fields.iter().enumerate().map(|(i,&f)|{
            let (setting,id)=match f {
                Field::BacklinkOrder=>("sortOrder",Some("backlinks")),
                Field::BacklinkContext=>("extraContext",Some("backlinks")),
                Field::BacklinkCollapse=>("collapseAll",Some("backlinks")),
                Field::BacklinkFolded=>("backlinkCollapsed",Some("backlinks")),
                Field::MentionsFolded=>("unlinkedCollapsed",Some("backlinks")),
                Field::OutgoingFolded=>("linksCollapsed",Some("outgoing")),
                Field::FileOrder=>("sortOrder",Some("files")),
                Field::FollowFile=>("autoReveal",Some("files")),
                Field::SearchOrder=>("sortOrder",Some("search")),
                Field::MatchCase=>("matchingCase",Some("search")),
                Field::Explain=>("explainSearch",Some("search")),
                Field::Collapse=>("collapseAll",Some("search")),
                Field::Context=>("extraContext",Some("search")),
                Field::TagTree=>("useHierarchy",Some("tags")),
                Field::TagOrder=>("sortOrder",Some("tags")),
                Field::PropertyOrder=>("sortOrder",Some("all-properties")),
                Field::Active(group)=>("activeTab",Some(group_id(group))),
                Field::Navigation=>("navigationOrder",None),
                Field::Inspector=>("inspectorOrder",None),
                Field::Swapped=>("navigationRight",None),
                Field::Dock(id)=>("docked",Some(id)),
                Field::Width(group,_)=>("width",Some(group_id(group))),
                Field::Expanded(group)=>("expanded",Some(group_id(group))),
            };
            let states=self.comparisons(f).map(|(scope,a,b)|
                json!({"scope":scope,"before":f.value(a),"after":f.value(b)})).collect::<Vec<_>>();
            let mut row=json!({"setting":setting,"id":id,"states":states,"selected":self.selected[i],"selectable":self.selectable(i)});
            if let Field::Width(_,raw) = f { row["sourceWidth"]=json!(raw); }
            row
        }).collect()
    }
    pub(super) fn commit(
        &self,
        d: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<usize, &'static str> {
        if !Arc::ptr_eq(&self.session, &d.vault_session)
            || self.count() == 0
            || d.v.name().is_none()
            || self.before != State::read(d, cx)
            || d.resize.is_some()
            || d.jump_busy(cx)
            || d.inspector_composing(cx)
            || d.rename.is_some()
            || d.mark_edit.is_some()
            || d.manager.is_some()
            || d.proposal.is_some()
            || d.trash.is_some()
            || d.drafts.is_some()
            || d.deleting.is_some()
            || d.picker.is_some()
            || d.sidebar.cleanup.is_some()
            || d.sidebar.history_request.is_some()
            || d.recovery_in_progress()
            || cx.has_active_drag()
        {
            return Err("Sidebar unavailable or changed. Review again");
        }
        let mut states = self.before.clone();
        for (dst, src) in states.iter_mut().zip(&self.after) {
            for (&field, &selected) in self.fields.iter().zip(&self.selected) {
                if selected {
                    field.copy(src, dst);
                }
            }
        }
        let mut next = d.workspace.clone();
        let target = &states[0];
        // Resolve all requested actions before writing any vault preferences.
        let mut commands = Vec::new();
        for group in [1, 0] {
            if target.active[group] != self.before[0].active[group] {
                commands.push((
                    group,
                    active_command(d, target.active[group])
                        .ok_or("Sidebar tab no longer available. Review again")?,
                ));
            }
        }
        let save_order = |saved: &mut Vec<String>, before: &[String], after: &[String]| {
            if before != after {
                saved.retain(|id| !after.contains(id));
                saved.extend_from_slice(after);
            }
        };
        save_order(
            &mut next.left_tab_order,
            &self.before[0].tabs.navigation,
            &target.tabs.navigation,
        );
        save_order(
            &mut next.right_tab_order,
            &self.before[0].tabs.inspector,
            &target.tabs.inspector,
        );
        next.navigation_inspectors.clone_from(&target.tabs.docked);
        next.swapped_sidebars = target.swapped;
        let prior_search = d.search_presentation();
        let prior_order = d.explorer_order();
        let prior_follow = d.explorer_follows();
        let old = self.before[0].display;
        let display = target.display;
        if display.file_order != old.file_order {
            next.tree_order =
                (display.file_order != vault::TreeOrder::Name).then_some(display.file_order);
        }
        next.follow_active_file = display.follow_file;
        next.search.order = display.search_order;
        next.search.explain = display.explain;
        next.search.collapsed = display.collapse;
        next.search.extended = display.context;
        if next != d.workspace {
            d.v.save_workspace(&d.workspace, &next)
                .map_err(|_| "Could not save sidebar preferences")?;
            d.workspace = next;
        }
        if let Some(layout) = states.get(1) {
            let local = layout.search_local;
            d.sidebar.saved.search_display = vault::LayoutSearch {
                order: local.order.map(|_| layout.display.search_order),
                explain: local.explain.map(|_| layout.display.explain),
                collapsed: local.collapsed.map(|_| layout.display.collapse),
                extended: local.extended.map(|_| layout.display.context),
            };
            if layout.explorer_local.0 {
                d.sidebar.saved.file_order = Some(layout.display.file_order);
            }
            if layout.explorer_local.1 {
                d.sidebar.saved.follow_file = Some(layout.display.follow_file);
            }
            // Older layouts may override the side but inherit the tab groups.
            // Compare against the effective layout after saving vault defaults.
            if d.sidebar_tabs_snapshot() != layout.tabs {
                d.layout_sidebar_tabs = Some(layout.tabs.clone());
            }
            if d.sidebars_swapped() != layout.swapped {
                d.layout_swapped = Some(layout.swapped);
            }
        }
        let link_changes = vault::sidebar_import::DisplayOptions {
            backlink_order: (old.backlink_order != display.backlink_order)
                .then_some(display.backlink_order),
            backlink_context: (old.backlink_context != display.backlink_context)
                .then_some(display.backlink_context),
            backlink_collapse: (old.backlink_collapse != display.backlink_collapse)
                .then_some(display.backlink_collapse),
            backlink_folded: (old.backlink_folded != display.backlink_folded)
                .then_some(display.backlink_folded),
            mentions_folded: (old.mentions_folded != display.mentions_folded)
                .then_some(display.mentions_folded),
            outgoing_folded: (old.outgoing_folded != display.outgoing_folded)
                .then_some(display.outgoing_folded),
            ..Default::default()
        };
        if link_changes != Default::default() {
            d.apply_sidebar_link_options(link_changes, cx);
        }
        if prior_follow != d.explorer_follows() {
            d.followed_file = None;
        }
        let search = d.search_presentation();
        if prior_search.collapsed != search.collapsed {
            d.fold_all_results(cx);
        }
        if old.tag_tree != display.tag_tree || old.tag_order != display.tag_order {
            d.set_main_tag_options(display.tag_tree, display.tag_order);
        }
        if old.property_order != display.property_order {
            d.sidebar
                .catalog
                .resort(display.property_order, &d.workspace, cx);
        }
        let search_changed = old.match_case != display.match_case
            || prior_search.extended != search.extended
            || prior_search.order != search.order;
        if old.match_case != display.match_case {
            d.case_sensitive = display.match_case;
            d.offset = 0;
        }
        let opening_files = commands
            .iter()
            .any(|(_, cmd)| matches!(cmd, Cmd::FilesPane));
        if opening_files || old.match_case != display.match_case {
            // Parking a query normally commits a pending history entry. An
            // import must not record it under the newly selected case mode.
            d.schedule_recent("");
        }
        let order_changed = prior_order != d.explorer_order();
        if order_changed {
            d.tree_cache = None;
        }
        let switching = !commands.is_empty();
        for (group, cmd) in commands {
            if group == 1 {
                // As in layout restore, route to the primary inspector even
                // when this tab was previously docked beside navigation.
                d.left = false;
            }
            d.action(cmd, w, cx);
        }
        // FilesPane already refreshes the tree when it parks a query.
        if !opening_files {
            if order_changed && d.term.is_empty() {
                d.refresh_tree_order(cx);
            } else if search_changed && !d.term.is_empty() {
                d.refresh(cx);
            }
        }
        d.widths = target.widths;
        [d.left, d.right] = target.expanded;
        if switching {
            d.focus_document(w, cx);
        }
        cx.notify();
        Ok(self.count())
    }
}

fn catalog_order_id((count, reverse): (bool, bool)) -> &'static str {
    match (count, reverse) {
        (true, false) => "frequency",
        (true, true) => "frequencyReverse",
        (false, false) => "alphabetical",
        (false, true) => "alphabeticalReverse",
    }
}

fn group_id(index: usize) -> &'static str {
    if index == 0 {
        "navigation"
    } else {
        "inspector"
    }
}

fn tab_name(id: &str, l: vault::UiLanguage) -> &'static str {
    match id {
        "files" => l.text("Файлы", "Files"),
        "search" => l.text("Поиск", "Search"),
        "bookmarks" => l.text("Закладки", "Bookmarks"),
        "all-properties" => l.text("Все свойства", "All properties"),
        "properties" => l.text("Свойства", "Properties"),
        "backlinks" => l.text("Обратные ссылки", "Backlinks"),
        "outgoing" => l.text("Исходящие ссылки", "Outgoing links"),
        "outline" => l.text("Структура", "Outline"),
        "tags" => l.text("Теги", "Tags"),
        "mentions" => l.text("Упоминания", "Mentions"),
        "footnotes" => l.text("Сноски", "Footnotes"),
        "history" => l.text("История", "History"),
        _ => "—",
    }
}

impl Field {
    fn label(self, l: vault::UiLanguage) -> &'static str {
        match self {
            Self::BacklinkOrder => l.text("Обратные ссылки · Сортировка", "Backlinks · Sort order"),
            Self::BacklinkContext => l.text(
                "Обратные ссылки · Дополнительный контекст",
                "Backlinks · Extra context",
            ),
            Self::BacklinkCollapse => l.text(
                "Обратные ссылки · Сворачивать результаты",
                "Backlinks · Collapse results",
            ),
            Self::BacklinkFolded => l.text(
                "Обратные ссылки · Свернуть раздел",
                "Backlinks · Fold linked mentions",
            ),
            Self::MentionsFolded => {
                l.text("Свернуть упоминания без ссылки", "Fold unlinked mentions")
            }
            Self::OutgoingFolded => l.text(
                "Исходящие ссылки · Свернуть раздел",
                "Outgoing links · Fold section",
            ),
            Self::FileOrder => l.text("Проводник · Сортировка", "Files · Sort order"),
            Self::FollowFile => l.text(
                "Проводник · Показывать активный файл",
                "Files · Reveal active file",
            ),
            Self::SearchOrder => l.text("Поиск · Сортировка", "Search · Sort order"),
            Self::MatchCase => l.text("Поиск · Учитывать регистр", "Search · Match case"),
            Self::Explain => l.text("Поиск · Объяснение запроса", "Search · Explain query"),
            Self::Collapse => l.text(
                "Поиск · Сворачивать результаты",
                "Search · Collapse results",
            ),
            Self::Context => l.text("Поиск · Дополнительный контекст", "Search · Extra context"),
            Self::TagTree => l.text("Теги · Показывать дерево", "Tags · Show hierarchy"),
            Self::TagOrder => l.text("Теги · Сортировка", "Tags · Sort order"),
            Self::PropertyOrder => {
                l.text("Все свойства · Сортировка", "All properties · Sort order")
            }
            Self::Active(0) => l.text("Выбранная вкладка навигации", "Selected navigation tab"),
            Self::Active(_) => l.text("Выбранная вкладка инспектора", "Selected inspector tab"),
            Self::Width(0, _) => l.text("Ширина навигации", "Navigation width"),
            Self::Width(..) => l.text("Ширина инспектора", "Inspector width"),
            Self::Expanded(0) => l.text("Видимость навигации", "Navigation visibility"),
            Self::Expanded(_) => l.text("Видимость инспектора", "Inspector visibility"),
            Self::Navigation => l.text("Порядок вкладок навигации", "Navigation tab order"),
            Self::Inspector => l.text("Порядок вкладок инспектора", "Inspector tab order"),
            Self::Swapped => l.text("Сторона навигации", "Navigation side"),
            Self::Dock(id) => tab_name(id, l),
        }
    }
    fn describe(self, s: &State, l: vault::UiLanguage) -> String {
        let order = |ids: &[String]| {
            ids.iter()
                .map(|id| tab_name(id, l))
                .collect::<Vec<_>>()
                .join(" → ")
        };
        match self {
            Self::FileOrder => s.display.file_order.label_in(l).into(),
            Self::BacklinkOrder => s.display.backlink_order.label_in(l).into(),
            Self::SearchOrder => s.display.search_order.label_in(l).into(),
            Self::TagOrder | Self::PropertyOrder => match if matches!(self, Self::TagOrder) {
                s.display.tag_order
            } else {
                s.display.property_order
            } {
                (false, false) => l.text("Имя · А → Я", "Name · A → Z"),
                (false, true) => l.text("Имя · Я → А", "Name · Z → A"),
                (true, false) => l.text("Сначала частые", "Most frequent first"),
                (true, true) => l.text("Сначала редкие", "Least frequent first"),
            }
            .into(),
            Self::FollowFile
            | Self::BacklinkContext
            | Self::BacklinkCollapse
            | Self::BacklinkFolded
            | Self::MentionsFolded
            | Self::OutgoingFolded
            | Self::MatchCase
            | Self::Explain
            | Self::Collapse
            | Self::Context
            | Self::TagTree => if self.value(s) == true {
                l.text("Вкл.", "On")
            } else {
                l.text("Выкл.", "Off")
            }
            .into(),
            Self::Active(i) => tab_name(s.active[i], l).into(),
            Self::Width(i, _) => format!("{} px", s.widths[i]),
            Self::Expanded(i) => if s.expanded[i] {
                l.text("развёрнута", "expanded")
            } else {
                l.text("свёрнута", "collapsed")
            }
            .into(),
            Self::Navigation => order(&s.tabs.navigation),
            Self::Inspector => order(&s.tabs.inspector),
            Self::Swapped => if s.swapped {
                l.text("справа", "right")
            } else {
                l.text("слева", "left")
            }
            .into(),
            Self::Dock(id) => if s.tabs.docked.contains(id) {
                l.text("с навигацией", "with navigation")
            } else {
                l.text("напротив навигации", "opposite navigation")
            }
            .into(),
        }
    }
}

impl Preferences {
    pub(super) fn sidebar_import_panel(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let l = self.language;
        let button = |id: usize, title: String| {
            div()
                .id(("sidebar-import", id))
                .role(Role::Button)
                .aria_label(title.clone())
                .tab_index(0)
                .cursor_pointer()
                .focus_visible(|b| b.underline())
                .bg(bg)
                .rounded_md()
                .px_2()
                .py_1()
                .child(title)
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let Some(plan) = &self.sidebar_import else {
            return panel.child(button(0,l.text("Импортировать боковые панели из буфера обмена…","Import sidebars from clipboard…").into())
                .on_click(cx.listener(|s,_,_,cx|{
                    s.sidebar_import=cx.read_from_clipboard().and_then(|v|v.text()).and_then(|text|{
                        Plan::build(s.desk.upgrade()?.read(cx),&text,cx).ok()
                    });
                    s.error=if s.sidebar_import.is_none(){
                        s.language.text("Проверьте JSON до 64 КиБ. Вкладки навигации должны быть на одной стороне, без дубликатов на другой.",
                            "Check JSON up to 64 KiB. Keep navigation on one side and avoid duplicate tabs on opposite sides.").into()
                    } else {String::new()};
                    cx.notify();
                }))).child(div().text_xs().text_color(muted).child(l.text(
                    "Скопируйте объект JSON с полями left и right из копии workspace.json. Открытые документы не переносятся.",
                    "Copy a JSON object with left and right from a copy of workspace.json. Open documents are not imported.")));
        };
        let stamp = plan.token();
        panel = panel.child(format!(
            "{} {} · {} {}",
            l.text("Выбрано", "Selected"),
            plan.count(),
            l.text("Пропущено", "Skipped"),
            plan.ignored
        ));
        if plan
            .fields
            .iter()
            .any(|field| matches!(field, Field::Width(..) | Field::Expanded(_)))
        {
            panel=panel.child(div().text_xs().text_color(muted).child(l.text(
                "Размер и видимость относятся к группам главного окна. В узком окне панель может быть уже.",
                "Size and visibility follow the main window's tab groups. A narrow window may limit the displayed width.")));
        }
        for (i, &field) in plan.fields.iter().enumerate() {
            let label = field.label(l);
            if plan.selectable(i) {
                let selected = plan.selected[i];
                let guard = stamp.clone();
                panel = panel.child(
                    button(
                        i + 1,
                        format!("{} {label}", if selected { "☑" } else { "☐" }),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.sidebar_import
                            && p.token() == guard
                        {
                            let _ = p.set_row(i, !selected);
                            cx.notify();
                        }
                    })),
                );
            } else {
                panel = panel.child(div().text_color(muted).child(label));
            }
            for (scope, a, b) in plan.comparisons(field) {
                let scope = match scope {
                    "window" => l.text("Главное окно", "Main window"),
                    "vault" => l.text("Хранилище", "Vault"),
                    _ => l.text("Раскладка", "Layout"),
                };
                if let Field::Width(group, raw) = field
                    && raw != f64::from(b.widths[group])
                {
                    panel = panel.child(div().text_xs().text_color(muted).child(format!(
                        "{} {raw} px · {}",
                        l.text("В источнике", "Source"),
                        l.text(
                            "Целое значение от 160 до 600 px",
                            "Whole pixels from 160 to 600"
                        )
                    )));
                }
                let old = field.describe(a, l);
                let new = field.describe(b, l);
                let detail = if old == new {
                    format!("{scope} · {old}")
                } else {
                    format!("{scope} · {old}\n{} · {new}", l.text("Станет", "After"))
                };
                panel = panel.child(div().text_xs().text_color(muted).child(detail));
            }
        }
        let mut actions = div().flex().flex_wrap().gap_2();
        for (id, title) in [
            (50, l.text("Выбрать всё", "Select all")),
            (51, l.text("Снять выбор", "Deselect all")),
            (52, l.text("Применить", "Apply")),
            (53, l.text("Отмена", "Cancel")),
        ] {
            if id == 52 && plan.count() == 0 {
                continue;
            }
            let guard = stamp.clone();
            actions = actions.child(button(id, title.into()).on_click(cx.listener(
                move |s, _, _, cx| {
                    let Some(plan) = s.sidebar_import.as_mut().filter(|p| p.token() == guard)
                    else {
                        return;
                    };
                    s.error.clear();
                    match id {
                        50 | 51 => plan.select_all(id == 50),
                        52 => {
                            let Some(owner) = s.desk.upgrade() else {
                                return;
                            };
                            if s.owner
                                .update(cx, |_, editor, cx| {
                                    owner.update(cx, |d, cx| plan.commit(d, editor, cx))
                                })
                                .is_ok_and(|r| r.is_ok())
                            {
                                s.sidebar_import = None;
                            } else {
                                s.error = s
                                    .language
                                    .text(
                                        "Боковые панели изменились или заняты. Повторите просмотр.",
                                        "Sidebars changed or busy. Review again.",
                                    )
                                    .into();
                            }
                        }
                        _ => s.sidebar_import = None,
                    }
                    cx.notify();
                },
            )));
        }
        panel.child(actions)
    }
}
