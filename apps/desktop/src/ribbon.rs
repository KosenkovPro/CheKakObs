use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Show(&'static str, bool),
    Step(&'static str, bool),
    VisibleStep(&'static str, bool),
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
    language: vault::UiLanguage,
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
            .child(self.item.command.title_in(self.language))
    }
}

impl Desk {
    fn ribbon_active(&self, action: &Cmd) -> bool {
        match action {
            Cmd::Bookmarks => self.left && self.bookmarks,
            Cmd::Tags => self.sidebar_visible() && (self.main_tags().is_some() || self.companion_tags()),
            Cmd::Graph(false) => self
                .graph
                .as_ref()
                .is_some_and(|g| g.options.local.is_none()),
            Cmd::Layouts => self.manager.is_some(),
            _ => false,
        }
    }

    fn ribbon_available(&self, item: &Item) -> bool {
        !self.workspace.ribbon_hidden.contains(item.command.id)
            && self.enabled(&item.command.action())
    }

    // Only the two rendered slots exchange places. Keep hidden tools and
    // disabled modules at their original positions when they return.
    fn ribbon_neighbor(&self, id: &str, down: bool) -> Option<&'static str> {
        let visible = items(&self.workspace)
            .into_iter()
            .filter(|item| self.ribbon_available(item))
            .map(|item| item.command.id)
            .collect::<Vec<_>>();
        let i = visible.iter().position(|k| *k == id)?;
        visible
            .get(i.checked_add_signed(if down { 1 } else { -1 })?)
            .copied()
    }

    fn ribbon_token(&self) -> String {
        let states = items(&self.workspace)
            .into_iter()
            .map(|item| {
                let c = item.command;
                (
                    c.id,
                    self.enabled(&c.action()),
                    self.workspace.ribbon_hidden.contains(c.id),
                )
            })
            .collect::<Vec<_>>();
        mcp_session::digest_hex(
            &serde_json::json!([
                format!("{:p}", Arc::as_ptr(&self.v)),
                self.appearance.ribbon,
                states,
                self.workspace.ribbon_order,
                self.workspace.ribbon_hidden
            ])
            .to_string(),
        )
    }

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
            Edit::Step(id, _) | Edit::Before(id, _) | Edit::VisibleStep(id, _) => {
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
                } else if let Edit::VisibleStep(_, down) = edit {
                    let neighbor = self
                        .ribbon_neighbor(id, down)
                        .ok_or("Нет соседней видимой кнопки")?;
                    let j = order
                        .iter()
                        .position(|&s| s == neighbor)
                        .ok_or("Порядок ленты изменился")?;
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
                let lang = s.appearance.language;
                let token = s.ribbon_token();
                menu = menu.min_w(px(238.)).max_h(px(420.)).scrollable(true);
                let entry = |title: String, edit: Edit| {
                    let token = token.clone();
                    let desk = desk.clone();
                    let source = source.clone();
                    PopupMenuItem::new(title).on_click(move |_, _, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            if !source.ptr_eq(&Arc::downgrade(&s.v)) {
                                return;
                            }
                            if token != s.ribbon_token() {
                                s.status = "Лента изменилась. Откройте меню заново".into();
                                cx.notify();
                                return;
                            }
                            if let Err(e) = s.edit_ribbon(edit, cx) {
                                s.status = e;
                                cx.notify();
                            }
                        });
                    })
                };
                if let Some(id) = id {
                    for (down, label) in [(false, lang.text("Переместить выше", "Move up")), (true, lang.text("Переместить ниже", "Move down"))]
                    {
                        menu = menu.item(
                            entry(label.into(), Edit::VisibleStep(id, down))
                                .disabled(s.ribbon_neighbor(id, down).is_none()),
                        );
                    }
                    menu = menu
                        .item(entry(lang.text("Скрыть с ленты", "Hide from ribbon").into(), Edit::Show(id, false)))
                        .separator();
                }
                menu = menu.label(lang.text("Кнопки ленты", "Ribbon buttons"));
                for item in items(&s.workspace) {
                    let c = item.command;
                    let visible = !s.workspace.ribbon_hidden.contains(c.id);
                    let title = if s.enabled(&c.action()) {
                        c.title_in(lang).to_owned()
                    } else {
                        format!("{} · {}", c.title_in(lang), lang.text("недоступно", "unavailable"))
                    };
                    menu = menu.item(entry(title, Edit::Show(c.id, !visible)).checked(visible));
                }
                menu.separator()
                    .item(entry(lang.text("Восстановить ленту", "Reset ribbon").into(), Edit::Reset))
            }
        };
        for item in items(&self.workspace) {
            let id = item.command.id;
            let action = item.command.action();
            if !self.ribbon_available(&item) {
                continue;
            }
            let drag = Drag {
                language: self.appearance.language,
                source: source.clone(),
                item,
            };
            let button = div()
                .id(("ribbon-slot", item.slot))
                .flex_none()
                .py(px(1.))
                .rounded_md()
                .when(self.ribbon_active(&action), |d| d.bg(self.selected()))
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
impl Desk {
    fn ribbon_snapshot(&self) -> serde_json::Value {
        use serde_json::json;
        let mut shown = 0usize;
        let entries = items(&self.workspace)
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let command = item.command;
                let action = command.action();
                let enabled = self.enabled(&action);
                let hidden = self.workspace.ribbon_hidden.contains(command.id);
                let visible = self.appearance.ribbon && enabled && !hidden;
                let visible_index = visible.then(|| {
                    let i = shown;
                    shown += 1;
                    i
                });
                json!({"id":command.id,"title":command.title_in(self.appearance.language),"keys":command.keys(&self.workspace),
                "index":index,"enabled":enabled,"hidden":hidden,"visible":visible,
                "visibleIndex":visible_index,"active":self.ribbon_active(&action)})
            })
            .collect::<Vec<_>>();
        json!({"token":self.ribbon_token(),"shown":self.appearance.ribbon,
            "customizable":self.v.name().is_some(),"items":entries})
    }

    pub(super) fn mcp_ribbon(
        &mut self,
        name: &str,
        a: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if name == "desktop_ribbon" {
            return Ok(self.ribbon_snapshot());
        }
        if self.v.name().is_none()
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return Err("Open a vault and finish the active dialog, drag or input first");
        }
        let token = self.ribbon_token();
        if a["token"] != token {
            return Err("Ribbon changed. Refresh desktop_ribbon.");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let fields: &[&str] = match op {
            "reset" => &[],
            "show" | "hide" | "up" | "down" | "last" => &["id"],
            "before" => &["id", "before"],
            _ => return Err("Unknown ribbon operation"),
        };
        if !a.as_object().is_some_and(|obj| {
            obj.keys().all(|k| {
                matches!(k.as_str(), "token" | "operation") || fields.contains(&k.as_str())
            })
        }) {
            return Err("Unexpected ribbon parameter");
        }
        let find = |field: &str| {
            items(&self.workspace)
                .into_iter()
                .map(|it| it.command.id)
                .find(|id| a[field].as_str() == Some(*id))
                .ok_or("Missing or unknown ribbon command")
        };
        let edit = match op {
            "reset" => Edit::Reset,
            "show" | "hide" => Edit::Show(find("id")?, op == "show"),
            "before" => Edit::Before(find("id")?, Some(find("before")?)),
            "last" => Edit::Before(find("id")?, None),
            "up" | "down" => {
                let id = find("id")?;
                let down = op == "down";
                if !self.appearance.ribbon || self.ribbon_neighbor(id, down).is_none() {
                    return Err("No adjacent visible ribbon button");
                }
                Edit::VisibleStep(id, down)
            }
            _ => return Err("Unknown ribbon operation"),
        };
        self.edit_ribbon(edit, cx)
            .map_err(|_| "Could not save ribbon. Check workspace preferences.")?;
        let mut out = self.ribbon_snapshot();
        out["changed"] = serde_json::json!(out["token"] != token);
        Ok(out)
    }
}
