use super::*;
use gpui_component::menu::PopupMenu;
mod style;
pub(crate) use style::Style;

const SLOT_HEIGHT: f32 = 34.;

pub(crate) fn dragging(w: &Window, cx: &App) -> bool {
    tabs::active::<Drag>(w, cx)
}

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

fn default_items() -> impl Iterator<Item = Item> {
    use Icon::*;
    [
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
}

pub(super) struct ButtonFocus(std::collections::BTreeMap<&'static str, FocusHandle>);

impl ButtonFocus {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let handles = default_items()
            .map(|item| item.command.id)
            .chain(["settings"])
            .map(|id| {
                let handle = cx.focus_handle().tab_stop(true);
                cx.on_focus(&handle, w, move |desk, _, cx| {
                    desk.reveal_ribbon_focus(id);
                    cx.notify();
                })
                .detach();
                (id, handle)
            })
            .collect();
        Self(handles)
    }

    fn current(&self, w: &Window) -> Option<&'static str> {
        self.0
            .iter()
            .find_map(|(&id, handle)| handle.is_focused(w).then_some(id))
    }
}

pub(super) fn items(p: &Desk) -> Vec<Item> {
    ordered_items(p.ribbon_order())
}

pub(super) fn ordered_items(order: &[String]) -> Vec<Item> {
    let mut list: Vec<_> = default_items().collect();
    // Stable sort leaves newly introduced commands in their default order.
    list.sort_by_key(|item| {
        order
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
    pub(crate) fn ribbon_shown(&self) -> bool {
        self.layout_ribbon
            .as_ref()
            .map_or(self.appearance.ribbon, |r| r.shown)
    }

    pub(super) fn ribbon_settings_focused(&self, w: &Window) -> bool {
        self.ribbon_shown() && !self.left && self.ribbon_focus.current(w) == Some("settings")
    }

    pub(super) fn ribbon_entry(&self) -> Option<&'static str> {
        if !self.ribbon_shown() {
            return None;
        }
        items(self)
            .into_iter()
            .find(|item| self.ribbon_available(item))
            .map(|item| item.command.id)
            .or_else(|| (!self.left).then_some("settings"))
    }

    fn ribbon_input_busy(&self, cx: &App) -> bool {
        self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || self.inspector_composing(cx)
            || self
                .linked_sources
                .values()
                .any(|t| t.e.read(cx).is_composing())
            || self.reader_find.as_ref().is_some_and(|f| f.composing(cx))
            || self
                .pdf
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).is_composing())
            || self
                .split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, p)| p))
                .any(|p| {
                    p.mirror.read(cx).is_composing()
                        || p.reader_find.as_ref().is_some_and(|f| f.composing(cx))
                })
    }

    pub(super) fn focus_ribbon(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.ribbon_input_busy(cx) {
            return;
        }
        if let Some(id) = self
            .ribbon_focus
            .current(w)
            .filter(|id| self.ribbon_focusable(id))
            .or_else(|| self.ribbon_entry())
        {
            self.ribbon_focus.0[id].focus(w, cx);
            self.reveal_ribbon_focus(id);
            cx.notify();
        }
    }

    pub(super) fn set_ribbon_visibility(
        &mut self,
        shown: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.ribbon_shown() == shown {
            return Ok(());
        }
        if !self.enabled(&Cmd::ToggleRibbon) || self.ribbon_input_busy(cx) {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите ввод или текущую операцию",
                    "Finish input or the current operation first",
                )
                .into());
        }
        self.change_setting(settings::Setting::Ribbon, w, cx)
    }

    pub(super) fn before_hiding_ribbon(&self, w: &mut Window, cx: &mut Context<Self>) {
        let saved = self.ribbon_position(&items(self));
        self.ribbon_restore.replace(saved);
        if self.ribbon_focus.current(w).is_some() {
            self.focus_document(w, cx);
        }
    }

    fn ribbon_order(&self) -> &[String] {
        self.layout_ribbon
            .as_ref()
            .map_or(&self.workspace.ribbon_order, |r| &r.order)
    }

    pub(crate) fn ribbon_hidden(&self) -> &std::collections::BTreeSet<String> {
        self.layout_ribbon
            .as_ref()
            .map_or(&self.workspace.ribbon_hidden, |r| &r.hidden)
    }

    fn ribbon_position(&self, list: &[Item]) -> Option<vault::RibbonPosition> {
        if let Some(mut pending) = self.ribbon_restore.borrow().clone() {
            // A hidden ribbon may be edited and saved again before its first frame.
            if pending.anchor.as_ref().is_some_and(|id| {
                !list
                    .iter()
                    .any(|item| item.command.id == id && !self.ribbon_hidden().contains(id))
            }) {
                pending.anchor = None;
                pending.inset = 0;
            }
            return Some(pending);
        }
        let max = f32::from(self.ribbon_scroll.max_offset().y).max(0.);
        let y = f32::from(-self.ribbon_scroll.offset().y).clamp(0., max);
        if y < 0.5 {
            return None;
        }
        let index = (y / SLOT_HEIGHT).floor() as usize;
        let anchor = list
            .iter()
            .filter(|item| self.ribbon_available(item))
            .nth(index)
            .map(|item| item.command.id.to_owned());
        Some(vault::RibbonPosition {
            anchor,
            inset: (y % SLOT_HEIGHT).floor() as u16,
            scroll_y: y.round() as u32,
            bottom: max - y < 0.5,
        })
    }

    pub(crate) fn layout_ribbon_snapshot(&self) -> vault::LayoutRibbon {
        let list = items(self);
        let position = self.ribbon_position(&list);
        let order: Vec<String> = list.iter().map(|t| t.command.id.to_owned()).collect();
        let hidden = order
            .iter()
            .filter(|id| self.ribbon_hidden().contains(*id))
            .cloned()
            .collect();
        vault::LayoutRibbon {
            shown: self.ribbon_shown(),
            order,
            hidden,
            position,
        }
    }

    fn ribbon_active(&self, action: &Cmd) -> bool {
        match action {
            Cmd::Bookmarks => self.left && self.bookmarks,
            Cmd::Tags => {
                self.sidebar_visible() && (self.main_tags().is_some() || self.companion_tags())
            }
            Cmd::Graph(false) => self
                .graph
                .as_ref()
                .is_some_and(|g| g.options.local.is_none()),
            Cmd::Layouts => self.manager.is_some(),
            _ => false,
        }
    }

    fn ribbon_available(&self, item: &Item) -> bool {
        !self.ribbon_hidden().contains(item.command.id) && self.enabled(&item.command.action())
    }

    // Only the two rendered slots exchange places. Keep hidden tools and
    // disabled modules at their original positions when they return.
    fn ribbon_neighbor(&self, id: &str, down: bool) -> Option<&'static str> {
        let visible = items(self)
            .into_iter()
            .filter(|item| self.ribbon_available(item))
            .map(|item| item.command.id)
            .collect::<Vec<_>>();
        let i = visible.iter().position(|k| *k == id)?;
        visible
            .get(i.checked_add_signed(if down { 1 } else { -1 })?)
            .copied()
    }

    fn ribbon_focusable(&self, id: &str) -> bool {
        self.ribbon_shown()
            && ((id == "settings" && !self.left)
                || items(self)
                    .iter()
                    .any(|item| item.command.id == id && self.ribbon_available(item)))
    }

    fn reveal_ribbon_focus(&self, id: &str) {
        if let Some(i) = items(self)
            .iter()
            .filter(|item| self.ribbon_available(item))
            .position(|item| item.command.id == id)
        {
            self.ribbon_restore.borrow_mut().take();
            self.ribbon_scroll.scroll_to_item(i);
        }
    }

    pub(super) fn ribbon_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.ribbon_shown() || self.mcp_dialog_open() || cx.has_active_drag() {
            return false;
        }
        let Some(id) = self.ribbon_focus.current(w) else {
            return false;
        };
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let reorder = m.alt
            && !m.control
            && !m.platform
            && !m.shift
            && !m.function
            && matches!(key, "up" | "down");
        if !reorder
            && (m.modified()
                || !matches!(
                    key,
                    "up" | "down" | "home" | "end" | "enter" | "space" | "escape"
                ))
        {
            return false;
        }
        cx.stop_propagation();
        w.prevent_default();
        let mut buttons = items(self)
            .into_iter()
            .filter(|item| self.ribbon_available(item))
            .map(|item| (item.command.id, item.command.action()))
            .collect::<Vec<_>>();
        if !self.left {
            buttons.push(("settings", Cmd::Settings));
        }
        let Some(i) = buttons.iter().position(|(name, _)| *name == id) else {
            self.focus_document(w, cx);
            return true;
        };
        if reorder {
            let down = key == "down";
            if !e.is_held && self.v.name().is_some() && self.ribbon_neighbor(id, down).is_some() {
                match self.edit_ribbon(Edit::VisibleStep(id, down), cx) {
                    Ok(()) => self.reveal_ribbon_focus(id),
                    Err(message) => {
                        self.status = message;
                        cx.notify();
                    }
                }
            }
            return true;
        }
        let target = match key {
            "home" => 0,
            "end" => buttons.len() - 1,
            "up" => i.saturating_sub(1),
            "down" => (i + 1).min(buttons.len() - 1),
            "escape" => {
                self.focus_document(w, cx);
                return true;
            }
            _ => {
                if !e.is_held {
                    self.action(buttons[i].1.clone(), w, cx);
                }
                return true;
            }
        };
        self.ribbon_focus.0[buttons[target].0].focus(w, cx);
        true
    }

    fn ribbon_viewport(&self) -> (f32, f32, f32) {
        if !self.ribbon_shown() {
            return (0., 0., 0.);
        }
        let scroll = &self.ribbon_scroll;
        (
            f32::from(-scroll.offset().y),
            f32::from(scroll.max_offset().y),
            f32::from(scroll.bounds().size.height),
        )
    }

    fn ribbon_token(&self) -> String {
        let states = items(self)
            .into_iter()
            .map(|item| {
                let c = item.command;
                (
                    c.id,
                    self.enabled(&c.action()),
                    self.ribbon_active(&c.action()),
                    self.ribbon_hidden().contains(c.id),
                )
            })
            .collect::<Vec<_>>();
        mcp_session::digest_hex(
            &serde_json::json!([
                format!("{:p}", Arc::as_ptr(&self.v)),
                format!("{:p}", Arc::as_ptr(&self.main_links[0].group)),
                self.empty_index(),
                self.visible_note().map(|t| (
                    format!("{:?}", t.e.entity_id()),
                    &t.n.path,
                    t.reading
                )),
                self.selected_link(false)
                    .map(|link| format!("{:p}", std::rc::Rc::as_ptr(link))),
                self.graph.as_ref().map(|g| g.tab_key()),
                self.web
                    .active
                    .and_then(|i| self.web.key(i))
                    .map(|k| format!("{:p}", k.as_ptr())),
                self.active_file_path(),
                self.mcp_dialog_open(),
                self.ribbon_shown(),
                self.ribbon_style(),
                self.ribbon_viewport(),
                self.ribbon_restore.borrow().as_ref(),
                self.left,
                states,
                self.ribbon_order(),
                self.ribbon_hidden()
            ])
            .to_string(),
        )
    }

    pub(super) fn edit_ribbon(&mut self, edit: Edit, cx: &mut Context<Self>) -> vault::Result<()> {
        if self.v.name().is_none() {
            return Err("Сначала откройте хранилище".into());
        }
        let mut next = self.workspace.clone();
        let mut order: Vec<_> = items(self).iter().map(|t| t.command.id).collect();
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
        }
        // Only the explicit edit becomes a vault preference. Keep unrelated
        // restored visibility and order choices local to the active layout.
        if let Some(ribbon) = &mut self.layout_ribbon {
            match edit {
                Edit::Reset => {
                    ribbon.order.clear();
                    ribbon.hidden.clear();
                }
                Edit::Show(id, true) => {
                    ribbon.hidden.remove(id);
                }
                Edit::Show(id, false) => {
                    ribbon.hidden.insert(id.into());
                }
                _ => ribbon.order.clone_from(&self.workspace.ribbon_order),
            }
        }
        cx.notify();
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
        let bar = Style::resolve(&self.appearance)
            .bar(self.ribbon_collapsed())
            .h_full();
        let scroll = self.ribbon_scroll.clone();
        let motion = self.ribbon_motion.clone();
        let visible = items(self)
            .into_iter()
            .filter(|item| self.ribbon_available(item))
            .collect::<Vec<_>>();
        let mut tools = div();
        if self.ribbon_restore.borrow().is_some() {
            let visible_ids = visible.iter().map(|t| t.command.id).collect::<Vec<_>>();
            let pending = self.ribbon_restore.clone();
            let scroll = self.ribbon_scroll.clone();
            tools = tools.on_children_prepainted(move |_, w, _| {
                if scroll.bounds().size.height <= px(0.) {
                    return;
                }
                let Some(saved) = pending.borrow_mut().take() else {
                    return;
                };
                let max = scroll.max_offset().y.max(px(0.));
                let target = if saved.bottom {
                    max
                } else if let Some(id) = saved.anchor.as_deref()
                    && let Some(index) = visible_ids.iter().position(|&key| key == id)
                    && let Some(bounds) = scroll.bounds_for_item(index)
                {
                    let inset =
                        px(saved.inset as f32).min((bounds.size.height - px(1.)).max(px(0.)));
                    bounds.top() - scroll.bounds().top() + inset
                } else {
                    px(saved.scroll_y as f32)
                };
                scroll.set_offset(point(px(0.), -target.clamp(px(0.), max)));
                w.request_animation_frame();
            });
        }
        let mut tools = tools
            .id("ribbon-tools")
            .flex()
            .flex_col()
            .items_center()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.ribbon_scroll)
            .on_drag_move::<Drag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    motion.start(&scroll, drag_scroll::Axis::Ribbon, w);
                }
            });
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
                    let modifier = if cfg!(target_os = "macos") {
                        "⌥"
                    } else {
                        "Alt+"
                    };
                    for (down, label) in [
                        (false, lang.text("Переместить выше", "Move up")),
                        (true, lang.text("Переместить ниже", "Move down")),
                    ] {
                        menu = menu.item(
                            entry(
                                format!("{label}    {modifier}{}", if down { "↓" } else { "↑" }),
                                Edit::VisibleStep(id, down),
                            )
                            .disabled(s.ribbon_neighbor(id, down).is_none()),
                        );
                    }
                    menu = menu
                        .item(entry(
                            lang.text("Скрыть с ленты", "Hide from ribbon").into(),
                            Edit::Show(id, false),
                        ))
                        .separator();
                }
                menu = menu.label(lang.text("Кнопки ленты", "Ribbon buttons"));
                for item in items(s) {
                    let c = item.command;
                    let visible = !s.ribbon_hidden().contains(c.id);
                    let title = if s.enabled(&c.action()) {
                        c.title_in(lang).to_owned()
                    } else {
                        format!(
                            "{} · {}",
                            c.title_in(lang),
                            lang.text("недоступно", "unavailable")
                        )
                    };
                    menu = menu.item(entry(title, Edit::Show(c.id, !visible)).checked(visible));
                }
                let owner = desk.clone();
                let expected = token.clone();
                menu.separator()
                    .item(entry(
                        lang.text("Восстановить ленту", "Reset ribbon").into(),
                        Edit::Reset,
                    ))
                    .item(
                        PopupMenuItem::new(lang.text("Скрыть ленту", "Hide ribbon")).on_click(
                            move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| {
                                    if expected != s.ribbon_token() {
                                        s.status = s
                                            .appearance
                                            .language
                                            .text(
                                                "Лента изменилась. Откройте меню заново",
                                                "Ribbon changed. Reopen the menu",
                                            )
                                            .into();
                                    } else if let Err(message) =
                                        s.set_ribbon_visibility(false, w, cx)
                                    {
                                        s.status = message;
                                    }
                                    cx.notify();
                                });
                            },
                        ),
                    )
            }
        };
        for item in visible {
            let id = item.command.id;
            let action = item.command.action();
            let drag = Drag {
                language: self.appearance.language,
                source: source.clone(),
                item,
            };
            let desk = cx.weak_entity();
            let button = div()
                .id(("ribbon-slot", item.slot))
                .h(px(SLOT_HEIGHT))
                .flex_none()
                .py(px(1.))
                .rounded_md()
                .when(self.ribbon_active(&action), |d| d.bg(self.selected()))
                .child(self.pane_button(
                    PaneTarget::Active,
                    81000 + item.slot,
                    item.icon,
                    action,
                    self.ribbon_focus.0.get(id),
                    cx,
                ))
                .on_drag(drag, move |drag, _, w, cx| {
                    tabs::begin_drag(drag, desk.clone(), w.window_handle(), w, cx)
                })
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
            d.child(self.pane_button(
                PaneTarget::Active,
                81020,
                Icon::Settings,
                Cmd::Settings,
                self.ribbon_focus.0.get("settings"),
                cx,
            ))
        })
    }
}
impl Desk {
    fn ribbon_in_view(&self, index: usize) -> Option<bool> {
        let (y, _, height) = self.ribbon_viewport();
        if height <= 0. || self.ribbon_restore.borrow().is_some() {
            return None;
        }
        let top = index as f32 * SLOT_HEIGHT;
        Some(top < y + height && top + SLOT_HEIGHT > y)
    }

    pub(super) fn check_ribbon_button(
        &self,
        id: &str,
        token: &str,
        cx: &App,
    ) -> Result<(), &'static str> {
        if self.mcp_dialog_open() || cx.has_active_drag() || self.jump_busy(cx) {
            return Err("Finish the current operation before pressing a ribbon button");
        }
        if !self.ribbon_shown() || self.ribbon_token() != token {
            return Err("Ribbon or active tab changed. Refresh desktop_ribbon");
        }
        if id == "settings" && !self.left {
            return Ok(());
        }
        let index = items(self)
            .into_iter()
            .filter(|item| self.ribbon_available(item))
            .position(|item| item.command.id == id)
            .ok_or("Button is hidden or unavailable on this ribbon")?;
        if self.ribbon_in_view(index) != Some(true) {
            return Err("Reveal the button with desktop_ribbon_control and refresh desktop_ribbon");
        }
        Ok(())
    }

    fn ribbon_snapshot(&self, w: &Window) -> serde_json::Value {
        use serde_json::json;
        let (y, max_y, height) = self.ribbon_viewport();
        let mut shown = 0usize;
        let entries = items(self)
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let command = item.command;
                let action = command.action();
                let enabled = self.enabled(&action);
                let hidden = self.ribbon_hidden().contains(command.id);
                let visible = self.ribbon_shown() && enabled && !hidden;
                let visible_index = visible.then(|| {
                    let i = shown;
                    shown += 1;
                    i
                });
                json!({"id":command.id,"title":command.title_in(self.appearance.language),"keys":command.keys(&self.workspace),
                "index":index,"enabled":enabled,"hidden":hidden,"visible":visible,
                "visibleIndex":visible_index,"active":self.ribbon_active(&action),
                "inViewport":visible_index.and_then(|i| self.ribbon_in_view(i)),
                "nextAction":self.command_view().next(command.id)})
            })
            .collect::<Vec<_>>();
        json!({"token":self.ribbon_token(),"shown":self.ribbon_shown(),
            "focusedId":self.ribbon_focus.current(w).filter(|id| self.ribbon_focusable(id)),
            "entryId":self.ribbon_entry(),
            "restoringLayout":self.ribbon_restore.borrow().is_some(),
            "position":self.ribbon_position(&items(self)),
            "style":self.ribbon_style(),"settingsVisible":self.ribbon_shown() && !self.left,
            "settingsId":(self.ribbon_shown() && !self.left).then_some("settings"),
            "scrollY":y,"maxScrollY":max_y,"viewportHeightPx":height,"slotHeightPx":SLOT_HEIGHT,
            "customizable":self.v.name().is_some(),"items":entries})
    }

    pub(super) fn mcp_ribbon(
        &mut self,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if name == "desktop_ribbon" {
            return Ok(self.ribbon_snapshot(w));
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
            "scroll" => &["pixels"],
            "reveal" | "focus" | "returnToDocument" | "stepUp" | "stepDown" => &["id"],
            "reset" | "showRibbon" | "hideRibbon" => &[],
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
        if matches!(op, "showRibbon" | "hideRibbon") {
            let shown = op == "showRibbon";
            let changed = shown != self.ribbon_shown();
            self.set_ribbon_visibility(shown, w, cx).map_err(
                |_| "Cannot change ribbon visibility. Check input and appearance settings.",
            )?;
            let mut out = self.ribbon_snapshot(w);
            out["changed"] = serde_json::json!(changed);
            return Ok(out);
        }
        let find = |field: &str| {
            items(self)
                .into_iter()
                .map(|it| it.command.id)
                .find(|id| a[field].as_str() == Some(*id))
                .ok_or("Missing or unknown ribbon command")
        };
        if matches!(op, "focus" | "returnToDocument") {
            let id = a["id"].as_str().ok_or("Missing ribbon id")?;
            if !self.ribbon_focusable(id) || self.ribbon_input_busy(cx) {
                return Err("Choose an available ribbon button");
            }
            if op == "returnToDocument" {
                if self.ribbon_focus.current(w) != Some(id) {
                    return Err("Ribbon focus changed. Refresh desktop_ribbon.");
                }
                self.focus_document(w, cx);
            } else {
                self.ribbon_focus.0[id].focus(w, cx);
                self.reveal_ribbon_focus(id);
            }
            cx.notify();
            let mut out = self.ribbon_snapshot(w);
            out["dispatched"] = serde_json::json!(true);
            return Ok(out);
        }
        if matches!(op, "scroll" | "reveal") {
            let (y, max_y, height) = self.ribbon_viewport();
            if height <= 0. {
                return Err("Show the ribbon and wait for layout");
            }
            let target = if op == "scroll" {
                a["pixels"].as_u64().ok_or("Specify pixels")? as f32
            } else {
                let id = find("id")?;
                let index = items(self)
                    .into_iter()
                    .filter(|item| self.ribbon_available(item))
                    .position(|item| item.command.id == id)
                    .ok_or("Choose a visible ribbon button")?;
                let top = index as f32 * SLOT_HEIGHT;
                if top < y || height < SLOT_HEIGHT {
                    top
                } else {
                    y.max(top + SLOT_HEIGHT - height)
                }
            };
            self.ribbon_restore.borrow_mut().take();
            self.ribbon_scroll
                .set_offset(point(px(0.), -px(target.clamp(0., max_y))));
            cx.notify();
            let mut out = self.ribbon_snapshot(w);
            out["changed"] = serde_json::json!(out["token"] != token);
            return Ok(out);
        }
        let edit = match op {
            "reset" => Edit::Reset,
            "show" | "hide" => Edit::Show(find("id")?, op == "show"),
            "before" => Edit::Before(find("id")?, Some(find("before")?)),
            "last" => Edit::Before(find("id")?, None),
            "stepUp" | "stepDown" => Edit::Step(find("id")?, op == "stepDown"),
            "up" | "down" => {
                let id = find("id")?;
                let down = op == "down";
                if !self.ribbon_shown() || self.ribbon_neighbor(id, down).is_none() {
                    return Err("No adjacent visible ribbon button");
                }
                Edit::VisibleStep(id, down)
            }
            _ => return Err("Unknown ribbon operation"),
        };
        self.edit_ribbon(edit, cx)
            .map_err(|_| "Could not save ribbon. Check workspace preferences.")?;
        if let Some(id) = self.ribbon_focus.current(w) {
            if self.ribbon_focusable(id) {
                self.reveal_ribbon_focus(id);
            } else {
                self.focus_document(w, cx);
            }
        }
        let mut out = self.ribbon_snapshot(w);
        out["changed"] = serde_json::json!(out["token"] != token);
        Ok(out)
    }
}
