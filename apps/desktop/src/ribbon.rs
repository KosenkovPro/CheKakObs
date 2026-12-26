use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Show(&'static str, bool),
    Step(&'static str, bool),
    Before(&'static str, Option<&'static str>),
    Reset,
}

#[derive(Clone, Copy)]
pub(super) struct Item {
    pub command: hotkeys::Command,
    pub icon: Icon,
    slot: usize,
}

pub(super) fn items(p: &vault::Workspace) -> Vec<Item> {
    use Icon::*;
    let mut list: Vec<_> = [
        (Search, Cmd::Quick),
        (New, Cmd::New),
        (Graph, Cmd::Graph(false)),
        (Bookmark, Cmd::Bookmarks),
        (Terminal, Cmd::Palette),
        (Layout, Cmd::Layouts),
        (Calendar, Cmd::Today),
        (Template, Cmd::Templates),
        (Tag, Cmd::Tags),
        (Dice, Cmd::RandomNote),
        (Clock, Cmd::UniqueNote),
        (Mic, Cmd::StartRecording),
        (Upload, Cmd::Publish),
        (Sync, Cmd::Pair),
        (Canvas, Cmd::NewCanvas),
        (Table, Cmd::NewBase),
        (Globe, Cmd::Web),
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(slot, (icon, action))| {
        Some(Item {
            command: hotkeys::Command::lookup(&action)?,
            slot,
            icon,
        })
    })
    .collect();
    // Stable sort leaves newly introduced commands in their default order.
    list.sort_by_key(|item| {
        p.ribbon_order
            .iter()
            .position(|k| k == item.command.id)
            .unwrap_or(usize::MAX)
    });
    list
}

#[derive(Clone)]
struct Drag {
    source: std::sync::Weak<Vault>,
    item: Item,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .max_w(px(280.))
            .truncate()
            .child(self.item.command.title)
    }
}

impl Desk {
    pub(super) fn edit_ribbon(&mut self, edit: Edit, cx: &mut Context<Self>) -> vault::Result<()> {
        if self.v.name().is_none() {
            return Err("Сначала откройте хранилище".into());
        }
        let mut next = self.workspace.clone();
        let mut order: Vec<_> = items(&next).iter().map(|t| t.command.id).collect();
        match edit {
            Edit::Reset => {
                next.ribbon_order.retain(|s| !order.contains(&s.as_str()));
                next.ribbon_hidden.retain(|s| !order.contains(&s.as_str()));
            }
            Edit::Show(id, visible) => {
                if visible {
                    next.ribbon_hidden.remove(id);
                } else {
                    next.ribbon_hidden.insert(id.into());
                }
            }
            Edit::Step(id, _) | Edit::Before(id, _) => {
                let Some(i) = order.iter().position(|&s| s == id) else {
                    return Ok(());
                };
                if let Edit::Step(_, down) = edit {
                    let Some(j) = i
                        .checked_add_signed(if down { 1 } else { -1 })
                        .filter(|&j| j < order.len())
                    else {
                        return Ok(());
                    };
                    order.swap(i, j);
                } else if let Edit::Before(_, before) = edit {
                    if before == Some(id) {
                        return Ok(());
                    }
                    order.remove(i);
                    let dest = order
                        .iter()
                        .position(|&s| Some(s) == before)
                        .unwrap_or(order.len());
                    order.insert(dest, id);
                }
                next.ribbon_order.retain(|s| !order.contains(&s.as_str()));
                next.ribbon_order
                    .extend(order.into_iter().map(String::from));
            }
        }
        if next != self.workspace {
            self.v.save_workspace(&self.workspace, &next)?;
            self.workspace = next;
            cx.notify();
        }
        Ok(())
    }

    fn ribbon_drop(&mut self, drag: &Drag, before: Option<&'static str>, cx: &mut Context<Self>) {
        if drag.source.ptr_eq(&Arc::downgrade(&self.v))
            && let Err(e) = self.edit_ribbon(Edit::Before(drag.item.command.id, before), cx)
        {
            self.status = e;
            cx.notify();
        }
    }

    pub(super) fn ribbon(&self, cx: &Context<Self>) -> impl IntoElement {
        let bar = div()
            .flex()
            .flex_col()
            .h_full()
            .flex_none()
            .items_center()
            .w(px(43.))
            .py_2()
            .bg(self.panel())
            .border_r_1()
            .border_color(self.chrome_line())
            .text_lg();
        let mut tools = div()
            .id("ribbon-tools")
            .flex()
            .flex_col()
            .items_center()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll();
        let accent = self.accent();
        let source = Arc::downgrade(&self.v);
        let menu = |id: Option<&'static str>| {
            let desk = cx.weak_entity();
            let source = source.clone();
            move |mut menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
                let Some(owner) = desk.upgrade() else {
                    return menu;
                };
                let s = owner.read(cx);
                if s.v.name().is_none() || !source.ptr_eq(&Arc::downgrade(&s.v)) {
                    return menu;
                }
                let entry = |title: String, edit: Edit| {
                    let desk = desk.clone();
                    let source = source.clone();
                    PopupMenuItem::new(title).on_click(move |_, _, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            if source.ptr_eq(&Arc::downgrade(&s.v))
                                && let Err(e) = s.edit_ribbon(edit, cx)
                            {
                                s.status = e;
                                cx.notify();
                            }
                        });
                    })
                };
                if let Some(id) = id {
                    menu = menu.item(entry("Скрыть с ленты".into(), Edit::Show(id, false)));
                }
                for item in items(&s.workspace) {
                    let c = item.command;
                    if s.workspace.ribbon_hidden.contains(c.id) {
                        menu = menu.item(entry(
                            format!("Вернуть · {}", c.title),
                            Edit::Show(c.id, true),
                        ));
                    }
                }
                menu.item(entry("Восстановить ленту".into(), Edit::Reset))
            }
        };
        for item in items(&self.workspace) {
            let id = item.command.id;
            let action = item.command.action();
            if !self.enabled(&action) || self.workspace.ribbon_hidden.contains(id) {
                continue;
            }
            let drag = Drag {
                source: source.clone(),
                item,
            };
            let button = div()
                .id(("ribbon-slot", item.slot))
                .flex_none()
                .py(px(1.))
                .child(self.tool(81000 + item.slot, item.icon, action, cx))
                .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                .drag_over::<Drag>(move |d, _, _, _| d.border_t_2().border_color(accent))
                .on_drop(
                    cx.listener(move |s, drag: &Drag, _, cx| s.ribbon_drop(drag, Some(id), cx)),
                )
                .context_menu(menu(Some(id)));
            tools = tools.child(button);
        }
        tools = tools.child(
            div()
                .id("ribbon-end")
                .flex_1()
                .min_h(px(24.))
                .w_full()
                .drag_over::<Drag>(move |d, _, _, _| d.border_t_2().border_color(accent))
                .on_drop(cx.listener(|s, drag: &Drag, _, cx| s.ribbon_drop(drag, None, cx)))
                .context_menu(menu(None)),
        );
        bar.child(tools).when(!self.left, |d| {
            d.child(self.tool(81020, Icon::Settings, Cmd::Settings, cx))
        })
    }
}
