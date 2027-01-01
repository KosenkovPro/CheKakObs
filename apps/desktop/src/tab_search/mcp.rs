//! Session-local IDs preserve the same group, slot and editor checks as the tab switcher.
use super::*;
use chekakobs_mcp::Reply;
mod movement_menu;
mod strip;
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct Views {
    revision: u64,
    hits: Vec<Hit>,
    groups: Vec<MainGroup>,
}

// Even a group without any searchable tabs is a valid docking target.
// Track the actual strip identity as well as its current visual number.
struct MainGroup {
    role: usize,
    identity: std::sync::Weak<()>,
    active: bool,
    visible: bool,
    count: usize,
}

impl MainGroup {
    fn capture(desk: &Desk) -> Vec<Self> {
        let active = usize::from(desk.split.as_ref().is_some_and(|p| p.state.second_active));
        let roles = if desk.split.is_some() {
            desk.grid.group_order()
        } else {
            vec![0]
        };
        roles
            .into_iter()
            .map(|role| {
                let links = if role < 2 {
                    &desk.main_links[role ^ active]
                } else {
                    &desk.grid.branches[role - 2].1.branch_links
                };
                Self {
                    role,
                    identity: std::sync::Arc::downgrade(&links.group),
                    active: role == active,
                    visible: !desk.group_zoomed() || role == active,
                    count: 0,
                }
            })
            .collect()
    }
}

const STALE: &str = "View list changed. Read desktop_views again from offset zero.";

impl Views {
    fn refresh(&mut self, desk: &Desk) {
        let next = desk.open_tab_hits();
        let mut groups = MainGroup::capture(desk);
        if self.revision == 0
            || self.groups.len() != groups.len()
            || self.groups.iter().zip(&groups).any(|(a, b)| {
                a.role != b.role
                    || a.visible != b.visible
                    || a.active != b.active
                    || !a.identity.ptr_eq(&b.identity)
            })
            || self.hits.len() != next.len()
            || self.hits.iter().zip(&next).any(|(a, b)| {
                a.changed_since(b)
            })
        {
            for hit in &next {
                if let Some(role) = hit.main_group(desk)
                    && let Some(group) = groups.iter_mut().find(|g| g.role == role)
                {
                    group.count += 1;
                }
            }
            self.revision += 1;
            self.groups = groups;
            self.hits = next;
        }
    }

    pub(crate) fn picker_revision(&mut self, desk: &Desk) -> u64 {
        self.refresh(desk);
        self.revision
    }

    // Use the unfiltered desktop_views index, never the picker's rank.
    // Highlighted captions may include a path extension not present in the strip.
    pub(crate) fn picker_view_id(&self, hit: &Hit) -> Option<String> {
        let i = self.hits.iter().position(|h| h.matches_picker_row(hit))?;
        Some(format!("{}-{i}", self.revision))
    }

    pub(crate) fn graph_targets<'a>(
        &'a mut self,
        desk: &'a Desk,
    ) -> impl Fn(Option<AnyWindowHandle>) -> Option<Value> + 'a {
        self.refresh(desk);
        move |source| {
            let tab = desk.graph_editor_note(source)?;
            let editor = tab.e.entity_id();
            let linked = match source {
                Some(h) => desk
                    .window_blanks
                    .get(&h.window_id())
                    .is_some_and(|b| b.contains(&true)),
                None => desk.empty_index().is_some(),
            };
            let view = self
                .hits
                .iter()
                .position(|hit| {
                    if linked {
                        hit.selected_link(desk)
                            .is_some_and(|(h, _, id)| h == source && id == editor)
                    } else if let Some(h) = source {
                        hit.popout_editor() == Some((h, editor))
                    } else {
                        hit.main_editor(editor)
                    }
                })
                .map(|i| format!("{}-{i}", self.revision));
            let window =
                source.map_or_else(|| "main".to_owned(), |h| format!("{:?}", h.window_id()));
            Some(
                json!({"path":tab.n.path,"detached":source.is_some(),"window":window,"view":view,"linked":linked}),
            )
        }
    }

    pub(crate) fn page(
        &mut self,
        desk: &Desk,
        args: &Value,
        offset: usize,
        limit: usize,
        w: &Window,
        cx: &mut App,
    ) -> Reply {
        self.refresh(desk);
        if (offset > 0 || args.get("snapshot").is_some()) && args["snapshot"] != self.revision {
            return Err(STALE);
        }
        let query = args["query"].as_str().unwrap_or("");
        let original = TabQuery::parse(query);
        let filter = original.clone().normalized();
        // Count slots before filtering so a search or page boundary cannot
        // change where a main-window view appears in its strip.
        let mut page_counts = vec![0usize; self.groups.len()];
        let page_positions = (0..desk.web.items.len())
            .map(|i| {
                let owner = Arc::downgrade(desk.page_owner(i));
                let group = self.groups.iter().position(|g| g.identity.ptr_eq(&owner))?;
                page_counts[group] += 1;
                Some((group + 1, page_counts[group]))
            })
            .collect::<Vec<_>>();
        let main_groups = self.groups.iter().enumerate().map(|(i,g)| {
            json!({"group":i+1, "active":g.active, "visible":g.visible, "count":g.count,"pageCount":page_counts[i]})
        }).collect::<Vec<_>>();
        let mut counts = vec![0usize; self.groups.len()];
        let mut windows = std::collections::HashMap::new();
        let matches = self
            .hits
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let group = h
                    .main_group(desk)
                    .and_then(|id| self.groups.iter().position(|g| g.role == id));
                let position = if let Place::Window(h) = h.place {
                    let count = windows.entry(h.window_id()).or_insert(0usize);
                    *count += 1;
                    Some(*count)
                } else {
                    group.map(|n| {
                        counts[n] += 1;
                        counts[n]
                    })
                };
                (i, h, group.map(|n| n + 1), position)
            })
            .filter(|(_, h, _, _)| {
                query.is_empty()
                    || h.score(&filter, &format!("{} · {}", h.title, h.details))
                        .is_some()
            })
            .collect::<Vec<_>>();
        let total = matches.len();
        if offset > total {
            return Err(STALE);
        }
        let captions = desk.tab_captions();
        let screens = crate::placement::screens(None, cx);
        let mut states = serde_json::Map::new();
        states.insert(
            "main".into(),
            crate::placement::window_state(w, &screens, cx),
        );
        let views = matches.into_iter().skip(offset).take(limit).map(|(i,h,group,position)| {
            let graph = (h.place == Place::Graph).then(|| h.editor.and_then(|id| desk.graph_by_id(id))).flatten();
            let page_index = h.page_index(desk);
            let page_slot = page_index.and_then(|i| page_positions[i]);
            let video=page_index.and_then(|i|desk.web.items[i].video.as_deref());
            let (kind,path) = match &h.pick {
                Pick::Note(path) => ("note",Some(path.as_str())),
                Pick::File(path) => ("file",Some(path.as_str())),
                Pick::Blank(_) if h.editor.is_some() => ("linked",h.linked_path.as_deref()),
                Pick::Blank(_) => ("blank",None),
                _ if h.place==Place::Graph => ("graph",None),
                _ => (match page_index.and_then(|i|desk.web.items[i].media_kind()) {
                    Some(vault::LocalMedia::Picture) => "image",
                    Some(vault::LocalMedia::Audio) => "audio",
                    _ => "web",
                },video),
            };
            let window = match h.place {
                Place::Window(handle) | Place::Detached(handle) => {
                    let key = format!("{:?}", handle.window_id());
                    states.entry(key.clone()).or_insert_with(|| {
                        handle.update(cx, |_, win, cx| {
                            crate::placement::window_state(win, &screens, cx)
                        }).unwrap_or(Value::Null)
                    });
                    key
                }
                _ => "main".to_owned(),
            };
            let selected_start = if matches!(h.pick, Pick::Blank(_)) && h.editor.is_none() {
                Some(h.selected_main_blank(desk) || h.selected_window_blank(desk).is_some())
            } else { None };
            let selected_note = match (h.place,&h.pick) {
                (_,Pick::Blank(_)) if h.editor.is_some() => Some(h.selected_link(desk).is_some()),
                (Place::Main(PaneTarget::Active),Pick::Note(_)) => Some(!desk.special_view()
                    && desk.empty_index().is_none() && desk.graph.is_none() && desk.tabs.get(desk.active).is_some_and(|t|Some(t.e.entity_id())==h.editor)),
                (Place::Main(_),Pick::Note(_)) => Some(false),
                (Place::Window(w),Pick::Note(_)) => Some(!desk.window_blanks.get(&w.window_id()).is_some_and(|b|b.iter().any(|v|*v))
                    && desk.window_tab(w).is_some_and(|t|Some(t.e.entity_id())==h.editor)),
                _ => None,
            };
            let selected = h.selected_in_group(desk);
            let shown = match h.place {
                Place::Graph => h.editor.map(|id| desk.graph_shown(id)),
                Place::Web => page_index.map(|i| desk.displayed_pages().any(|page| page == i)),
                Place::Main(target) if target != PaneTarget::Active && desk.group_zoomed() => Some(false),
                _ => selected,
            };
            let dock_groups = match (&h.pick, h.place) {
                (Pick::File(path), Place::Detached(window))
                    if desk.files_out.window(path,window).is_some() => {
                    let origin = h.group.as_ref().and_then(|owner|self.groups.iter().position(|g|g.identity.ptr_eq(owner))).map(|n|n+1);
                    let available = self.groups.iter().enumerate()
                        .filter(|(_,g)|desk.file_dock_available(path,window,g.role))
                        .map(|(i,_)|i+1).collect::<Vec<_>>();
                    Some(json!({"origin":origin, "available":available}))
                }
                _ => None,
            };
            let placement = |path: &str, enabled: bool| {
                let parked = matches!(h.place, Place::Main(_)) && desk.files_out.for_group(path,h.group.as_ref()).is_some();
                let pending = desk.file_openings.pending(path,h.group.as_ref());
                let addressable = enabled && !parked && !pending
                    && (matches!(h.place, Place::Detached(_))
                        || (h.place == Place::Main(PaneTarget::Active) && selected == Some(true)));
                (parked, addressable, matches!(h.place,Place::Main(_)) && !parked && !pending && enabled)
            };
            let canvas = path.filter(|path| kind == "file" && desk.v.is_board(path)).map(|path| {
                let (parked, addressable, can_detach) = placement(path, desk.workspace.canvas);
                json!({"parked":parked,"addressable":addressable,"canDetach":can_detach})
            });
            let base = path.filter(|path| kind == "file" && desk.v.is_base(path)).map(|path| {
                let (parked, addressable, can_detach) = placement(path, desk.workspace.bases);
                let current = h.base_position(desk, path, cx);
                json!({"parked":parked,"addressable":addressable,"canDetach":can_detach && desk.pending_base_path()!=Some(path),
                    "viewIndex":current.as_ref().map(|(i,_)|i),"viewName":current.and_then(|(_,name)|name)})
            });
            let mut pdf = h.pdf_summary(desk,cx);
            if let (Some(path), Some(summary)) = (path, &mut pdf) {
                let (parked, addressable, can_detach) = placement(path, true);
                summary["parked"] = json!(parked);
                summary["addressable"] = json!(addressable);
                summary["canDetach"] = json!(can_detach);
            }
            let audio_window = match (&h.pick, h.place) {
                (Pick::File(path), Place::Detached(_)) => desk.audio_window_info(path),
                _ => None,
            };
            let tab_label = match (kind,path) {
                ("note" | "linked", Some(path)) => Some(captions.title(path)),
                ("file", Some(path)) => Some(captions.stem(path)),
                _ => None,
            };
            let owner = h.editor.filter(|_| matches!(kind, "note" | "linked"));
            let source_closed = owner.map(|id| desk.linked_sources.contains_key(&id));
            json!({"saveOwner":owner.map(|id|format!("{id:?}")),"sourceClosed":source_closed,"tabLabel":tab_label,"dockGroups":dock_groups,"canvas":canvas,"base":base,"pdf":pdf,"audioWindow":audio_window,"graphTab":graph.map(|g|g.tab_key()),"graphGroup":graph.map(|g|desk.graph_position(g)),"graphPosition":graph.and_then(|g|desk.graph_header_index(g)).map(|n| n+1),"pinned":h.pinned,"conflict":h.conflict,"selectedNote":selected_note,"selectedStart":selected_start,"view":format!("{}-{}",self.revision,i),"kind":kind,"documentType":h.document_type(),"copyFormats":h.copy_formats(desk),"folderQuery":original.in_folder_of(h),"localVideo":h.media_kind == Some(vault::LocalMedia::Video),"path":path,"window":window,"windowNumber":h.window_number,"windowQuery":original.in_window_of(h),
                "stripGroup":h.strip_group,"stripPosition":h.strip_position,
                "group":group,"filterGroup":h.group_number,"selectedInGroup":selected,"visible":shown,"position":position,"remembered":page_index.map(|i|desk.web.items[i].remembered()),"suspended":page_index.map(|i|desk.web.items[i].suspended),"pagePosition":page_index.map(|i| i + 1),"pageGroup":page_slot.map(|v|v.0),"pageGroupPosition":page_slot.map(|v|v.1),"title":h.title.chars().take(512).collect::<String>(),
                "details":h.details.chars().take(512).collect::<String>()})
        }).collect::<Vec<_>>();
        Ok(
            json!({"views":views,"windowStates":states,"mainGroups":main_groups,"windowPending":desk.window_move_pending(),"snapshot":self.revision,"total":total,"nextOffset":(offset+limit<total).then_some(offset+limit)}),
        )
    }

    pub(crate) fn menu_view(&mut self, desk: &Desk) -> Option<String> {
        self.refresh(desk);
        let index = self.hits.iter().position(|hit| match hit.place {
            Place::Web => desk.web.active.is_some() && hit.page_index(desk) == desk.web.active,
            Place::Main(PaneTarget::Active) => hit.selected_in_group(desk) == Some(true),
            _ => false,
        })?;
        Some(format!("{}-{index}", self.revision))
    }

    pub(crate) fn guard_move(desk: &Desk, cx: &App) -> Result<(), &'static str> {
        if desk.graph_tabs().any(|g| g.busy(cx)) {
            return Err("Finish editing the graph before moving tabs");
        }
        Self::guard_tabs(desk, cx)
    }

    pub(crate) fn guard_tabs(desk: &Desk, cx: &App) -> Result<(), &'static str> {
        if desk.window_move_pending() {
            return Err("Wait for desktop_views.windowPending=false and refresh the view IDs");
        }
        if desk.jump_busy(cx)
            || desk.mcp_dialog_open()
            || cx.has_active_drag()
            || desk.resize.is_some()
            || desk
                .split
                .iter()
                .chain(desk.grid.branches.iter().map(|(_, p)| p))
                .any(|p| p.resizing.is_some() || p.mirror.read(cx).is_composing())
            || desk
                .main_links
                .iter()
                .chain(desk.grid.branches.iter().map(|(_, p)| &p.branch_links))
                .chain(desk.window_rows.values())
                .flat_map(|row| row.links.values())
                .any(|link| link.editor().is_some_and(|e| e.read(cx).is_composing()))
        {
            return Err("Finish the current operation before moving tabs");
        }
        Ok(())
    }

    fn destination_group(&self, id: &Value) -> Result<&MainGroup, &'static str> {
        id.as_u64()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|i| self.groups.get(i))
            .ok_or("Unknown destination group")
    }

    pub(crate) fn move_page(
        &mut self,
        desk: &mut Desk,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        Self::guard_move(desk, cx)?;
        let from = self
            .resolve(desk, args)?
            .page_index(desk)
            .ok_or("Select a web or media tab")?;
        if let Some(number) = args.get("group") {
            if args.get("before").is_some() || args.get("after").is_some() {
                return Err("Supply group or an anchor, not both");
            }
            let target = self
                .destination_group(number)?
                .identity
                .upgrade()
                .ok_or(STALE)?;
            let changed = !Arc::ptr_eq(desk.page_owner(from), &target);
            if changed {
                desk.place_page(from, &target, w, cx)?;
            }
            self.refresh(desk);
            return Ok(json!({"changed":changed,"snapshot":self.revision}));
        }
        let (id, after) = match (args.get("before"), args.get("after")) {
            (Some(id), None) => (id, false),
            (None, Some(id)) => (id, true),
            _ => return Err("Specify exactly one of before and after"),
        };
        let anchor = self
            .hit_by_id(id)?
            .page_index(desk)
            .ok_or("Anchor must be a web or media tab")?;
        if from == anchor {
            return Err("Select a different anchor");
        }
        let target = desk.page_owner(anchor).clone();
        let changed_group = !Arc::ptr_eq(desk.page_owner(from), &target);
        let key = desk.web.key(from).ok_or(STALE)?;
        let other = desk.web.key(anchor).ok_or(STALE)?;
        if changed_group {
            desk.place_page(from, &target, w, cx)?;
        }
        let from = desk.web.locate(&key).ok_or(STALE)?;
        let anchor = desk.web.locate(&other).ok_or(STALE)?;
        let to = anchor - usize::from(from < anchor) + usize::from(after);
        desk.web.move_page(from, to);
        cx.notify();
        self.refresh(desk);
        Ok(json!({"changed":changed_group || from != to,"snapshot":self.revision}))
    }

    fn close_hit(&mut self, desk: &Desk, args: &Value) -> Result<Hit, &'static str> {
        let hit = self.resolve(desk, args)?;
        let background_only = args.get("backgroundOnly").map_or(Ok(false), |v| {
            v.as_bool().ok_or("Expected boolean backgroundOnly")
        })?;
        if background_only && hit.selected_in_group(desk) != Some(false) {
            return Err("The tab is selected in its group. Refresh desktop_views");
        }
        Ok(hit)
    }

    pub(crate) fn close_window_target(
        &mut self,
        desk: &Desk,
        args: &Value,
        h: AnyWindowHandle,
    ) -> Result<WindowTab, &'static str> {
        let hit = self.close_hit(desk, args)?;
        if hit.editor_window() != Some(h) {
            return Err(STALE);
        }
        match hit.pick {
            Pick::Note(_) => Ok(WindowTab::Editor(hit.editor.ok_or(STALE)?)),
            Pick::Blank(i) if hit.slot.as_ref() == Some(&SlotIdentity::detached(desk, h, i)) => {
                Ok(WindowTab::Blank(i))
            }
            _ => Err(STALE),
        }
    }

    pub(crate) fn close_result(&mut self, desk: &Desk) -> Reply {
        self.refresh(desk);
        Ok(json!({"closed":true,"snapshot":self.revision}))
    }

    pub(crate) fn close_view(
        &mut self,
        desk: &mut Desk,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let hit = self.close_hit(desk, args)?;
        if let Some(source) = hit.main_group(desk) {
            desk.close_main_view(source, hit.pick, w, cx)?;
        } else {
            Self::guard_tabs(desk, cx)?;
            if desk.move_progress.is_some() || !desk.guard_file_edit(cx) {
                return Err("Finish current operation before closing tabs");
            }
            if let Some(i) = hit.page_index(desk) {
                desk.page_op(i, web::Op::Close, w, cx);
            } else if hit.place == Place::Graph {
                let id = hit.editor.ok_or(STALE)?;
                if desk.graph_by_id(id).is_none_or(|g| g.busy(cx))
                    || !desk.close_graph_tab(id, w, cx)
                {
                    return Err("Graph is busy or closed");
                }
            } else if let (Place::Detached(h), Pick::File(path)) = (hit.place, &hit.pick) {
                if desk
                    .media_out
                    .get(path)
                    .is_some_and(|s| s.window == Some(h) && s.id.get() == hit.editor)
                {
                    desk.finish_media_transfer(path, h, cx);
                } else if !desk
                    .files_out
                    .window(path, h)
                    .is_some_and(|link| Some(link.view.entity_id()) == hit.editor)
                    || !desk.guard_window_fields(cx)
                    || !desk.dock_file_view(path, h, None, w, cx)
                {
                    return Err("File changed or cannot return to main window");
                }
            } else {
                return Err(STALE);
            }
        }
        self.close_result(desk)
    }

    pub(crate) fn move_view(
        &mut self,
        desk: &mut Desk,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        Self::guard_move(desk, cx)?;
        let hit = self.resolve(desk, args)?;
        let source = hit.main_group(desk).ok_or("Select a main editor tab")?;
        let target = self.destination_group(&args["group"])?.role;
        let anchor = match (args.get("before"), args.get("after")) {
            (Some(_), Some(_)) => return Err("Choose only one of before and after"),
            (Some(id), None) => Some((id, false)),
            (None, Some(id)) => Some((id, true)),
            _ => None,
        };
        let boundary = if let Some((id, after)) = anchor {
            let destination = self.hit_by_id(id)?;
            if destination.main_group(desk) != Some(target) {
                return Err("Anchor must belong to the destination group");
            }
            Some((destination.pick, after))
        } else {
            None
        };
        desk.move_main_view(
            (source, target),
            hit.pick,
            boundary,
            args["merge"] == true,
            w,
            cx,
        )?;
        self.refresh(desk);
        Ok(json!({"dispatched":true,"snapshot":self.revision}))
    }

    pub(crate) fn resolve(&mut self, desk: &Desk, args: &Value) -> Result<Hit, &'static str> {
        if self.revision == 0 {
            return Err(STALE);
        }
        self.refresh(desk);
        self.hit_by_id(&args["view"])
    }

    pub(crate) fn document_window(
        &mut self,
        desk: &Desk,
        path: &str,
        id: &Value,
        selector: &str,
    ) -> Result<Option<(AnyWindowHandle, Entity<Desk>)>, &'static str> {
        let expected = match selector {
            "pdfView" => desk.v.local_media(path) == Some(vault::LocalMedia::Pdf),
            "canvasView" => desk.workspace.canvas && desk.v.is_board(path),
            "baseView" => desk.workspace.bases && desk.v.is_base(path),
            _ => false,
        };
        if self.revision == 0 || !expected {
            return Err(STALE);
        }
        self.refresh(desk);
        let hit = self.hit_by_id(id)?;
        if desk.file_openings.pending(path, hit.group.as_ref()) {
            return Err(STALE);
        }
        if !matches!(&hit.pick, Pick::File(p) if p == path) {
            return Err(STALE);
        }
        match hit.place {
            Place::Main(PaneTarget::Active)
                if !desk.active_file_parked(path)
                    && desk.active_file_path().as_deref() == Some(path)
                    && hit.group.as_ref().is_some_and(|group| {
                        group.ptr_eq(&Arc::downgrade(&desk.main_links[0].group))
                    }) =>
            {
                Ok(None)
            }
            Place::Detached(h) => {
                let link = desk
                    .files_out
                    .window(path, h)
                    .filter(|l| Some(l.view.entity_id()) == hit.editor)
                    .ok_or(STALE)?;
                Ok(Some((link.window, link.view.clone())))
            }
            _ => Err("Focus the document view and refresh desktop_views"),
        }
    }

    fn hit_by_id(&self, id: &Value) -> Result<Hit, &'static str> {
        Ok(self.hits[self.hit_index(id)?].clone())
    }

    fn hit_index(&self, id: &Value) -> Result<usize, &'static str> {
        let (version, index) = id.as_str().and_then(|v| v.split_once('-')).ok_or(STALE)?;
        if version.parse::<u64>().ok() != Some(self.revision) {
            return Err(STALE);
        }
        index
            .parse::<usize>()
            .ok()
            .filter(|&i| i < self.hits.len())
            .ok_or(STALE)
    }
}

impl Hit {
    pub(crate) fn page_index(&self, desk: &Desk) -> Option<usize> {
        desk.web.locate(self.web.as_ref()?)
    }

    fn base_position(&self, desk: &Desk, path: &str, cx: &App) -> Option<(usize, Option<String>)> {
        fn live(view: &bases::View) -> (usize, Option<String>) {
            (
                view.index,
                view.data
                    .as_ref()
                    .and_then(|d| d.as_ref().ok())
                    .and_then(|doc| doc.saved_view_name())
                    .map(str::to_owned),
            )
        }
        let saved = |s: &vault::BaseState| (s.view, s.view_name.clone());
        match self.place {
            Place::Detached(w) => {
                let link = desk.files_out.window(path, w)?;
                return link
                    .view
                    .read(cx)
                    .base
                    .as_ref()
                    .filter(|v| v.path == path)
                    .map(live);
            }
            Place::Main(PaneTarget::Active) => {
                if let Some(v) = desk.base.as_ref().filter(|v| v.path == path) {
                    return Some(live(v));
                }
            }
            Place::Main(group) => {
                let pane = group.pane(desk)?;
                if let Some(pane_file::Preview::Base(v)) = &pane.file
                    && v.path == path
                {
                    return Some(live(v));
                }
                if let Some(vault::FileView::Base(s)) = pane.state.shared_view(path) {
                    return Some(saved(s));
                }
            }
            _ => return None,
        }
        desk.bases.iter().find(|s| s.path == path).map(saved)
    }

    fn pdf_summary(&self, desk: &Desk, cx: &App) -> Option<Value> {
        let Pick::File(path) = &self.pick else {
            return None;
        };
        match self.place {
            Place::Detached(w) => {
                let link = desk.files_out.window(path, w)?;
                link.view.read(cx).pdf.view_summary(path, None)
            }
            Place::Main(PaneTarget::Active) => desk.pdf.view_summary(path, None),
            Place::Main(group) => {
                let pane = group.pane(desk)?;
                let state = match &pane.file {
                    Some(pane_file::Preview::Pdf(t, state)) if t.path == *path => {
                        Some(state.as_ref())
                    }
                    _ => match pane.state.shared_view(path) {
                        Some(vault::FileView::Pdf(state)) => Some(state),
                        _ => None,
                    },
                };
                desk.pdf.view_summary(path, state)
            }
            _ => None,
        }
    }

    pub(crate) fn selected_in_group(&self, desk: &Desk) -> Option<bool> {
        if self.place == Place::Graph {
            return Some(desk.graph_visible(self.editor?));
        }
        if matches!(self.place, Place::Detached(_)) {
            return Some(true);
        }
        if self.place == Place::Web {
            let i = self.page_index(desk)?;
            return Some(desk.web.active == Some(i) || desk.parked_pages().any(|page| page == i));
        }
        if let Place::Window(h) = self.place {
            let blanks = desk.window_blanks.get(&h.window_id());
            return match &self.pick {
                Pick::Blank(i) => blanks?.get(*i).copied(),
                Pick::Note(_) => Some(
                    !blanks.is_some_and(|b| b.contains(&true))
                        && desk.window_tab(h)?.e.entity_id() == self.editor?,
                ),
                _ => None,
            };
        }
        let Place::Main(target) = self.place else {
            return None;
        };
        if target == PaneTarget::Active {
            if desk.graph.is_some() || desk.web.active.is_some() {
                return Some(false);
            }
            return Some(match &self.pick {
                Pick::Blank(i) => desk.empty_index() == Some(*i),
                Pick::File(path) => desk.active_file_path().as_ref() == Some(path),
                Pick::Note(path) => {
                    !desk.special_view()
                        && desk
                            .tabs
                            .get(desk.active)
                            .is_some_and(|t| t.n.path == *path)
                }
                _ => return None,
            });
        }
        let pane = target.pane(desk)?;
        let row = if target == PaneTarget::Secondary {
            &desk.main_links[1]
        } else {
            &pane.branch_links
        };
        if desk.row_web(row).is_some() || desk.row_graph(row).is_some() {
            return Some(false);
        }
        let state = &pane.state;
        let blank = state.empty_tabs.iter().position(|&b| b);
        Some(match &self.pick {
            Pick::Blank(i) => blank == Some(*i),
            Pick::File(path) => blank.is_none() && state.selected_file.as_ref() == Some(path),
            Pick::Note(path) => {
                blank.is_none() && state.selected_file.is_none() && state.selected == *path
            }
            _ => return None,
        })
    }

    pub(super) fn main_group(&self, desk: &Desk) -> Option<usize> {
        let side = usize::from(desk.split.as_ref().is_some_and(|p| p.state.second_active));
        match self.place {
            Place::Main(PaneTarget::Active) => Some(side),
            Place::Main(PaneTarget::Secondary) => Some(side ^ 1),
            Place::Main(PaneTarget::Branch(editor)) => desk
                .grid
                .branches
                .iter()
                .position(|(_, p)| p.mirror.entity_id() == editor)
                .map(|i| i + 2),
            _ => None,
        }
    }

    pub(crate) fn selected_main_blank(&self, desk: &Desk) -> bool {
        matches!((self.place, &self.pick), (Place::Main(PaneTarget::Active), Pick::Blank(i))
            if self.editor.is_none() && desk.empty_index()==Some(*i) && desk.graph.is_none()
                && self.slot.as_ref()==Some(&SlotIdentity::at(&desk.main_links[0],*i)))
    }

    pub(crate) fn selected_window_blank(&self, desk: &Desk) -> Option<(AnyWindowHandle, usize)> {
        let (Place::Window(h), Pick::Blank(i)) = (self.place, &self.pick) else {
            return None;
        };
        if self.editor.is_some() || !desk.window_blanks.get(&h.window_id())?.get(*i).copied()? {
            return None;
        }
        let row = desk.window_rows.get(&h.window_id());
        if self.slot != row.map(|r| SlotIdentity::at(r, *i)) {
            return None;
        }
        Some((h, *i))
    }

    pub(crate) fn selected_link(
        &self,
        desk: &Desk,
    ) -> Option<(Option<AnyWindowHandle>, usize, EntityId)> {
        let Pick::Blank(i) = self.pick else {
            return None;
        };
        let id = self.editor?;
        let (handle, row) = match self.place {
            Place::Main(PaneTarget::Active)
                if desk.empty_index() == Some(i) && desk.graph.is_none() =>
            {
                (None, &desk.main_links[0])
            }
            Place::Window(h) if desk.window_blanks.get(&h.window_id())?.get(i) == Some(&true) => {
                (Some(h), desk.window_rows.get(&h.window_id())?)
            }
            _ => return None,
        };
        (row.links.get(&i)?.source == id && self.slot.as_ref() == Some(&SlotIdentity::at(row, i)))
            .then_some((handle, i, id))
    }

    pub(crate) fn in_main(&self) -> bool {
        matches!(self.place, Place::Main(_) | Place::Web | Place::Graph)
    }

    pub(crate) fn visible_split_link(&self, desk: &Desk) -> Option<PaneTarget> {
        let (Place::Main(target), Pick::Blank(i)) = (self.place, &self.pick) else {
            return None;
        };
        if desk.group_zoomed() || target == PaneTarget::Active || !self.selected_in_group(desk)? {
            return None;
        }
        let row = if target == PaneTarget::Secondary {
            &desk.main_links[1]
        } else {
            &target.pane(desk)?.branch_links
        };
        (self.slot.as_ref()? == &SlotIdentity::at(row, *i)
            && row.links.get(i)?.source == self.editor?)
            .then_some(target)
    }

    pub(crate) fn visible_split_note(&self, desk: &Desk) -> Option<PaneTarget> {
        let (Place::Main(target), Pick::Note(_)) = (self.place, &self.pick) else {
            return None;
        };
        (!desk.group_zoomed() && target != PaneTarget::Active && self.selected_in_group(desk)?)
            .then_some(target)
    }

    pub(crate) fn main_editor(&self, id: EntityId) -> bool {
        self.place == Place::Main(PaneTarget::Active)
            && matches!(self.pick, Pick::Note(_))
            && self.editor == Some(id)
    }

    pub(crate) fn linked_panel_source(&self) -> Option<EntityId> {
        match self.pick {
            Pick::Note(_) | Pick::Blank(_) => self.editor,
            _ => None,
        }
    }

    pub(crate) fn editor_window(&self) -> Option<AnyWindowHandle> {
        match self.place {
            Place::Window(h) => Some(h),
            _ => None,
        }
    }

    pub(crate) fn popout_editor(&self) -> Option<(AnyWindowHandle, EntityId)> {
        if let (Place::Window(h), Pick::Note(_)) = (self.place, &self.pick) {
            Some((h, self.editor?))
        } else {
            None
        }
    }
}

impl Views {
    // Capture the same slot identities as desktop_views. A popup menu can
    // outlive either window, or a tab can be replaced while it is open.
    pub(crate) fn menu_moves(
        &mut self,
        desk: &Desk,
        source: AnyWindowHandle,
        pick: WindowTab,
    ) -> Option<(usize, Vec<(String, MoveTarget)>)> {
        self.refresh(desk);
        let index = self.hits.iter().position(|hit| {
            let place = if matches!(pick, WindowTab::File(_)) {
                Place::Detached(source)
            } else {
                Place::Window(source)
            };
            hit.place == place
                && !hit.conflict
                && match (&hit.pick, pick) {
                    (Pick::File(path), WindowTab::File(id)) => {
                        hit.editor == Some(id) && desk.files_out.contains_key(path)
                    }
                    (Pick::Note(_), WindowTab::Editor(editor)) => hit.editor == Some(editor),
                    (Pick::Blank(i), WindowTab::Blank(slot)) => *i == slot,
                    _ => false,
                }
        })?;
        Some((index, self.window_choices(desk, &self.hits[index])))
    }

    fn window_choices(&self, desk: &Desk, hit: &Hit) -> Vec<(String, MoveTarget)> {
        if hit.conflict {
            return Vec::new();
        }
        let source = match (hit.place, &hit.pick) {
            (Place::Window(h), Pick::Blank(_) | Pick::Note(_)) => h,
            (Place::Detached(h), Pick::File(path)) if desk.files_out.window(path, h).is_some() => h,
            _ => return Vec::new(),
        };
        let lang = desk.appearance.language;
        let mut choices = vec![(
            lang.text("В главное окно", "Move to main window")
                .to_string(),
            MoveTarget::Default,
        )];
        if self.groups.len() > 1 {
            for (i, group) in self.groups.iter().enumerate() {
                if let Pick::File(path) = &hit.pick
                    && desk.files_out.contains_key(path)
                    && !desk.file_dock_available(path, source, group.role)
                {
                    continue;
                }
                choices.push((
                    format!(
                        "{} {} · {}",
                        lang.text("В конец группы", "End of group"),
                        i + 1,
                        lang.text("главное окно", "main window")
                    ),
                    MoveTarget::Main(group.role, group.count),
                ));
            }
        }
        if matches!(hit.place, Place::Detached(_)) {
            return choices;
        }
        let mut strip = self.hits.iter().filter(|h| h.place == hit.place);
        let count = strip.clone().count();
        if let Some(at) = strip.position(|h| h.same(hit)) {
            // Targets are insertion boundaries in the original visual order.
            for (pos, title) in [
                (0, lang.text("В начало окна", "First in window")),
                (
                    at.saturating_sub(1),
                    lang.text("На одну позицию назад", "One position earlier"),
                ),
                (
                    at + 2,
                    lang.text("На одну позицию вперёд", "One position later"),
                ),
                (count, lang.text("В конец окна", "Last in window")),
            ] {
                if pos <= count
                    && pos != at
                    && pos != at + 1
                    && !choices.iter().any(
                        |(_, t)| matches!(t, MoveTarget::Window(w, p) if *w == source && *p == pos),
                    )
                {
                    choices.push((title.to_string(), MoveTarget::Window(source, pos)));
                }
            }
        }
        for (i, &h) in desk.popouts.iter().enumerate() {
            let count = self
                .hits
                .iter()
                .filter(|hit| hit.place == Place::Window(h))
                .count();
            if h == source || count == 0 {
                continue;
            }
            let title = desk
                .window_tab(h)
                .map(|t| t.n.path.as_str())
                .unwrap_or(lang.text("Новая вкладка", "New tab"));
            choices.push((
                format!(
                    "{} {} · {title}",
                    lang.text("В окно", "Move to window"),
                    i + 1
                ),
                MoveTarget::Window(h, count),
            ));
        }
        choices
    }

    pub(crate) fn move_from_menu(
        &mut self,
        desk: &mut Desk,
        index: usize,
        target: MoveTarget,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        Self::guard_move(desk, cx)?;
        let revision = self.revision;
        self.refresh(desk);
        if revision != self.revision {
            return Err(STALE);
        }
        let hit = self.hits.get(index).ok_or(STALE)?.clone();
        let op = if matches!(target, MoveTarget::Window(..)) {
            "append"
        } else {
            "dock"
        };
        self.apply_window_move(desk, hit, op, target, w, cx)
            .map(|_| ())
    }

    pub(crate) fn window_move(
        &mut self,
        desk: &mut Desk,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        Self::guard_move(desk, cx)?;
        let hit = self.resolve(desk, args)?;
        let op = args["operation"].as_str().ok_or("Expected operation")?;
        let can_dock_to_group = matches!(hit.place, Place::Window(_))
            || matches!((&hit.place, &hit.pick), (Place::Detached(h), Pick::File(path))
                if desk.files_out.window(path,*h).is_some());
        if args.get("group").is_some() && (op != "dock" || args.get("anchor").is_some()) {
            return Err("Use group only with dock and without anchor");
        }
        let destination = match op {
            "dock" if args.get("group").is_some() => {
                if !can_dock_to_group {
                    return Err("Choose a separate editor, Canvas, Bases or PDF window");
                }
                let group = self.destination_group(&args["group"])?;
                MoveTarget::Main(group.role, group.count)
            }
            "before" | "after" | "append" => {
                let anchor = self.hit_by_id(&args["anchor"])?;
                let mut strip = self.hits.iter().filter(|h| h.place == anchor.place);
                let pos = if op == "append" {
                    strip.count()
                } else {
                    strip.position(|h| h.same(&anchor)).ok_or(STALE)? + usize::from(op == "after")
                };
                if hit.place == anchor.place {
                    let old = self
                        .hits
                        .iter()
                        .filter(|h| h.place == anchor.place)
                        .position(|h| h.same(&hit))
                        .ok_or(STALE)?;
                    if pos == old || pos == old + 1 {
                        return Err("Tab already at requested position");
                    }
                }
                match anchor.place {
                    Place::Window(target) => MoveTarget::Window(target, pos),
                    Place::Main(_) if can_dock_to_group => {
                        MoveTarget::Main(anchor.main_group(desk).ok_or(STALE)?, pos)
                    }
                    _ => return Err("Choose a note window or a main group for a returning tab"),
                }
            }
            "dock" | "detach" if args.get("anchor").is_none() => MoveTarget::Default,
            _ => return Err("Specify anchor only for before, after or append"),
        };
        self.apply_window_move(desk, hit, op, destination, w, cx)
    }

    fn apply_window_move(
        &mut self,
        desk: &mut Desk,
        hit: Hit,
        op: &str,
        target: MoveTarget,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let (destination, dock_at) = match target {
            MoveTarget::Window(h, pos) => (Some((h, pos)), None),
            MoveTarget::Main(group, pos) => (None, Some((group, pos))),
            MoveTarget::Default => (None, None),
        };
        if let Some(key) = &hit.web {
            let i = desk.web.locate(key).ok_or(STALE)?;
            desk.move_page_window(i, op, w, cx)?;
            self.refresh(desk);
            return Ok(
                json!({"dispatched":true,"pending":desk.window_move_pending(),"snapshot":self.revision}),
            );
        }
        let source = match hit.place {
            Place::Window(h) if op != "detach" => Some(h),
            Place::Main(_) if op != "dock" => None,
            Place::Detached(h)
                if (op == "dock" || dock_at.is_some()) && matches!(hit.pick, Pick::File(_)) =>
            {
                Some(h)
            }
            _ => return Err("Select a compatible source view for this operation"),
        };
        if hit.conflict || !desk.guard_window_fields(cx) {
            return Err("Resolve conflicts or finish editing fields first");
        }
        match &hit.pick {
            Pick::File(path) => {
                if let Some(h) = source {
                    if desk.media_out.contains_key(path) {
                        if !desk.dock_media(path, h, w, cx) {
                            return Err("Cannot return media while the main view is busy");
                        }
                    } else if let Some((role, _)) = dock_at
                        && !desk.file_dock_available(path, h, role)
                    {
                        return Err(
                            "Destination already has this document or the source group changed",
                        );
                    } else if !desk.dock_file_view(path, h, dock_at, w, cx) {
                        return Err("File is not a detachable document or cannot return now");
                    }
                } else if op == "detach"
                    && desk.supports_group_window(path)
                    && desk.files_out.for_group(path, hit.group.as_ref()).is_none()
                    && !desk.file_openings.pending(path, hit.group.as_ref())
                {
                    let group = hit.group.clone().ok_or(STALE)?;
                    if !desk.detach_from_strip(path.clone(), group, None, w, cx) {
                        return Err("Document view changed or unavailable");
                    }
                } else if op == "detach"
                    && !desk.shared_file(path)
                    && !desk.files_out.contains_key(path)
                    && !desk.file_openings.contains_key(path)
                    && (desk.grid.file(path).is_none() || desk.grid_file_owner(path).is_some())
                {
                    desk.detach_file(path.clone(), None, w, cx);
                } else {
                    return Err("Choose a Canvas, PDF or Bases group view to detach");
                }
            }
            Pick::Note(path) => {
                let id = hit.editor.ok_or(STALE)?;
                let index = desk
                    .tabs
                    .iter()
                    .position(|t| {
                        t.e.entity_id() == id
                            && t.n.path == *path
                            && !t.opening
                            && t.conflict.is_none()
                    })
                    .ok_or(STALE)?;
                if desk.tabs[index].popout != source {
                    return Err("Use the current editor window view instead of a preview");
                }
                if let Some(h) = source
                    && desk.prepare_window_blank(h, cx).is_none()
                {
                    return Err("Source window is busy");
                }
                if let Some((target, pos)) = destination {
                    if source != Some(target) && desk.prepare_window_blank(target, cx).is_none() {
                        return Err("Destination window is busy");
                    }
                    desk.place_window_note(index, target, Some(pos), w, cx);
                    if !desk
                        .tabs
                        .iter()
                        .any(|t| t.e.entity_id() == id && t.in_window(target))
                    {
                        return Err("Could not move editor");
                    }
                } else if let Some(h) = source {
                    if !desk.return_editor_at(id, h, dock_at, w, cx) {
                        return Err("Could not return editor");
                    }
                } else {
                    desk.detach_editor(id, None, w, cx);
                }
            }
            Pick::Blank(i) => {
                if let Some(h) = source {
                    if !destination.is_some_and(|(target, _)| target == h)
                        && desk.linked_base_edit(h, *i)
                    {
                        return Err("Finish the embedded Base edit before moving the linked tab");
                    }
                    if desk.prepare_window_blank(h, cx).is_none() {
                        return Err("Source window is busy");
                    }
                    if let Some((target, _)) = destination
                        && target != h
                        && desk.prepare_window_blank(target, cx).is_none()
                    {
                        return Err("Destination window is busy");
                    }
                    let main_pos = if let Some(site) = dock_at {
                        Some(
                            desk.prepare_window_site(site, None, w, cx)
                                .ok_or("Main group changed or is busy")?
                                .pos,
                        )
                    } else {
                        None
                    };
                    if !desk.has_window(h)
                        || desk
                            .window_blanks
                            .get(&h.window_id())
                            .is_none_or(|v| *i >= v.len())
                        || hit.slot.as_ref() != Some(&SlotIdentity::detached(desk, h, *i))
                    {
                        return Err(STALE);
                    }
                    match destination {
                        Some((target, pos)) if h == target => {
                            desk.position_window_blank(h, *i, pos, cx)
                        }
                        Some((target, pos)) => {
                            let (link, quick) = desk.take_window_slot(h, *i, cx);
                            desk.insert_window_slot(target, pos, link, quick);
                        }
                        None => {
                            let pos = main_pos.unwrap_or_else(|| {
                                desk.pane_row(desk.group_tabs().len(), false).order.len()
                            });
                            let (link, quick) = desk.take_window_slot(h, *i, cx);
                            desk.insert_main_blank(pos, link, quick, w, cx);
                            w.activate_window();
                        }
                    }
                } else {
                    desk.jump_open_tab(hit.clone(), w, cx);
                    if desk.empty_index() != Some(*i)
                        || hit.slot.as_ref() != Some(&SlotIdentity::at(&desk.main_links[0], *i))
                    {
                        return Err("Could not select the original slot");
                    }
                    if let Some((target, pos)) = destination {
                        let old = desk
                            .window_blanks
                            .get(&target.window_id())
                            .map_or(0, Vec::len);
                        desk.send_blank(target, w, cx);
                        if desk
                            .window_blanks
                            .get(&target.window_id())
                            .map_or(0, Vec::len)
                            != old + 1
                        {
                            return Err("Could not transfer slot");
                        }
                        desk.position_window_blank(target, old, pos, cx);
                    } else {
                        desk.detach_group(vec![], None, Default::default(), w, cx);
                    }
                }
            }
            _ => return Err("Unsupported window view"),
        }
        cx.notify();
        self.refresh(desk);
        let pending = std::rc::Rc::weak_count(&desk.window_openings) > 0;
        if op == "detach" && !pending {
            return Err("Could not start opening the window. Check desktop_status");
        }
        Ok(json!({"dispatched":true,"pending":pending,"snapshot":self.revision}))
    }
}
