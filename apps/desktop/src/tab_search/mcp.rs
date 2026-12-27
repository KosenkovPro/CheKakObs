//! Session-local IDs preserve the same group, slot and editor checks as the tab switcher.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct Views {
    revision: u64,
    hits: Vec<Hit>,
}

const STALE: &str = "View list changed. Read desktop_views again from offset zero.";

impl Views {
    fn refresh(&mut self, desk: &Desk) {
        let next = desk.open_tab_hits();
        if self.revision == 0
            || self.hits.len() != next.len()
            || self.hits.iter().zip(&next).any(|(a, b)| {
                !a.same(b)
                    || a.title != b.title
                    || a.details != b.details
                    || a.pinned != b.pinned
                    || a.linked_path != b.linked_path
                    || a.conflict != b.conflict
            })
        {
            self.revision += 1;
            self.hits = next;
        }
    }

    pub(crate) fn page(&mut self, desk: &Desk, args: &Value, offset: usize, limit: usize) -> Reply {
        self.refresh(desk);
        if (offset > 0 || args.get("snapshot").is_some()) && args["snapshot"] != self.revision {
            return Err(STALE);
        }
        let query = args["query"].as_str().unwrap_or("");
        let filter = TabQuery::parse(query).normalized();
        // Count slots before filtering so a search or page boundary cannot
        // change where a main-window view appears in its strip.
        let order = desk.grid.group_order();
        let mut counts = vec![0usize; order.len()];
        let mut windows = std::collections::HashMap::new();
        let matches = self
            .hits
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let group = h
                    .main_group(desk)
                    .and_then(|id| order.iter().position(|&n| n == id));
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
        let views = matches.into_iter().skip(offset).take(limit).map(|(i,h,group,position)| {
            let video=h.page_index(desk).and_then(|i|desk.web.items[i].video.as_deref());
            let (kind,path) = match &h.pick {
                Pick::Note(path) => ("note",Some(path.as_str())),
                Pick::File(path) => ("file",Some(path.as_str())),
                Pick::Blank(_) if h.editor.is_some() => ("linked",h.linked_path.as_deref()),
                Pick::Blank(_) => ("blank",None),
                _ if h.place==Place::Graph => ("graph",None),
                _ => ("web",video),
            };
            let window = match h.place {
                Place::Window(w)|Place::Detached(w) => format!("{:?}",w.window_id()),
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
            json!({"pinned":h.pinned,"conflict":h.conflict,"selectedNote":selected_note,"selectedStart":selected_start,"view":format!("{}-{}",self.revision,i),"kind":kind,"localVideo":video.is_some(),"path":path,"window":window,
                "group":group,"position":position,"title":h.title.chars().take(512).collect::<String>(),
                "details":h.details.chars().take(512).collect::<String>()})
        }).collect::<Vec<_>>();
        Ok(
            json!({"views":views,"windowPending":desk.window_move_pending(),"snapshot":self.revision,"total":total,"nextOffset":(offset+limit<total).then_some(offset+limit)}),
        )
    }

    fn guard_move(desk: &Desk, cx: &App) -> Result<(), &'static str> {
        if desk.window_move_pending() {
            return Err("Wait for desktop_views.windowPending=false and refresh the view IDs");
        }
        if desk.jump_busy(cx)
            || desk.mcp_dialog_open()
            || cx.has_active_drag()
            || desk.graph.is_some()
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
        let order = if desk.split.is_none() {
            vec![0]
        } else {
            desk.grid.group_order()
        };
        let target = args["group"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| order.get(i as usize))
            .copied()
            .ok_or("Unknown destination group")?;
        let before = if let Some(id) = args.get("before") {
            let destination = self.hit_by_id(id)?;
            if destination.main_group(desk) != Some(target) {
                return Err("Anchor must belong to the destination group");
            }
            Some(destination.pick)
        } else {
            None
        };
        desk.move_main_view(
            (source, target),
            hit.pick,
            before,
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

    fn hit_by_id(&self, id: &Value) -> Result<Hit, &'static str> {
        let (version, index) = id.as_str().and_then(|v| v.split_once('-')).ok_or(STALE)?;
        if version.parse::<u64>().ok() != Some(self.revision) {
            return Err(STALE);
        }
        index
            .parse::<usize>()
            .ok()
            .and_then(|i| self.hits.get(i))
            .cloned()
            .ok_or(STALE)
    }
}

impl Hit {
    pub(crate) fn page_index(&self, desk: &Desk) -> Option<usize> {
        desk.web.locate(self.web.as_ref()?)
    }

    fn main_group(&self, desk: &Desk) -> Option<usize> {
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

    pub(crate) fn main_editor(&self, id: EntityId) -> bool {
        self.place == Place::Main(PaneTarget::Active)
            && matches!(self.pick, Pick::Note(_))
            && self.editor == Some(id)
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
        let destination = match op {
            "before" | "after" => {
                let anchor = self.hit_by_id(&args["anchor"])?;
                let Place::Window(target) = anchor.place else {
                    return Err("Anchor must be in a separate note window");
                };
                let pos = self
                    .hits
                    .iter()
                    .filter(|h| h.place == anchor.place)
                    .position(|h| h.same(&anchor))
                    .ok_or(STALE)?
                    + usize::from(op == "after");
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
                Some((target, pos))
            }
            "dock" | "detach" if args.get("anchor").is_none() => None,
            _ => return Err("Specify anchor only for before or after"),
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
            Place::Detached(h) if op == "dock" && matches!(hit.pick, Pick::File(_)) => Some(h),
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
                    } else if !desk.dock_file_view(path, h, w, cx) {
                        return Err("File is not a detachable document or cannot return now");
                    }
                } else if op == "detach"
                    && !desk.shared_file(path)
                    && !desk.files_out.contains_key(path)
                    && !desk.file_openings.contains_key(path)
                    && (desk.grid.file(path).is_none() || desk.grid_file_owner(path).is_some())
                {
                    desk.detach_file(path.clone(), None, w, cx);
                } else {
                    return Err("Choose a single main Canvas, Bases or PDF view to detach");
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
                    desk.dock_window_note(index, h, None, w, cx);
                    if desk
                        .tabs
                        .iter()
                        .any(|t| t.e.entity_id() == id && t.popout.is_some())
                    {
                        return Err("Could not return editor");
                    }
                } else {
                    desk.detach_editor(id, None, w, cx);
                }
            }
            Pick::Blank(i) => {
                if let Some(h) = source {
                    if desk.prepare_window_blank(h, cx).is_none() {
                        return Err("Source window is busy");
                    }
                    if let Some((target, _)) = destination
                        && target != h
                        && desk.prepare_window_blank(target, cx).is_none()
                    {
                        return Err("Destination window is busy");
                    }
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
                            let pos = desk.pane_row(desk.group_tabs().len(), false).order.len();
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
