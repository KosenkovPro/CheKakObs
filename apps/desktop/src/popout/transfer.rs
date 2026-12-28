use super::*;
use gpui_component::menu::PopupMenu;
use std::rc::Rc;

pub(super) fn menu(
    menu: PopupMenu,
    weak: &WeakEntity<Popout>,
    source: AnyWindowHandle,
    tab: palette::Target,
    cx: &App,
) -> PopupMenu {
    let pick = match tab {
        palette::Target::Editor(id) => tab_search::WindowTab::Editor(id),
        palette::Target::Blank(i) => tab_search::WindowTab::Blank(i),
    };
    let Ok((owner, desk)) = weak.read_with(cx, |p, _| (p.owner, p.desk.clone())) else {
        return menu;
    };
    move_menu(menu, owner, &desk, source, pick, cx)
}

pub(crate) fn move_menu(
    mut menu: PopupMenu,
    owner: AnyWindowHandle,
    desk: &WeakEntity<Desk>,
    source: AnyWindowHandle,
    pick: tab_search::WindowTab,
    cx: &App,
) -> PopupMenu {
    let mut views = tab_search::Views::default();
    let Ok(Some((index, options))) = desk.read_with(cx, |d, _| views.menu_moves(d, source, pick))
    else {
        return menu;
    };
    let snapshot = Rc::new(std::cell::RefCell::new(Some(views)));
    for (title, target) in options {
        let snapshot = snapshot.clone();
        let desk = desk.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
            let Some(mut views) = snapshot.borrow_mut().take() else { return };
            let desk = desk.clone();
            // The common transfer path checks all popouts, including this one.
            // Wait until the popup and the source window have released their borrows.
            cx.defer(move |cx| {
                let _ = owner.update(cx, |_, w, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        if views.move_from_menu(d, index, target, w, cx).is_err() {
                            d.status = "Перенос не выполнен. Проверьте вкладки и завершите редактирование полей".into();
                            cx.notify();
                        }
                    });
                });
            });
        }));
    }
    menu
}
