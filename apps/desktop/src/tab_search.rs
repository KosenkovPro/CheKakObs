//! Search open views without opening another copy of a document.
use super::*;
mod marks;
mod mcp;
mod menu;
mod neighbors;
use grid::Pick;
pub(super) use mcp::Views;
pub(crate) use neighbors::Side;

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
    media_kind: Option<vault::LocalMedia>,
    group_number: Option<usize>,
    // Includes return headers of detached pages, unlike picker scope.
    strip_group: Option<usize>,
    strip_position: Option<usize>,
    window_number: Option<usize>,
    conflict: bool,
    return_header: bool,
    place: Place,
    pick: Pick,
    group: Option<std::sync::Weak<()>>,
    slot: Option<SlotIdentity>,
    editor: Option<EntityId>,
    web: Option<std::rc::Weak<()>>,
}

mod highlight;
mod query;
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
            media_kind: None,
            group_number: None,
            strip_group: None,
            strip_position: None,
            window_number: None,
            conflict: false,
            return_header: false,
            place,
            pick,
            group: None,
            slot: None,
            editor: None,
            web: None,
        }
    }
    pub(crate) fn picker_location(&self) -> (Option<usize>, Option<usize>) {
        (self.window_number, self.group_number)
    }

    // Search highlights can expand a file name or folder to its full path.
    // Compare the underlying target and state, retaining caption checks for
    // blank tabs, web pages and graphs that do not have a document path.
    fn matches_picker_row(&self, hit: &Self) -> bool {
        self.same(hit)
            && self.document_type() == hit.document_type()
            && self.linked_path == hit.linked_path
            && self.video_path == hit.video_path
            && self.media_kind == hit.media_kind
            && self.picker_location() == hit.picker_location()
            && self.pinned == hit.pinned
            && self.conflict == hit.conflict
            && (!matches!(self.pick, Pick::Blank(_) | Pick::Current)
                || self.linked_path.is_some()
                || self.video_path.is_some()
                || self.title == hit.title && self.details == hit.details)
    }

    pub(super) fn changed_since(&self, b: &Self) -> bool {
        !self.same(b)
            || self.title != b.title
            || self.details != b.details
            || self.pinned != b.pinned
            || self.video_path != b.video_path
            || self.media_kind != b.media_kind
            || self.group_number != b.group_number
            || self.strip_group != b.strip_group
            || self.strip_position != b.strip_position
            || self.window_number != b.window_number
            || self.document_type() != b.document_type()
            || self.linked_path != b.linked_path
            || self.conflict != b.conflict
            || self.return_header != b.return_header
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
                    let mut h = Hit::new(
                        place,
                        pick.clone(),
                        lang.text("Новая вкладка", "New tab"),
                        section,
                    );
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
                    h.return_header = matches!(place, Place::Main(_)) && t.popout.is_some();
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
                let mut h = Hit::new(place, pick.clone(), path, section);
                h.pinned = row.map(|r| r.file_pins.contains(path));
                h.return_header = matches!(place, Place::Main(_))
                    && (self.files_out.for_group(path, None).is_some()
                        || row.is_some_and(|r| {
                            self.files_out
                                .for_group(path, Some(&Arc::downgrade(&r.group)))
                                .is_some()
                        }));
                h
            }
            _ => unreachable!(),
        };
        if hit.pinned == Some(true) {
            hit.details
                .push_str(lang.text(" · Закреплено", " · Pinned"));
        }
        if hit.conflict && hit.linked_path.is_some() {
            hit.details
                .push_str(lang.text(" · Конфликт", " · Conflict"));
        }
        hit.group = row.map(|r| Arc::downgrade(&r.group));
        hit
    }

    // Keep the existing editor window ordinals. Single-view windows follow
    // them in stable ID order, independent of file hash maps and tab filters.
    pub(super) fn tab_window_numbers(&self) -> std::collections::HashMap<WindowId, usize> {
        let mut numbers = self
            .popouts
            .iter()
            .enumerate()
            .map(|(i, h)| (h.window_id(), i + 1))
            .collect::<std::collections::HashMap<_, _>>();
        let mut separate = self
            .web
            .items
            .iter()
            .filter_map(|p| p.host)
            .chain(
                self.media_out
                    .values()
                    .filter(|s| s.id.get().is_some())
                    .filter_map(|s| s.window),
            )
            .chain(self.files_out.values().map(|f| f.window))
            .map(|h| h.window_id())
            .collect::<Vec<_>>();
        separate.sort_by_key(WindowId::as_u64);
        for id in separate {
            let n = numbers.len() + 1;
            numbers.entry(id).or_insert(n);
        }
        numbers
    }

    pub(crate) fn group_titles(&self, count: usize) -> Vec<Option<String>> {
        let mut titles = vec![None; count];
        for hit in self.open_tab_hits() {
            if let Some(i) = hit.group_number.and_then(|n| n.checked_sub(1))
                && let Some(title) = titles.get_mut(i)
                && title.is_none()
                && hit.selected_in_group(self) == Some(true)
            {
                *title = Some(
                    hit.title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(96)
                        .collect(),
                );
            }
        }
        titles
    }

    fn open_tab_hits(&self) -> Vec<Hit> {
        let lang = self.appearance.language;
        let editors = self.tabs.iter().map(|t| (t.n.path.as_str(), t)).collect();
        let mut hits = Vec::new();
        let side = self.split.as_ref().is_some_and(|p| p.state.second_active) as usize;
        let order = if self.split.is_some() {
            self.grid.group_order()
        } else {
            vec![0]
        };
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
                    n,
                    pos,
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
                    n,
                    pos,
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
            let mut h = Hit::new(
                Place::Graph,
                Pick::Current,
                lang.text("Граф", "Graph"),
                lang.text("Главное окно", "Main window"),
            );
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
            h.details = format!(
                "{} {graph_group} · {}",
                lang.text("Группа", "Group"),
                h.details
            );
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
            hit.media_kind = p.media_kind();
            hit.icon = if hit.media_kind.is_some() {
                Icon::File
            } else {
                Icon::Globe
            };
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
            hit.details = format!(
                "{} {} · {section} · {}",
                match hit.media_kind {
                    Some(vault::LocalMedia::Picture) => lang.text("Изображение", "Image"),
                    Some(vault::LocalMedia::Audio) => lang.text("Аудио", "Audio"),
                    Some(vault::LocalMedia::Video) => lang.text("Видео", "Video"),
                    _ if p.video.is_some() => lang.text("Медиафайл", "Media"),
                    _ => lang.text("Веб", "Web"),
                },
                i + 1,
                p.destination()
            );
            let owner = self.page_owner(i);
            hit.group = Some(Arc::downgrade(owner));
            let group = page_groups
                .iter()
                .position(|g| Arc::ptr_eq(g, owner))
                .map_or_else(|| number(side), |pos| pos + 1);
            if p.host.is_none() {
                hit.group_number = Some(group);
                hit.details = format!("{} {group} · {}", lang.text("Группа", "Group"), hit.details);
            }
            hit.video_path = p.video.clone();
            hit.web = self.web.key(i);
            hit.pinned = Some(p.pinned);
            groups.push((group, page_slots[i], hit));
        }
        // Keep document order stable and place parked pages before trailing graphs.
        groups.sort_by_key(|(n, pos, _)| (*n, *pos));
        let mut positions = vec![0; order.len()];
        for (number, _, mut hit) in groups {
            positions[number - 1] += 1;
            hit.strip_group = Some(number);
            hit.strip_position = Some(positions[number - 1]);
            if matches!(hit.place, Place::Detached(_)) {
                detached_pages.push(hit);
            } else {
                hit.group_number = Some(number);
                hits.push(hit);
            }
        }
        // Keep the switcher's original detached-window order.
        detached_pages.sort_by_cached_key(|hit| hit.page_index(self));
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
                let mut hit = self.tab_hit(Place::Window(h), &editors, row, pick, &section);
                hit.strip_position = Some(visual + 1);
                hits.push(hit);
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
        for (path, link) in self.files_out.iter() {
            let mut hit = Hit::new(
                Place::Detached(link.window),
                Pick::File(path.clone()),
                path,
                lang.text("Окно файла", "File window"),
            );
            hit.editor = Some(link.view.entity_id());
            let owner = self.link_row(path, link);
            hit.group = Some(Arc::downgrade(&owner.group));
            hit.pinned = Some(owner.file_pins.contains(path));
            if hit.pinned == Some(true) {
                hit.details
                    .push_str(lang.text(" · Закреплено", " · Pinned"));
            }
            hits.push(hit);
        }
        let numbers = self.tab_window_numbers();
        for hit in &mut hits {
            if let Place::Window(w) | Place::Detached(w) = hit.place
                && let Some(&n) = numbers.get(&w.window_id())
            {
                hit.window_number = Some(n);
                if matches!(hit.place, Place::Detached(_)) {
                    hit.details = format!("{} {n} · {}", lang.text("Окно", "Window"), hit.details);
                }
            }
        }
        #[cfg(test)]
        if self.enabled(&Cmd::FindTabs) {
            let mut expected = std::collections::HashMap::new();
            for path in hits.iter().filter_map(Hit::document_path) {
                *expected.entry(path).or_insert(0usize) += 1;
            }
            assert_eq!(
                self.quick_tab_counts(),
                expected,
                "quick switcher and open tabs disagree"
            );
        }
        hits
    }

    pub(super) fn open_tab_rows(
        &self,
        query: &str,
        recent: bool,
        types: &mut std::collections::BTreeSet<&'static str>,
    ) -> Vec<(String, Cmd)> {
        let query = TabQuery::parse(query).normalized();
        let mut hits = self
            .open_tab_hits()
            .into_iter()
            .filter_map(|mut hit| {
                types.insert(hit.document_type());
                let mut label = format!("{} · {}", hit.title, hit.details);
                let (score, source) = hit.score(&query, &label)?;
                if !query.text().is_empty() {
                    hit.mark_match(source, &label, query.text());
                    label = format!("{} · {}", hit.title, hit.details);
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
        let menu = if desk.read(cx).v.document_kind_at(path).is_some() {
            Self::reference_items(menu.separator(), &desk, &hit, None, w, cx)
        } else {
            menu
        };
        let menu = if matches!(
            hit.place,
            Place::Main(PaneTarget::Active | PaneTarget::Secondary)
        ) && desk.read(cx).supports_group_window(path)
            && !desk.read(cx).file_openings.pending(path, Some(group))
        {
            let lang = desk.read(cx).appearance.language;
            let label = if desk
                .read(cx)
                .files_out
                .for_group(path, Some(group))
                .is_some()
            {
                lang.text("Перейти в отдельное окно", "Focus separate window")
            } else {
                lang.text("Открыть в новом окне", "Open in new window")
            };
            let owner = owner.clone();
            let origin = group.clone();
            let key = path.to_owned();
            menu.item(
                gpui_component::menu::PopupMenuItem::new(label).on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |d, cx| {
                        if d.review.is_none() && d.move_progress.is_none() && d.sync(w, cx) {
                            d.detach_from_strip(key.clone(), origin.clone(), None, w, cx);
                        }
                    });
                }),
            )
        } else {
            menu
        };
        if desk.read(cx).files_out.contains_key(path) {
            return menu;
        }
        let menu = Views::move_menu(menu, &desk, &hit, w, cx);
        Self::close_tab_item(menu, desk, hit, cx)
    }

    pub(crate) fn other_group_menu(&self, source: &Arc<()>) -> Vec<(String, usize, Arc<()>)> {
        let lang = self.appearance.language;
        self.graph_groups()
            .into_iter()
            .enumerate()
            .filter(|(_, group)| !Arc::ptr_eq(group, source))
            .map(|(index, group)| {
                let title = format!(
                    "{} {}",
                    lang.text("Переместить в группу", "Move to group"),
                    index + 1
                );
                (title, index + 1, group)
            })
            .collect()
    }

    fn page_menu_actions(&self, i: usize) -> Option<(String, Vec<(&'static str, &'static str)>)> {
        let lang = self.appearance.language;
        let page = self.web.items.get(i)?;
        let enable = !page.remembered();
        let label = if enable {
            lang.text(
                "Сохранить адрес вкладки в рабочем пространстве",
                "Save tab destination in workspace",
            )
        } else {
            lang.text("Не сохранять адрес вкладки", "Stop saving tab destination")
        };
        let (info, token) = self.page_session_info(i)?;
        let mut actions = vec![(label, if enable { "remember" } else { "forget" })];
        if info["windowOnLoad"] == true {
            actions.push((
                lang.text("Загрузить в отдельном окне", "Load in separate window"),
                "load",
            ));
            actions.push((
                lang.text("Загрузить в этой вкладке", "Load in this tab"),
                "loadHere",
            ));
        } else if page.suspended {
            actions.push((
                if page.video.is_some() {
                    lang.text("Загрузить вложение", "Load attachment")
                } else {
                    lang.text("Загрузить страницу", "Load page")
                },
                "load",
            ));
        }
        if info["canPreview"] == true {
            actions.push((
                lang.text("Предпросмотр вложения", "Preview attachment"),
                "preview",
            ));
        }
        match info["mediaAction"].as_str() {
            Some("expandImage") => actions.push((
                lang.text("Увеличить изображение", "Expand image"),
                "expandImage",
            )),
            Some("playAudio") => {
                actions.push((lang.text("Воспроизвести аудио", "Play audio"), "playAudio"))
            }
            Some("stopAudio") => {
                actions.push((lang.text("Остановить аудио", "Stop audio"), "stopAudio"))
            }
            _ => {}
        }
        if info["canOpenMediaWindow"] == true {
            actions.push((
                lang.text("Открыть в отдельном окне", "Open in new window"),
                "openMediaWindow",
            ));
        }
        if info["canDuplicate"] == true {
            actions.push((
                lang.text(
                    "Дублировать вкладку без загрузки",
                    "Duplicate tab without loading",
                ),
                "duplicate",
            ));
        }
        if info["canSplit"] == true {
            actions.push((
                lang.text(
                    "Разделить вправо без загрузки",
                    "Split right without loading",
                ),
                "splitRight",
            ));
            actions.push((
                lang.text("Разделить вниз без загрузки", "Split down without loading"),
                "splitDown",
            ));
        }
        Some((token, actions))
    }

    pub(super) fn page_pin_menu(
        menu: gpui_component::menu::PopupMenu,
        owner: &WeakEntity<Desk>,
        key: &std::rc::Weak<()>,
        w: &mut Window,
        cx: &mut Context<gpui_component::menu::PopupMenu>,
    ) -> gpui_component::menu::PopupMenu {
        let Some(desk) = owner.upgrade() else {
            return menu;
        };
        let Some(hit) = desk
            .read(cx)
            .open_tab_hits()
            .into_iter()
            .find(|h| h.web.as_ref().is_some_and(|k| k.ptr_eq(key)))
        else {
            return menu;
        };
        let mut menu = Self::pin_menu_item(menu, desk.clone(), hit.clone(), cx);
        if hit.video_path.is_some() {
            menu = Self::reference_items(menu.separator(), &desk, &hit, None, w, cx);
        }
        let s = desk.read(cx);
        let Some(i) = s.web.locate(key) else {
            return menu;
        };
        let source = s.page_owner(i);
        let Some((token, actions)) = s.page_menu_actions(i) else {
            return menu;
        };
        for (title, operation) in actions {
            let page_key = key.clone();
            let token = token.clone();
            let desk_owner = owner.clone();
            menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                let _ = desk_owner.update(cx, |s, cx| {
                    let Some(i) = s.web.locate(&page_key) else {
                        return;
                    };
                    if let Err(message) = s.page_session_action(i, &token, operation, w, cx) {
                        s.status = message.into();
                        cx.notify();
                    }
                });
            }));
        }
        if let Some((title, operation)) = s.page_window_menu(i) {
            let page_key = key.clone();
            let desk_owner = owner.clone();
            let host = s.web.items[i].host;
            let from = Arc::downgrade(source);
            menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                let _ = desk_owner.update(cx, |s, cx| {
                    let Some(page) = s.web.locate(&page_key) else {
                        return;
                    };
                    if !from.ptr_eq(&Arc::downgrade(s.page_owner(page)))
                        || host != s.web.items[page].host
                        || s.page_window_menu(page).map(|(_, op)| op) != Some(operation)
                        || Views::guard_move(s, cx).is_err()
                    {
                        return;
                    }
                    if let Err(message) = s.move_page_window(page, operation, w, cx) {
                        s.status = message.into();
                        cx.notify();
                    }
                });
            }));
        }
        for (title, _, group) in s.other_group_menu(source) {
            let owner = owner.clone();
            let from = Arc::downgrade(source);
            let key = key.clone();
            menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                let _ = owner.update(cx, |s, cx| {
                    let Some(page) = s.web.locate(&key) else {
                        return;
                    };
                    if !from.ptr_eq(&Arc::downgrade(s.page_owner(page)))
                        || Views::guard_move(s, cx).is_err()
                    {
                        return;
                    }
                    if let Err(message) = s.place_page(page, &group, w, cx) {
                        s.status = message.into();
                        cx.notify();
                    }
                });
            }));
        }
        Self::neighbor_items(menu, &desk, &hit, cx)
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
                .any(|h| h.matches_picker_row(hit))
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
            (Pick::File(path), _) => {
                let Some(group) = hit.group.as_ref().and_then(|g| g.upgrade()) else {
                    return false;
                };
                return self.set_file_pin(&group, path, enabled, cx);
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
        self.open_tab_hits()
            .iter()
            .any(|current| current.matches_picker_row(hit))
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
                if let Some(id) = hit.editor
                    && !self.graph_active(id)
                    && let Some(g) = self.graph_by_id(id)
                {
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
// Opaque identity for the native package panel. Never expose a web URL
// or retain a strong reference to an editor, group or browser page.
pub(super) struct MainVisit(Visit);

impl PartialEq for MainVisit {
    fn eq(&self, other: &Self) -> bool {
        self.0.same(&other.0)
    }
}

impl Desk {
    pub(super) fn remember_main_tab(&self) {
        if let Some(MainVisit(visit)) = self.main_visit(true) {
            self.tab_visits.push(visit);
        }
    }

    pub(super) fn main_visit(&self, skip_current_file: bool) -> Option<MainVisit> {
        let row = &self.main_links[0];
        let visit = if let Some(graph) = &self.graph {
            Visit::Graph(graph.query.entity_id())
        } else if let Some(i) = self.web.active {
            Visit::Web(self.web.key(i)?)
        } else if let Some(i) = self.empty_index() {
            Visit::Blank(SlotIdentity::at(row, i), i)
        } else if self.special_view() {
            let path = self
                .pdf
                .active
                .as_ref()
                .map(|t| &t.path)
                .or_else(|| self.board.as_ref().map(|t| &t.path))
                .or_else(|| self.base.as_ref().map(|t| &t.path))?;
            let group = Arc::downgrade(&row.group);
            if skip_current_file
                && matches!(self.tab_visits.0.borrow().front(), Some(Visit::File(g,p)) if g.ptr_eq(&group) && p==path)
            {
                return None;
            }
            Visit::File(group, path.clone())
        } else {
            let t = self.tabs.get(self.active)?;
            Visit::Note(Arc::downgrade(&row.group), t.e.entity_id())
        };
        Some(MainVisit(visit))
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
            .unwrap_or_else(|| {
                self.appearance
                    .language
                    .text("Открытые вкладки", "Open tabs")
                    .into()
            });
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

    // The quick switcher needs multiplicities, not sorted and localized tab hits.
    // Borrow live paths for one render so that a rename or transfer needs no cache invalidation.
    pub(crate) fn quick_tab_counts(&self) -> std::collections::HashMap<&str, usize> {
        use std::collections::{HashMap, HashSet};
        fn links<'a>(
            d: &'a Desk,
            row: &'a tabs::WindowRow,
            blanks: usize,
            counts: &mut HashMap<&'a str, usize>,
        ) {
            for (_, link) in row.links.range(..blanks) {
                *counts.entry(link.path(d)).or_default() += 1;
            }
        }
        let mut counts = HashMap::new();
        if !self.enabled(&Cmd::FindTabs) {
            return counts;
        }
        if let Some(peer) = &self.split {
            let open: HashSet<_> = self.tabs.iter().map(|t| t.n.path.as_str()).collect();
            for path in peer
                .state
                .current
                .iter()
                .chain(peer.state.other.iter().map(|v| &v.path))
            {
                if open.contains(path.as_str()) {
                    *counts.entry(path.as_str()).or_default() += 1;
                }
            }
            links(
                self,
                &self.main_links[1],
                peer.state.empty_tabs.len(),
                &mut counts,
            );
        } else {
            for t in &self.tabs {
                *counts.entry(t.n.path.as_str()).or_default() += 1;
            }
        }
        links(
            self,
            &self.main_links[0],
            self.empty_tabs.len(),
            &mut counts,
        );
        let files = self.file_items();
        if !files.is_empty() {
            let assigned: HashSet<_> = self
                .split
                .iter()
                .flat_map(|p| &p.state.file_slots)
                .map(|(path, _)| path.as_str())
                .collect();
            let stored: HashSet<_> = self
                .file_slots
                .iter()
                .map(|(path, _)| path.as_str())
                .collect();
            for (path, _) in files {
                let other = assigned.contains(path);
                let main = self.file_in_strip(path, false, other, stored.contains(path));
                if main || other {
                    *counts.entry(path).or_default() += usize::from(main) + usize::from(other);
                }
            }
        }
        for (_, pane) in &self.grid.branches {
            for doc in &pane.state.other {
                *counts.entry(doc.path.as_str()).or_default() += 1;
            }
            for (path, _) in &pane.state.file_slots {
                *counts.entry(path.as_str()).or_default() += 1;
            }
            links(
                self,
                &pane.branch_links,
                pane.state.empty_tabs.len(),
                &mut counts,
            );
        }
        let windows: HashSet<_> = self.popouts.iter().map(|w| w.window_id()).collect();
        if !windows.is_empty() {
            for tab in &self.tabs {
                if tab.popout.is_some_and(|w| windows.contains(&w.window_id())) {
                    *counts.entry(tab.n.path.as_str()).or_default() += 1;
                }
            }
        }
        for id in windows {
            if let Some(row) = self.window_rows.get(&id) {
                links(
                    self,
                    row,
                    self.window_blanks.get(&id).map_or(0, Vec::len),
                    &mut counts,
                );
            }
        }
        for path in self
            .web
            .items
            .iter()
            .filter_map(|p| p.video.as_deref())
            .chain(self.files_out.keys().map(String::as_str))
            .chain(
                self.media_out
                    .iter()
                    .filter(|(_, s)| s.window.is_some() && s.id.get().is_some())
                    .map(|(path, _)| path.as_str()),
            )
        {
            *counts.entry(path).or_default() += 1;
        }
        counts
    }

    pub(crate) fn quick_views(
        &mut self,
        path: &str,
        from_picker: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        let error = || {
            lang.text(
                "Вкладки изменились. Обновите поиск",
                "Tabs changed. Refresh search",
            )
            .to_owned()
        };
        let query = TabQuery::exact_file(path).ok_or_else(error)?;
        if self.jump_busy(cx)
            || self.mcp_dialog_except_picker()
            || (!from_picker && self.web_obscured())
            || !self.quick_tab_counts().contains_key(path)
        {
            return Err(error());
        }
        if from_picker {
            if !self.picker.as_ref().is_some_and(|p| {
                matches!(p.mode, picker::Mode::Quick) && !p.input.read(cx).is_composing()
            }) {
                return Err(error());
            }
            self.dismiss_picker(w, cx);
        }
        if self.scoped_tabs(query, w, cx) {
            Ok(())
        } else {
            Err(error())
        }
    }

    pub(crate) fn scoped_tabs(
        &mut self,
        query: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.picker.is_some()
            || self.web_obscured()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !self.enabled(&Cmd::FindTabs)
        {
            return false;
        }
        self.start_picker(picker::Mode::OpenTabs(false), w, cx);
        let Some(p) = self
            .picker
            .as_mut()
            .filter(|p| matches!(p.mode, picker::Mode::OpenTabs(false)))
        else {
            return false;
        };
        p.input.update(cx, |field, cx| {
            field.set_value(query.clone(), w, cx);
            field.focus(w, cx);
        });
        self.filter_picker(query, 0, cx);
        true
    }

    pub(super) fn group_tab_picker(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = match target {
            PaneTarget::Active => &self.main_links[0].group,
            PaneTarget::Secondary => &self.main_links[1].group,
            PaneTarget::Branch(_) => {
                let Some(p) = target.pane(self) else { return };
                &p.branch_links.group
            }
        };
        if let Some(pos) = self
            .graph_groups()
            .iter()
            .position(|g| Arc::ptr_eq(g, group))
        {
            self.scoped_tabs(format!("group:{} ", pos + 1), w, cx);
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
