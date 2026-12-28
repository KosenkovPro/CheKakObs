use super::*;
use gpui_component::menu::PopupMenu;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
enum Destination {
    Position(Pick, bool),
    Group(usize, bool),
    NewWindow,
    Window(AnyWindowHandle, usize),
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
        let Some(source) = hit.main_group(d) else {
            return menu;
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
            return menu;
        }
        let mut views = Self::default();
        views.refresh(d);
        let Some(index) = views.hits.iter().position(|h| h.same(hit)) else {
            return menu;
        };
        let row: Vec<_> = views
            .hits
            .iter()
            .filter(|h| h.main_group(d) == Some(source))
            .collect();
        let Some(at) = row.iter().position(|h| h.same(hit)) else {
            return menu;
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
                    Destination::Window(h, count),
                ));
            }
        }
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
            Destination::Window(h, count) => self
                .apply_window_move(desk, hit, "append", MoveTarget::Window(h, count), w, cx)
                .map(|_| ()),
        }
    }
}
