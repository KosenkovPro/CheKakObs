//! Search open views without opening another copy of a document.
use super::*;
mod mcp;
use grid::Pick;
pub(super) use mcp::Views;
use popout::linked::SlotIdentity;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Main(PaneTarget),
    Window(AnyWindowHandle),
    Detached(AnyWindowHandle),
    Web,
    Graph,
}

#[derive(Clone)]
pub(super) struct Hit {
    pub title: String,
    pub details: String,
    pub icon: Icon,
    pub pinned: Option<bool>,
    linked_path: Option<String>,
    conflict: bool,
    place: Place,
    pick: Pick,
    group: Option<std::sync::Weak<()>>,
    slot: Option<SlotIdentity>,
    editor: Option<EntityId>,
    web: Option<std::rc::Weak<()>>,
}

const FILTERS: [(&str, &str); 5] = [
    ("is:pinned", "Закреплённые"),
    ("is:linked", "Связанные"),
    ("is:conflict", "Конфликты"),
    ("is:main", "Главное окно"),
    ("is:window", "Другие окна"),
];

pub(super) struct TabQuery {
    flags: [bool; 5],
    text: String,
}

impl TabQuery {
    pub(super) fn parse(mut input: &str) -> Self {
        let mut flags = [false; 5];
        input = input.trim_start();
        while !input.is_empty() {
            let (word, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
            let Some(i) = FILTERS
                .iter()
                .position(|(key, _)| word.eq_ignore_ascii_case(key))
            else {
                break;
            };
            flags[i] = true;
            input = rest.trim_start();
        }
        Self {
            flags,
            text: input.to_owned(),
        }
    }
    fn normalized(mut self) -> Self {
        self.text = self.text.trim().to_lowercase().replace('ё', "е");
        self
    }
    pub(super) fn controls(&self) -> impl Iterator<Item = (&'static str, bool, String)> + '_ {
        FILTERS.iter().enumerate().map(|(i, &(_, title))| {
            let mut next = self.flags;
            next[i] = !next[i];
            if next[i] && i >= 3 {
                next[if i == 3 { 4 } else { 3 }] = false;
            }
            let mut query = String::new();
            for ((key, _), enabled) in FILTERS.into_iter().zip(next) {
                if enabled {
                    query.push_str(key);
                    query.push(' ');
                }
            }
            query.push_str(&self.text);
            (title, self.flags[i], query)
        })
    }
}

impl Hit {
    fn new(place: Place, pick: Pick, label: &str, section: &str) -> Self {
        let (dir, title) = label.rsplit_once('/').unwrap_or(("", label));
        let icon = if label.ends_with(".canvas") {
            Icon::Canvas
        } else if label.ends_with(".base") {
            Icon::Table
        } else {
            Icon::File
        };
        Self {
            title: title.strip_suffix(".md").unwrap_or(title).to_owned(),
            details: if dir.is_empty() {
                section.into()
            } else {
                format!("{section} · {dir}")
            },
            icon,
            pinned: None,
            linked_path: None,
            conflict: false,
            place,
            pick,
            group: None,
            slot: None,
            editor: None,
            web: None,
        }
    }
    fn score(&self, filter: &TabQuery, label: &str) -> Option<(u8, usize, usize)> {
        let states = [
            self.pinned == Some(true),
            self.linked_path.is_some(),
            self.conflict,
            self.in_main(),
            !self.in_main(),
        ];
        if filter
            .flags
            .iter()
            .zip(states)
            .any(|(required, actual)| *required && !actual)
        {
            return None;
        }
        let query = &filter.text;
        let path = match &self.pick {
            Pick::Note(p) | Pick::File(p) => p.as_str(),
            _ => self.linked_path.as_deref().unwrap_or(&self.title),
        };
        [self.title.as_str(), path, self.details.as_str(), label]
            .into_iter()
            .filter_map(|s| hotkeys::match_score(s, query))
            .min()
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        self.place == other.place
            && self.pick == other.pick
            && self.slot == other.slot
            && self.editor == other.editor
            && match (&self.group, &other.group) {
                (Some(a), Some(b)) => a.ptr_eq(b),
                (None, None) => true,
                _ => false,
            }
            && match (&self.web, &other.web) {
                (Some(a), Some(b)) => a.ptr_eq(b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Desk {
    fn tab_hit(
        &self,
        place: Place,
        editors: &std::collections::HashMap<&str, &Tab>,
        row: Option<&tabs::WindowRow>,
        pick: Pick,
        section: &str,
    ) -> Hit {
        let mut hit = match &pick {
            Pick::Blank(i) => {
                let link = row.and_then(|r| r.links.get(i));
                let query = row
                    .and_then(|r| r.quick_tabs.get(i))
                    .map(|q| q.borrow().query.clone())
                    .unwrap_or_default();
                let mut hit = if let Some(link) = link {
                    let mut h = Hit::new(
                        place,
                        pick.clone(),
                        link.path(self),
                        &format!("{section} · Связанный вид"),
                    );
                    h.editor = Some(link.source);
                    h.linked_path = Some(link.path(self).to_owned());
                    h.pinned = Some(link.pinned.get());
                    h.conflict = self
                        .link_source(link.source)
                        .is_some_and(|t| t.conflict.is_some());
                    h
                } else {
                    let mut h = Hit::new(place, pick.clone(), "Новая вкладка", section);
                    if !query.is_empty() {
                        h.title = format!("Поиск · {query}");
                        h.icon = Icon::Search;
                    }
                    h
                };
                hit.slot = row.map(|r| SlotIdentity::at(r, *i));
                hit
            }
            Pick::Note(path) => {
                let mut h = Hit::new(place, pick.clone(), path, section);
                if let Some(t) = editors.get(path.as_str()) {
                    h.editor = Some(t.e.entity_id());
                    h.pinned = match place {
                        Place::Main(PaneTarget::Active) => Some(t.pinned),
                        Place::Window(_) => Some(t.window_pinned()),
                        Place::Main(PaneTarget::Secondary) => self
                            .split
                            .as_ref()
                            .and_then(|p| p.state.other.iter().find(|v| v.path == *path))
                            .map(|v| v.pinned),
                        Place::Main(PaneTarget::Branch(id)) => self
                            .grid
                            .branches
                            .iter()
                            .find(|(_, p)| p.mirror.entity_id() == id)
                            .and_then(|(_, p)| p.state.other.iter().find(|v| v.path == *path))
                            .map(|v| v.pinned),
                        _ => None,
                    };
                    if t.conflict.is_some() {
                        h.conflict = true;
                        h.details.push_str(" · Конфликт");
                    }
                }
                h
            }
            Pick::File(path) => Hit::new(place, pick.clone(), path, section),
            _ => unreachable!(),
        };
        if hit.pinned == Some(true) {
            hit.details.push_str(" · Закреплено");
        }
        if hit.conflict && hit.linked_path.is_some() {
            hit.details.push_str(" · Конфликт");
        }
        hit.group = row.map(|r| Arc::downgrade(&r.group));
        hit
    }

    fn open_tab_hits(&self) -> Vec<Hit> {
        let editors = self.tabs.iter().map(|t| (t.n.path.as_str(), t)).collect();
        let mut hits = Vec::new();
        let side = self.split.as_ref().is_some_and(|p| p.state.second_active) as usize;
        let order = self.grid.group_order();
        let number = |id| order.iter().position(|&group| group == id).unwrap() + 1;
        let mut groups = Vec::new();
        for other in [false, true] {
            if other && self.split.is_none() {
                continue;
            }
            let n = number(side ^ other as usize);
            let section = format!("Группа {n}");
            let place = Place::Main(if other {
                PaneTarget::Secondary
            } else {
                PaneTarget::Active
            });
            let notes = self.strip_tabs(other);
            let files = self.pane_row(notes.len(), other);
            for &i in files.order.iter() {
                let pick = if let Some(t) = notes.get(i) {
                    Pick::Note(t.n.path.clone())
                } else if let Some(k) = files.file(i) {
                    Pick::File(files.files[k].0.into())
                } else if i >= files.blank_start() {
                    Pick::Blank(i - files.blank_start())
                } else {
                    continue;
                };
                groups.push((
                    n,
                    self.tab_hit(
                        place,
                        &editors,
                        Some(&self.main_links[other as usize]),
                        pick,
                        &section,
                    ),
                ));
            }
        }
        for (i, (_, p)) in self.grid.branches.iter().enumerate() {
            let n = number(i + 2);
            let place = Place::Main(PaneTarget::Branch(p.mirror.entity_id()));
            for (_, _, pick) in Self::branch_items(&p.state) {
                groups.push((
                    n,
                    self.tab_hit(
                        place,
                        &editors,
                        Some(&p.branch_links),
                        pick,
                        &format!("Группа {n}"),
                    ),
                ));
            }
        }
        groups.sort_by_key(|(n, _)| *n);
        hits.extend(groups.into_iter().map(|(_, hit)| hit));
        if self.graph_tab.is_some() || self.graph.is_some() {
            let mut h = Hit::new(Place::Graph, Pick::Current, "Граф", "Главное окно");
            h.icon = Icon::Graph;
            hits.push(h);
        }
        for (i, p) in self.web.items.iter().enumerate() {
            let mut hit = Hit::new(
                p.host.map_or(Place::Web, Place::Detached),
                Pick::Current,
                "Веб-страница",
                "Веб",
            );
            hit.icon = Icon::Globe;
            hit.title = if p.title.is_empty() {
                p.url.clone()
            } else {
                p.title.clone()
            };
            let section = if p.host.is_some() {
                "Отдельное окно"
            } else {
                "Главное окно"
            };
            hit.details = format!("Веб {} · {section} · {}", i + 1, p.url);
            hit.web = self.web.key(i);
            hits.push(hit);
        }
        for (i, &h) in self.popouts.iter().enumerate() {
            let notes = self.window_tabs(h);
            let row = self.window_rows.get(&h.window_id());
            let blanks = self.window_blanks.get(&h.window_id()).map_or(0, Vec::len);
            let section = format!("Окно {}", i + 1);
            for visual in 0..notes.len() + blanks {
                let index = row.map_or(visual, |r| r.slots.logical(visual, notes.len(), 0));
                let pick = if let Some(t) = notes.get(index) {
                    Pick::Note(t.n.path.clone())
                } else {
                    Pick::Blank(index - notes.len())
                };
                hits.push(self.tab_hit(Place::Window(h), &editors, row, pick, &section));
            }
        }
        for (path, slot) in &self.media_out {
            if let (Some(h), Some(id)) = (slot.window, slot.id.get()) {
                let mut hit = Hit::new(
                    Place::Detached(h),
                    Pick::File(path.clone()),
                    path,
                    "Окно вложения",
                );
                hit.editor = Some(id);
                hits.push(hit);
            }
        }
        for (path, link) in &self.files_out {
            let mut hit = Hit::new(
                Place::Detached(link.window),
                Pick::File(path.clone()),
                path,
                "Окно файла",
            );
            hit.editor = Some(link.view.entity_id());
            hits.push(hit);
        }
        hits
    }

    pub(super) fn open_tab_rows(&self, query: &str, recent: bool) -> Vec<(String, Cmd)> {
        let query = TabQuery::parse(query).normalized();
        let mut hits = self
            .open_tab_hits()
            .into_iter()
            .filter_map(|hit| {
                let label = format!("{} · {}", hit.title, hit.details);
                let score = hit.score(&query, &label)?;
                Some((score, label, hit))
            })
            .collect::<Vec<_>>();
        if recent {
            let visits = self.tab_visits.0.borrow();
            hits.sort_by_cached_key(|(score, _, hit)| {
                let rank = visits.iter().position(|v| v.matches(hit));
                // Keep text relevance first. Enter should go back, not reselect the current tab.
                (
                    *score,
                    match rank {
                        Some(0) => usize::MAX,
                        Some(i) => i,
                        None => visits.len() + 1,
                    },
                )
            });
        } else {
            hits.sort_by_key(|row| row.0);
        }
        hits.into_iter()
            .map(|(_, label, hit)| (label, Cmd::TabHit(Box::new(hit))))
            .collect()
    }
    // A view in a secondary pane has its own saved pin, even when the editor
    // is shared with the primary pane. Resolve identity before changing it.
    pub(super) fn set_tab_hit_pin(
        &mut self,
        hit: &Hit,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.move_progress.is_some()
            || hit.pinned.is_none()
            || !self
                .open_tab_hits()
                .iter()
                .any(|h| h.same(hit) && h.pinned == hit.pinned && h.linked_path == hit.linked_path)
        {
            return false;
        }
        match (&hit.pick, hit.place) {
            (Pick::Blank(_), _) => {
                let Some(link) = hit.slot.as_ref().and_then(SlotIdentity::linked_view) else {
                    return false;
                };
                link.pinned.set(enabled);
            }
            (Pick::Note(path), Place::Main(target)) if target != PaneTarget::Active => {
                let pane = match target {
                    PaneTarget::Secondary => self.split.as_mut().map(|p| &mut p.state),
                    PaneTarget::Branch(id) => self
                        .grid
                        .branches
                        .iter_mut()
                        .find(|(_, p)| p.mirror.entity_id() == id)
                        .map(|(_, p)| &mut p.state),
                    PaneTarget::Active => None,
                };
                let Some(view) =
                    pane.and_then(|state| state.other.iter_mut().find(|v| v.path == *path))
                else {
                    return false;
                };
                view.pinned = enabled;
            }
            (Pick::Note(path), place) => {
                let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|t| Some(t.e.entity_id()) == hit.editor && t.n.path == *path)
                else {
                    return false;
                };
                match place {
                    Place::Main(PaneTarget::Active) => tab.pinned = enabled,
                    Place::Window(w) if tab.in_window(w) => tab.popout_pin = Some(enabled),
                    _ => return false,
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn tab_still_open(&self, hit: &Hit) -> bool {
        self.open_tab_hits().iter().any(|current| current.same(hit))
    }
    pub(super) fn jump_open_tab(&mut self, hit: Hit, w: &mut Window, cx: &mut Context<Self>) {
        if self.jump_busy(cx) {
            return;
        }
        match (hit.place, hit.pick) {
            (Place::Main(PaneTarget::Branch(id)), pick) => {
                if let Some(i) = self
                    .grid
                    .branches
                    .iter()
                    .position(|(_, p)| p.mirror.entity_id() == id)
                {
                    self.pick_branch(i, pick, w, cx);
                }
            }
            (Place::Main(PaneTarget::Active), Pick::Note(path)) => self.navigate(path, w, cx),
            (Place::Main(PaneTarget::Secondary), Pick::Note(path)) => {
                self.switch_group(Some(path), w, cx)
            }
            (Place::Main(target), Pick::File(path)) => {
                self.activate_file(path, target == PaneTarget::Secondary, w, cx)
            }
            (Place::Main(PaneTarget::Active), Pick::Blank(i)) => self.show_empty(Some(i), w, cx),
            (Place::Main(PaneTarget::Secondary), Pick::Blank(i)) => {
                self.activate_other_empty(Some(i), w, cx)
            }
            (Place::Window(h), Pick::Note(_)) => {
                if let Some(id) = hit.editor {
                    self.select_window(h, id, cx)
                }
            }
            (Place::Window(h), Pick::Blank(i)) => self.focus_window_slot(h, i, cx),
            (Place::Detached(h), _) => {
                let _ = h.update(cx, |_, w, _| w.activate_window());
            }
            (Place::Web, _) => {
                if let Some(i) = hit.web.and_then(|k| self.web.locate(&k)) {
                    self.focus_web_tab(i, w, cx)
                }
            }
            (Place::Graph, _) if self.graph.is_none() => self.resume_graph(w, cx),
            _ => {}
        }
    }
}

// Remember view identities only. Rebuild titles and destinations from live tabs.
#[derive(Default)]
pub(super) struct Visits(std::cell::RefCell<std::collections::VecDeque<Visit>>);
enum Visit {
    Note(std::sync::Weak<()>, EntityId),
    Window(AnyWindowHandle, EntityId),
    Blank(SlotIdentity, usize),
    File(std::sync::Weak<()>, String),
    Detached(EntityId),
    Web(std::rc::Weak<()>),
    Graph,
}
impl Visit {
    fn same(&self, other: &Self) -> bool {
        use Visit::*;
        match (self, other) {
            (Note(a, x), Note(b, y)) => x == y && a.ptr_eq(b),
            (Window(a, x), Window(b, y)) => x == y && a == b,
            (Blank(a, x), Blank(b, y)) => x == y && a == b,
            (File(a, x), File(b, y)) => x == y && a.ptr_eq(b),
            (Detached(a), Detached(b)) => a == b,
            (Web(a), Web(b)) => a.ptr_eq(b),
            (Graph, Graph) => true,
            _ => false,
        }
    }
    fn matches(&self, h: &Hit) -> bool {
        match (self, &h.pick) {
            (Self::Note(group, id), Pick::Note(_)) => {
                h.editor == Some(*id) && h.group.as_ref().is_some_and(|g| group.ptr_eq(g))
            }
            (Self::Window(w, id), Pick::Note(_)) => {
                h.place == Place::Window(*w) && h.editor == Some(*id)
            }
            (Self::Blank(slot, i), Pick::Blank(j)) => i == j && h.slot.as_ref() == Some(slot),
            (Self::File(group, path), Pick::File(p)) => {
                path == p && h.group.as_ref().is_some_and(|g| group.ptr_eq(g))
            }
            (Self::Detached(id), Pick::File(_)) => h.editor == Some(*id),
            (Self::Web(key), _) => h.web.as_ref().is_some_and(|k| key.ptr_eq(k)),
            (Self::Graph, _) => h.place == Place::Graph,
            _ => false,
        }
    }
}
impl Visits {
    fn push(&self, v: Visit) {
        let mut order = self.0.borrow_mut();
        if order.front().is_some_and(|head| head.same(&v)) {
            return;
        }
        order.retain(|old| !old.same(&v));
        order.push_front(v);
        order.truncate(256);
    }
    pub(super) fn detached(&self, id: EntityId) {
        self.push(Visit::Detached(id));
    }
    pub(super) fn web(&self, key: std::rc::Weak<()>) {
        self.push(Visit::Web(key));
    }
}
impl Desk {
    pub(super) fn remember_main_tab(&self) {
        let row = &self.main_links[0];
        let visit = if self.graph.is_some() {
            Visit::Graph
        } else if let Some(i) = self.web.active {
            let Some(key) = self.web.key(i) else { return };
            Visit::Web(key)
        } else if let Some(i) = self.empty_index() {
            Visit::Blank(SlotIdentity::at(row, i), i)
        } else if self.special_view() {
            let Some(path) = self
                .pdf
                .active
                .as_ref()
                .map(|t| &t.path)
                .or_else(|| self.board.as_ref().map(|t| &t.path))
                .or_else(|| self.base.as_ref().map(|t| &t.path))
            else {
                return;
            };
            let group = Arc::downgrade(&row.group);
            if matches!(self.tab_visits.0.borrow().front(), Some(Visit::File(g,p)) if g.ptr_eq(&group) && p==path)
            {
                return;
            }
            Visit::File(group, path.clone())
        } else if let Some(t) = self.tabs.get(self.active) {
            Visit::Note(Arc::downgrade(&row.group), t.e.entity_id())
        } else {
            return;
        };
        self.tab_visits.push(visit);
    }
    pub(super) fn remember_window_tab(
        &self,
        h: AnyWindowHandle,
        id: Option<EntityId>,
        blank: Option<usize>,
    ) {
        if let Some(i) = blank {
            if let Some(row) = self.window_rows.get(&h.window_id()) {
                self.tab_visits
                    .push(Visit::Blank(SlotIdentity::at(row, i), i));
            }
        } else if let Some(id) = id {
            self.tab_visits.push(Visit::Window(h, id));
        }
    }
}

impl Desk {
    pub(super) fn window_tab_button(&self, recent: bool) -> Stateful<Div> {
        let (cmd, icon, id) = if recent {
            (Cmd::RecentTabs, Icon::Clock, "window-recent-tabs")
        } else {
            (Cmd::FindTabs, Icon::TabList, "window-tab-list")
        };
        let label = hotkeys::Command::lookup(&cmd)
            .map(|entry| entry.label(&self.workspace))
            .unwrap_or_else(|| "Открытые вкладки".into());
        let hover = self.selected();
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .size(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .rounded_md()
            .hover(move |d| d.bg(hover))
            .child(self.glyph(icon, 16.).into_any_element())
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx))
    }

    pub(super) fn show_window_tabs(
        &mut self,
        cmd: Cmd,
        origin: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recent = matches!(cmd, Cmd::RecentTabs);
        if let Some(p) = &self.picker {
            if matches!(p.mode, picker::Mode::OpenTabs(mode) if mode == recent) {
                p.input.update(cx, |input, cx| input.focus(w, cx));
            }
        } else if !self.web_obscured()
            && self.deleting.is_none()
            && !self.jump_busy(cx)
            && self.enabled(&cmd)
        {
            self.action(cmd, w, cx);
            if let Some(p) = &mut self.picker
                && matches!(p.mode, picker::Mode::OpenTabs(_))
            {
                p.tab_origin = Some(origin);
            }
        }
        w.activate_window();
    }
}
