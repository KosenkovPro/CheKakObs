use super::*;
use gpui_component::menu::PopupMenu;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
enum Destination {
    Position(Pick, bool),
    Group(usize, bool),
    NewWindow,
    PageGroup(usize),
    Transfer(MoveTarget),
}

impl Views {
    pub(in crate::tab_search) fn move_menu(
        menu: PopupMenu,
        desk: &Entity<Desk>,
        hit: &Hit,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let d = desk.read(cx);
        let mut views = Self::default();
        views.refresh(d);
        let Some(index) = views.hits.iter().position(|h| h.same(hit)) else {
            return menu;
        };
        let choices = views.move_choices(d, hit);
        let lang = d.appearance.language;
        if choices.is_empty() {
            return menu;
        }
        let snapshot = Rc::new(RefCell::new(Some(views)));
        let owner = desk.downgrade();
        menu.submenu(lang.text("Переместить вкладку","Move tab"),w,cx,move |mut sub,_,_|{
            sub=sub.max_h(px(420.)).scrollable(true);
            for (label,dest) in choices.iter().cloned(){
                let snapshot=snapshot.clone();
                let owner=owner.clone();
                sub=sub.item(PopupMenuItem::new(label).on_click(move |_,w,cx|{
                    let Some(mut views)=snapshot.borrow_mut().take() else{return};
                    let _=owner.update(cx,|d,cx|{
                        if views.dispatch_main_move(d,index,dest.clone(),w,cx).is_err(){
                            d.status=d.appearance.language.text("Перенос не выполнен. Проверьте вкладки и завершите редактирование полей","Cannot move tab. Check open tabs and finish editing fields").into();
                        }
                        cx.notify();
                    });
                }));
            }
            sub
        })
    }

    fn move_choices(&self, d: &Desk, hit: &Hit) -> Vec<(String, Destination)> {
        let Some(source) = hit.main_group(d) else {
            return Vec::new();
        };
        if hit.conflict
            || match &hit.pick {
                Pick::File(path) => d.files_out.contains_key(path),
                Pick::Note(path) => !d
                    .tabs
                    .iter()
                    .any(|t| t.n.path == *path && !t.opening && t.popout.is_none()),
                Pick::Blank(_) => false,
                _ => true,
            }
        {
            return Vec::new();
        }
        let views = self;
        let row: Vec<_> = views
            .hits
            .iter()
            .filter(|h| h.main_group(d) == Some(source))
            .collect();
        let Some(at) = row.iter().position(|h| h.same(hit)) else {
            return Vec::new();
        };
        let lang = d.appearance.language;
        let mut choices = Vec::new();
        for (pos, after, label) in [
            (0, false, lang.text("В начало группы", "First in group")),
            (
                at.saturating_sub(1),
                false,
                lang.text("На одну позицию назад", "One position earlier"),
            ),
            (
                at + 1,
                true,
                lang.text("На одну позицию вперёд", "One position later"),
            ),
            (
                row.len() - 1,
                true,
                lang.text("В конец группы", "Last in group"),
            ),
        ] {
            if pos != at
                && pos < row.len()
                && !choices
                    .iter()
                    .any(|(_, dest)| matches!(dest,Destination::Position(p,_) if *p==row[pos].pick))
            {
                choices.push((
                    label.to_string(),
                    Destination::Position(row[pos].pick.clone(), after),
                ));
            }
        }
        for (i, g) in views.groups.iter().enumerate() {
            if g.role == source {
                continue;
            }
            let merge = !matches!(hit.pick, Pick::Blank(_))
                && views
                    .hits
                    .iter()
                    .any(|h| h.main_group(d) == Some(g.role) && h.pick == hit.pick);
            let label = if merge {
                lang.text("Объединить с вкладкой в группе", "Merge with tab in group")
            } else {
                lang.text("В группу", "To group")
            };
            choices.push((
                format!("{label} {}", i + 1),
                Destination::Group(g.role, merge),
            ));
        }
        if matches!(hit.pick, Pick::Note(_) | Pick::Blank(_)) {
            choices.push((
                lang.text("В новое окно", "To new window").to_string(),
                Destination::NewWindow,
            ));
            for (i, &h) in d.popouts.iter().enumerate() {
                let count = views
                    .hits
                    .iter()
                    .filter(|t| t.place == Place::Window(h))
                    .count();
                if count == 0 {
                    continue;
                }
                let title = d
                    .window_tab(h)
                    .map(|t| t.n.path.as_str())
                    .unwrap_or(lang.text("Новая вкладка", "New tab"));
                choices.push((
                    format!("{} {} · {title}", lang.text("В окно", "To window"), i + 1),
                    Destination::Transfer(MoveTarget::Window(h, count)),
                ));
            }
        }
        choices
    }

    pub(crate) fn view_menu(
        &mut self,
        d: &Desk,
        args: &Value,
        offset: usize,
        limit: usize,
        cx: &App,
    ) -> Reply {
        let hit = self.resolve(d, args)?;
        let view = &args["view"];
        let formats = hit.copy_formats(d);
        let source = hit.main_group(d);
        let group = |role| {
            self.groups
                .iter()
                .position(|g| g.role == role)
                .map(|i| i + 1)
        };
        let anchor = |predicate: &dyn Fn(&Hit) -> bool| {
            self.hits
                .iter()
                .position(predicate)
                .map(|i| format!("{}-{i}", self.revision))
        };
        let page = hit.page_index(d);
        let page_actions = page.and_then(|i| d.page_menu_actions(i)).map(|(_, rows)| {
            rows.into_iter()
                .map(|(label, operation)| json!({"label":label,"operation":operation}))
                .collect::<Vec<_>>()
        });
        let graph_menu = if hit.place == Place::Graph {
            hit.editor
                .and_then(|id| d.graph_by_id(id))
                .map(|g| json!({"window":g.tab_key()}))
        } else {
            None
        };
        let choices = if let Some(i) = page {
            let mut rows = Vec::new();
            if let Some((title, operation)) = d.page_window_menu(i) {
                let dest = if operation == "dock" {
                    Destination::Transfer(MoveTarget::Default)
                } else {
                    Destination::NewWindow
                };
                rows.push((title.to_owned(), dest));
            }
            rows.extend(
                d.other_group_menu(d.page_owner(i))
                    .into_iter()
                    .map(|(label, index, _)| (label, Destination::PageGroup(index))),
            );
            rows
        } else if matches!((&hit.place, &hit.pick), (Place::Detached(h), Pick::File(path))
            if d.media_out.get(path).is_some_and(|s| s.window == Some(*h) && s.id.get() == hit.editor))
        {
            vec![(
                d.appearance
                    .language
                    .text("Вернуть в главное окно", "Return to main window")
                    .to_owned(),
                Destination::Transfer(MoveTarget::Default),
            )]
        } else if source.is_some() {
            self.move_choices(d, &hit)
        } else {
            self.window_choices(d, &hit)
                .into_iter()
                .map(|(label, target)| (label, Destination::Transfer(target)))
                .collect()
        };
        let total = choices.len();
        let moves = choices
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(label, dest)| {
                let (tool, params) = match dest {
                    Destination::Position(pick, after) => {
                        let role = source.ok_or(STALE)?;
                        let id = anchor(&|h| h.main_group(d) == source && h.pick == pick)
                            .ok_or(STALE)?;
                        let mut params = json!({"view":view,"group":group(role).ok_or(STALE)?});
                        params[if after { "after" } else { "before" }] = json!(id);
                        ("desktop_move_view", params)
                    }
                    Destination::Group(role, merge) => (
                        "desktop_move_view",
                        json!({"view":view,"group":group(role).ok_or(STALE)?,"merge":merge}),
                    ),
                    Destination::PageGroup(index) => {
                        ("desktop_move_page", json!({"view":view,"group":index}))
                    }
                    Destination::NewWindow => (
                        "desktop_window_move",
                        json!({"view":view,"operation":"detach"}),
                    ),
                    Destination::Transfer(MoveTarget::Default) => (
                        "desktop_window_move",
                        json!({"view":view,"operation":"dock"}),
                    ),
                    Destination::Transfer(MoveTarget::Main(role, _)) => (
                        "desktop_window_move",
                        json!({"view":view,"operation":"dock","group":group(role).ok_or(STALE)?}),
                    ),
                    Destination::Transfer(MoveTarget::Window(window, pos))
                        if hit.place == Place::Window(window) =>
                    {
                        let mut strip = self
                            .hits
                            .iter()
                            .enumerate()
                            .filter(|(_, h)| h.place == hit.place);
                        let at = strip.clone().position(|(_, h)| h.same(&hit)).ok_or(STALE)?;
                        let (op, index) = if pos < at {
                            ("before", pos)
                        } else {
                            ("after", pos - 1)
                        };
                        let (i, _) = strip.nth(index).ok_or(STALE)?;
                        let id = format!("{}-{i}", self.revision);
                        (
                            "desktop_window_move",
                            json!({"view":view,"operation":op,"anchor":id}),
                        )
                    }
                    Destination::Transfer(MoveTarget::Window(window, _)) => {
                        let id = anchor(&|h| h.place == Place::Window(window)).ok_or(STALE)?;
                        (
                            "desktop_window_move",
                            json!({"view":view,"operation":"append","anchor":id}),
                        )
                    }
                };
                Ok(json!({"label":label,"tool":tool,"arguments":params}))
            })
            .collect::<Result<Vec<_>, &'static str>>()?;
        Ok(json!({
            "snapshot":self.revision, "view":view,
            "moveBlockedReason":Self::guard_move(d,cx).err(),
            "moves":moves,"total":total,"nextOffset":(offset+limit<total).then_some(offset+limit),
            "pin":hit.pinned.map(|pinned|json!({"view":view,"pinned":!pinned})),
            "reveal":!formats.is_empty() && d.workspace.files_enabled,
            "copyFormats":formats,"pageActions":page_actions,"graphMenu":graph_menu,
            "linkTargets":Self::link_targets(&hit),
            "moreNoteActions":source.is_some() && matches!(hit.pick,Pick::Note(_)),
            "compareVersions":hit.editor.and_then(|id| d.open_conflict_target(id)).is_some(),
            "conflictOperation":hit.editor.filter(|id|d.open_conflict_target(*id).is_some())
                .map(|id|if d.linked_sources.contains_key(&id) {"recoverLinked"} else {"inspect"})
        }))
    }

    fn link_targets(hit: &Hit) -> &'static [&'static str] {
        match (hit.place, &hit.pick) {
            (Place::Window(_) | Place::Main(_), Pick::Note(_)) if hit.editor.is_some() => {
                &["sameWindow", "newWindow"]
            }
            (Place::Window(_) | Place::Main(_), Pick::Blank(_)) if hit.linked_path.is_some() => {
                &["sameWindow", "newWindow"]
            }
            _ => &[],
        }
    }

    pub(crate) fn link_view(
        &mut self,
        d: &mut Desk,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        Self::guard_tabs(d, cx)?;
        let hit = self.resolve(d, args)?;
        let target = args["target"].as_str().ok_or("Specify a link target")?;
        if !Self::link_targets(&hit).contains(&target) {
            return Err("Choose a target listed in desktop_view_menu.linkTargets");
        }
        let id = hit.editor.ok_or(STALE)?;
        if hit.main_group(d).is_some() {
            if !d.guard_window_fields(cx) {
                return Err("Finish editing fields first");
            }
            self.resolve(d, args)?;
            d.jump_open_tab(hit.clone(), w, cx);
            let cmd = if target == "newWindow" {
                Cmd::LinkedPopout
            } else {
                Cmd::LinkedTab
            };
            let current = d.selected_link(false);
            let same_slot = match hit.pick {
                Pick::Blank(_) => current
                    .zip(hit.slot.as_ref().and_then(SlotIdentity::linked_view))
                    .is_some_and(|(active, expected)| std::rc::Rc::ptr_eq(active, &expected)),
                Pick::Note(_) => current.is_none(),
                _ => false,
            };
            if !same_slot
                || !d.enabled(&cmd)
                || d.mcp_dialog_open()
                || !hit
                    .group
                    .as_ref()
                    .is_some_and(|g| g.ptr_eq(&Arc::downgrade(&d.main_links[0].group)))
                || !d
                    .visible_note()
                    .is_some_and(|t| t.e.entity_id() == id && !t.e.read(cx).is_composing())
            {
                return Err("Could not activate this note. Refresh desktop_views");
            }
            w.activate_window();
            d.action(cmd, w, cx);
            cx.notify();
            self.refresh(d);
            return Ok(
                json!({"dispatched":true,"pending":d.window_move_pending(),"snapshot":self.revision}),
            );
        }
        let window = hit.editor_window().ok_or(STALE)?;
        let from = match hit.pick {
            Pick::Blank(i) => {
                let link = d.linked_tab(window, i).ok_or(STALE)?;
                if link.source != id
                    || hit.slot.as_ref() != Some(&SlotIdentity::detached(d, window, i))
                {
                    return Err(STALE);
                }
                Some(link)
            }
            Pick::Note(_) if d.window_tabs(window).iter().any(|t| t.e.entity_id() == id) => None,
            _ => return Err(STALE),
        };
        if !d.guard_window_fields(cx) || d.prepare_window_blank(window, cx).is_none() {
            return Err("Finish editing in the source window first");
        }
        self.resolve(d, args)?;
        let view = d
            .duplicate_view(id, from.as_deref(), cx)
            .ok_or("Cannot copy this editor state")?;
        if target == "newWindow" {
            d.open_visit_window(vault::Visit::At(Box::new(view)), w, cx);
        } else {
            d.append_duplicate_view(window, id, view, cx)?;
        }
        self.refresh(d);
        Ok(json!({"dispatched":true,"pending":d.window_move_pending(),"snapshot":self.revision}))
    }

    fn dispatch_main_move(
        &mut self,
        desk: &mut Desk,
        index: usize,
        dest: Destination,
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
        let source = hit.main_group(desk).ok_or(STALE)?;
        match dest {
            Destination::Position(anchor, after) => desk.move_main_view(
                (source, source),
                hit.pick,
                Some((anchor, after)),
                false,
                w,
                cx,
            ),
            Destination::Group(role, merge) => {
                desk.move_main_view((source, role), hit.pick, None, merge, w, cx)
            }
            Destination::NewWindow => self
                .apply_window_move(desk, hit, "detach", MoveTarget::Default, w, cx)
                .map(|_| ()),
            Destination::Transfer(target @ MoveTarget::Window(..)) => self
                .apply_window_move(desk, hit, "append", target, w, cx)
                .map(|_| ()),
            Destination::PageGroup(_) | Destination::Transfer(_) => Err(STALE),
        }
    }
}
