//! Search open views without opening another copy of a document.
use super::*;
mod mcp;
mod menu;
mod neighbors;
pub(crate) use neighbors::Side;
use grid::Pick;
pub(super) use mcp::Views;

#[derive(Clone, Copy)]
pub(crate) enum MoveTarget {
    Default,
    Main(usize, usize),
    Window(AnyWindowHandle, usize),
}

#[derive(Clone, Copy)]
pub(crate) enum WindowTab {
    File(EntityId),
    Editor(EntityId),
    Blank(usize),
}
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
    marks: Option<Arc<highlight::Marks>>,
    linked_path: Option<String>,
    video_path: Option<String>,
    group_number: Option<usize>,
    window_number: Option<usize>,
    conflict: bool,
    place: Place,
    pick: Pick,
    group: Option<std::sync::Weak<()>>,
    slot: Option<SlotIdentity>,
    editor: Option<EntityId>,
    web: Option<std::rc::Weak<()>>,
}

mod query;
mod highlight;
pub(super) use query::TabQuery;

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
            marks: None,
            linked_path: None,
            video_path: None,
            group_number: None,
            window_number: None,
            conflict: false,
            place,
            pick,
            group: None,
            slot: None,
            editor: None,
            web: None,
        }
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
        let lang = self.appearance.language;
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
                        &format!("{section} · {}", lang.text("Связанный вид", "Linked view")),
                    );
                    h.editor = Some(link.source);
                    h.linked_path = Some(link.path(self).to_owned());
                    h.pinned = Some(link.pinned.get());
                    h.conflict = self
                        .link_source(link.source)
                        .is_some_and(|t| t.conflict.is_some());
                    h
                } else {
                    let mut h = Hit::new(place, pick.clone(), lang.text("Новая вкладка", "New tab"), section);
                    if !query.is_empty() {
                        h.title = format!("{} · {query}", lang.text("Поиск", "Search"));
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
                        h.details.push_str(lang.text(" · Конфликт", " · Conflict"));
                    }
                }
                h
            }
            Pick::File(path) => {
                let mut h=Hit::new(place,pick.clone(),path,section);
                h.pinned=row.map(|r|r.file_pins.contains(path));
                h
            }
            _ => unreachable!(),
        };
        if hit.pinned == Some(true) {
            hit.details.push_str(lang.text(" · Закреплено", " · Pinned"));
        }
        if hit.conflict && hit.linked_path.is_some() {
            hit.details.push_str(lang.text(" · Конфликт", " · Conflict"));
        }
        hit.group = row.map(|r| Arc::downgrade(&r.group));
        hit
    }

    // Keep the existing editor window ordinals. Single-view windows follow
    // them in stable ID order, independent of file hash maps and tab filters.
    pub(super) fn tab_window_numbers(&self) -> std::collections::HashMap<WindowId,usize> {
        let mut numbers=self.popouts.iter().enumerate()
            .map(|(i,h)|(h.window_id(),i+1)).collect::<std::collections::HashMap<_,_>>();
        let mut separate=self.web.items.iter().filter_map(|p|p.host)
            .chain(self.media_out.values().filter(|s|s.id.get().is_some()).filter_map(|s|s.window))
            .chain(self.files_out.values().map(|f|f.window))
            .map(|h|h.window_id()).collect::<Vec<_>>();
        separate.sort_by_key(WindowId::as_u64);
        for id in separate {
            let n=numbers.len()+1;
            numbers.entry(id).or_insert(n);
        }
        numbers
    }

    fn open_tab_hits(&self) -> Vec<Hit> {
        let lang = self.appearance.language;
        let editors = self.tabs.iter().map(|t| (t.n.path.as_str(), t)).collect();
        let mut hits = Vec::new();
        let side = self.split.as_ref().is_some_and(|p| p.state.second_active) as usize;
        let order = if self.split.is_some() { self.grid.group_order() } else { vec![0] };
        let number = |id| order.iter().position(|&group| group == id).unwrap() + 1;
        let mut groups = Vec::new();
        let mut page_slots = vec![usize::MAX - 1; self.web.items.len()];
        for other in [false, true] {
            if other && self.split.is_none() {
                continue;
            }
            let n = number(side ^ other as usize);
            let section = format!("{} {n}", lang.text("Группа", "Group"));
            let place = Place::Main(if other {
                PaneTarget::Secondary
            } else {
                PaneTarget::Active
            });
            let notes = self.strip_tabs(other);
            let files = self.pane_row(notes.len(), other);
            for (pos, &i) in files.order.iter().enumerate() {
                let pick = if let Some(t) = notes.get(i) {
                    Pick::Note(t.n.path.clone())
                } else if let Some(k) = files.file(i) {
                    Pick::File(files.files[k].0.into())
                } else if i >= files.blank_start() {
                    Pick::Blank(i - files.blank_start())
                } else {
                    if i > notes.len() {
                        page_slots[i - notes.len() - 1 - files.files.len()] = pos;
                    }
                    continue;
                };
                groups.push((
                    n, pos,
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
            for (pos, (_, _, pick)) in self.branch_items(&p.state).into_iter().enumerate() {
                groups.push((
                    n, pos,
                    self.tab_hit(
                        place,
                        &editors,
                        Some(&p.branch_links),
                        pick,
                        &format!("{} {n}", lang.text("Группа", "Group")),
                    ),
                ));
            }
        }
        let mut detached_pages = Vec::new();
        for g in self.graph_tabs() {
            let mut h = Hit::new(Place::Graph, Pick::Current, lang.text("Граф", "Graph"), lang.text("Главное окно", "Main window"));
            h.pinned = Some(g.tab_pinned);
            h.editor = Some(g.query.entity_id());
            h.group = Some(Arc::downgrade(&self.graph_owner(g)));
            let graph_group = self.graph_position(g);
            h.group_number = Some(graph_group);
            if let Some(path) = &g.options.local {
                h.title = lang.text("Локальный граф", "Local graph").into();
                h.details = format!("{} · {path}", lang.text("Главное окно", "Main window"));
            }
            h.icon = Icon::Graph;
            h.details = format!("{} {graph_group} · {}", lang.text("Группа", "Group"), h.details);
            groups.push((graph_group, usize::MAX, h));
        }
        let page_groups = self.graph_groups();
        for (i, p) in self.web.items.iter().enumerate() {
            let mut hit = Hit::new(
                p.host.map_or(Place::Web, Place::Detached),
                Pick::Current,
                lang.text("Веб-страница", "Web page"),
                lang.text("Веб", "Web"),
            );
            hit.icon = Icon::Globe;
            hit.title = if p.title.is_empty() {
                p.url.clone()
            } else {
                p.title.clone()
            };
            let section = if p.host.is_some() {
                lang.text("Отдельное окно", "Separate window")
            } else {
                lang.text("Главное окно", "Main window")
            };
            hit.details = format!("{} {} · {section} · {}", lang.text("Веб", "Web"), i + 1, p.url);
            let owner = self.page_owner(i);
            hit.group = Some(Arc::downgrade(owner));
            if p.host.is_none() {
                let group = page_groups.iter().position(|g| Arc::ptr_eq(g, owner))
                    .map_or_else(|| number(side), |pos| pos + 1);
                hit.group_number = Some(group);
                hit.details = format!("{} {group} · {}", lang.text("Группа", "Group"), hit.details);
            }
            hit.video_path = p.video.clone();
            hit.web = self.web.key(i);
            hit.pinned = Some(p.pinned);
            if let Some(group) = hit.group_number {
                groups.push((group, page_slots[i], hit));
            } else {
                detached_pages.push(hit);
            }
        }
        // Keep document order stable and place parked pages before trailing graphs.
        groups.sort_by_key(|(n, pos, _)| (*n, *pos));
        hits.extend(groups.into_iter().map(|(number, _, mut hit)| {
            hit.group_number = Some(number);
            hit
        }));
        hits.extend(detached_pages);
        for (i, &h) in self.popouts.iter().enumerate() {
            let notes = self.window_tabs(h);
            let row = self.window_rows.get(&h.window_id());
            let blanks = self.window_blanks.get(&h.window_id()).map_or(0, Vec::len);
            let section = format!("{} {}", lang.text("Окно", "Window"), i + 1);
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
                    lang.text("Окно вложения", "Attachment window"),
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
                lang.text("Окно файла", "File window"),
            );
            hit.editor = Some(link.view.entity_id());
            let owner=self.detached_file_row(path);
            hit.group=Some(Arc::downgrade(&owner.group));
            hit.pinned=Some(owner.file_pins.contains(path));
            if hit.pinned==Some(true){hit.details.push_str(lang.text(" · Закреплено", " · Pinned"));}
            hits.push(hit);
        }
        let numbers=self.tab_window_numbers();
        for hit in &mut hits {
            if let Place::Window(w)|Place::Detached(w)=hit.place
                && let Some(&n)=numbers.get(&w.window_id()) {
                hit.window_number=Some(n);
                if matches!(hit.place,Place::Detached(_)) {
                    hit.details=format!("{} {n} · {}",lang.text("Окно","Window"),hit.details);
                }
            }
        }
        hits
    }

    pub(super) fn open_tab_rows(&self, query: &str, recent: bool, types: &mut std::collections::BTreeSet<&'static str>) -> Vec<(String, Cmd)> {
        let query = TabQuery::parse(query).normalized();
        let mut hits = self
            .open_tab_hits()
            .into_iter()
            .filter_map(|mut hit| {
                types.insert(hit.document_type());
                let mut label = format!("{} · {}", hit.title, hit.details);
                let (score,source) = hit.score(&query, &label)?;
                if !query.text().is_empty(){
                    hit.mark_match(source,&label,query.text());
                    label=format!("{} · {}",hit.title,hit.details);
                }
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
    pub(super) fn file_pin_menu(
        menu: gpui_component::menu::PopupMenu,
        owner: &WeakEntity<Desk>,
        group: &std::sync::Weak<()>,
        path: &str,
        w: &mut Window,
        cx: &mut Context<gpui_component::menu::PopupMenu>,
    ) -> gpui_component::menu::PopupMenu {
        let Some(desk) = owner.upgrade() else {
            return menu;
        };
        let Some(hit) = desk.read(cx).open_tab_hits().into_iter().find(|h| {
            matches!(h.place, Place::Main(_))
                && matches!(&h.pick,Pick::File(p) if p==path)
                && h.group.as_ref().is_some_and(|id| id.ptr_eq(group))
        }) else {
            return menu;
        };
        let menu = Self::pin_menu_item(menu, desk.clone(), hit.clone(), cx);
        if desk.read(cx).files_out.contains_key(path) {
            return menu;
        }
        let menu = Views::move_menu(menu, &desk, &hit, w, cx);
        Self::close_tab_item(menu, desk, hit, cx)
    }

    pub(super) fn page_pin_menu(
        menu: gpui_component::menu::PopupMenu,
        owner: &WeakEntity<Desk>,
        key: &std::rc::Weak<()>,
        cx: &App,
    ) -> gpui_component::menu::PopupMenu {
        let Some(desk) = owner.upgrade() else { return menu };
        let Some(hit) = desk.read(cx).open_tab_hits().into_iter()
            .find(|h| h.web.as_ref().is_some_and(|k| k.ptr_eq(key)))
        else { return menu };
        let mut menu = Self::pin_menu_item(menu, desk.clone(), hit, cx);
        let s = desk.read(cx);
        let Some(i) = s.web.locate(key) else { return menu };
        let lang = s.appearance.language;
        let source = s.page_owner(i);
        let page = &s.web.items[i];
        let enable = !page.remembered();
        let label = if enable {
            lang.text("Сохранить адрес вкладки в рабочем пространстве", "Save tab destination in workspace")
        } else {
            lang.text("Не сохранять адрес вкладки", "Stop saving tab destination")
        };
        let page_key = key.clone();
        let target = page.destination().to_owned();
        let desk_owner = owner.clone();
        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = desk_owner.update(cx, |s, cx| {
                let Some(i) = s.web.locate(&page_key) else { return };
                if s.web.items[i].destination() != target { return; }
                if let Err(message) = s.remember_page(i, enable, cx) {
                    s.status = message.into();
                    cx.notify();
                }
            });
        }));
        for (index, group) in s.graph_groups().into_iter().enumerate() {
            if Arc::ptr_eq(&group, source) { continue; }
            let title = format!("{} {}", lang.text("Переместить в группу", "Move to group"), index + 1);
            let owner = owner.clone();
            let from = Arc::downgrade(source);
            let key = key.clone();
            menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                let _ = owner.update(cx, |s, cx| {
                    let Some(page) = s.web.locate(&key) else { return };
                    if !from.ptr_eq(&Arc::downgrade(s.page_owner(page))) || Views::guard_move(s, cx).is_err() {
                        return;
                    }
                    if let Err(message) = s.place_page(page, &group, w, cx) {
                        s.status = message.into();
                        cx.notify();
                    }
                });
            }));
        }
        menu
    }

    fn pin_menu_item(
        menu: gpui_component::menu::PopupMenu,
        desk: Entity<Desk>,
        hit: Hit,
        cx: &App,
    ) -> gpui_component::menu::PopupMenu {
        let lang = desk.read(cx).appearance.language;
        let Some(pinned) = hit.pinned else {
            return menu;
        };
        let label = if pinned {
            lang.text("Открепить вкладку", "Unpin tab")
        } else {
            lang.text("Закрепить вкладку", "Pin tab")
        };
        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            desk.update(cx, |s, cx| {
                s.set_tab_hit_pin(&hit, !pinned, cx);
            });
        }))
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
            (Pick::Current, Place::Graph) => {
                let Some(graph) = hit.editor.and_then(|id| self.graph_by_id_mut(id)) else {
                    return false;
                };
                graph.tab_pinned = enabled;
            }
            (Pick::Current, Place::Web | Place::Detached(_)) => {
                let Some(i) = hit.web.as_ref().and_then(|key| self.web.locate(key)) else {
                    return false;
                };
                self.web.items[i].pinned = enabled;
            }
            (Pick::File(path),_)=>{
                let Some(group)=hit.group.as_ref().and_then(|g|g.upgrade()) else{return false};
                return self.set_file_pin(&group,path,enabled,cx);
            }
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
            (Place::Graph, _) => {
                if let Some(id) = hit.editor && !self.graph_active(id) && let Some(g) = self.graph_by_id(id) {
                    self.place_graph(id, &self.graph_owner(g), w, cx);
                }
            }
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
    Graph(EntityId),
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
            (Graph(a), Graph(b)) => a == b,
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
            (Self::Graph(id), _) => h.place == Place::Graph && h.editor == Some(*id),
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
        let visit = if let Some(graph) = &self.graph {
            Visit::Graph(graph.query.entity_id())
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
            .map(|entry| entry.label(&self.workspace, self.appearance.language))
            .unwrap_or_else(|| self.appearance.language.text("Открытые вкладки", "Open tabs").into());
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

    pub(crate) fn scoped_tabs(&mut self,query:String,w:&mut Window,cx:&mut Context<Self>)->bool {
        if self.picker.is_some() || self.web_obscured() || self.jump_busy(cx)
            || self.mcp_dialog_open() || !self.enabled(&Cmd::FindTabs) {return false;}
        self.start_picker(picker::Mode::OpenTabs(false),w,cx);
        let Some(p)=self.picker.as_mut().filter(|p|matches!(p.mode,picker::Mode::OpenTabs(false))) else{return false};
        p.input.update(cx,|field,cx|{
            field.set_value(query.clone(),w,cx);
            field.focus(w,cx);
        });
        self.filter_picker(query,0,cx);
        true
    }

    pub(super) fn group_tab_picker(&mut self,target:PaneTarget,w:&mut Window,cx:&mut Context<Self>){
        let group=match target {
            PaneTarget::Active=>&self.main_links[0].group,
            PaneTarget::Secondary=>&self.main_links[1].group,
            PaneTarget::Branch(_)=>{
                let Some(p)=target.pane(self) else{return};
                &p.branch_links.group
            }
        };
        if let Some(pos)=self.graph_groups().iter().position(|g|Arc::ptr_eq(g,group)){
            self.scoped_tabs(format!("group:{} ",pos+1),w,cx);
        }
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
