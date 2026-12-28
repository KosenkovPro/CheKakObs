use super::*;
mod agent;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
}

impl Side {
    fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Left => &["files", "search", "bookmarks"],
            Self::Right => &[
                "properties",
                "outline",
                "backlinks",
                "outgoing",
                "mentions",
                "tags",
                "footnotes",
                "history",
            ],
        }
    }
    fn order(self, p: &vault::Workspace) -> Vec<&'static str> {
        let saved = match self {
            Self::Left => &p.left_tab_order,
            Self::Right => &p.right_tab_order,
        };
        let mut keys = self.keys().to_vec();
        keys.sort_by_key(|key| saved.iter().position(|k| k == key).unwrap_or(usize::MAX));
        keys
    }
    pub(super) fn sort<T>(self, p: &vault::Workspace, tabs: &mut [(&'static str, T)]) {
        let keys = self.order(p);
        tabs.sort_by_key(|(key, _)| keys.iter().position(|k| k == key).unwrap_or(usize::MAX));
    }
}

#[derive(Clone)]
struct Drag {
    vault: std::sync::Weak<Vault>,
    side: Side,
    host: Option<WindowId>,
    docked: bool,
    key: &'static str,
    label: &'static str,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.label)
    }
}
#[derive(Clone)]
struct NavigationDivider(std::sync::Weak<Vault>, Option<WindowId>);

impl Render for NavigationDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.)).cursor(CursorStyle::ResizeRow)
    }
}

#[derive(Clone, Copy)]
enum Move {
    To(&'static str),
    Reset,
    Dock(bool),
}

pub(super) fn adjacent<T: Copy + PartialEq>(tabs: &[T], current: T, forward: bool) -> Option<T> {
    let Some(i) = tabs.iter().position(|k| *k == current) else {
        return if forward { tabs.first() } else { tabs.last() }.copied();
    };
    (tabs.len() > 1).then(|| {
        tabs[if forward {
            (i + 1) % tabs.len()
        } else {
            (i + tabs.len() - 1) % tabs.len()
        }]
    })
}

impl Desk {
    pub(super) fn main_search_visible(&self, w: &Window, cx: &App) -> bool {
        self.workspace.search_enabled
            && (!self.workspace.files_enabled
                || self.search_open
                || !self.term.is_empty()
                || !self.q.read(cx).value().is_empty()
                || self.q.read(cx).focus_handle(cx).is_focused(w))
    }

    pub(crate) fn left_keys(&self) -> Vec<&'static str> {
        Side::Left
            .order(&self.workspace)
            .into_iter()
            .filter(|key| match *key {
                "files" => self.workspace.files_enabled,
                "search" => self.workspace.search_enabled,
                "bookmarks" => self.workspace.bookmarks_enabled,
                _ => false,
            })
            .collect()
    }

    pub(super) fn can_cycle_left(&self) -> bool {
        self.v.name().is_some()
            && self.mark_edit.is_none()
            && self.left_keys().len() > usize::from(self.left)
    }

    pub(super) fn cycle_left(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_cycle_left() || self.q.read(cx).is_composing() {
            return;
        }
        let current = if self.bookmarks {
            "bookmarks"
        } else if self.main_search_visible(w, cx) {
            "search"
        } else {
            "files"
        };
        let keys = self.left_keys();
        if !self.left && keys.contains(&current) {
            self.left = true;
            return;
        }
        let cmd = match adjacent(&keys, current, forward) {
            Some("files") => Cmd::FilesPane,
            Some("search") => Cmd::SearchPane,
            Some("bookmarks") => Cmd::Bookmarks,
            _ => return,
        };
        if self.enabled(&cmd) {
            self.action(cmd, w, cx);
        }
    }

    pub(super) fn can_cycle_right(&self) -> bool {
        self.v.name().is_some()
            && self.graph.is_none()
            && ((!self.right && self.enabled(&sidebar::command(self.right_tab())))
                || self
                    .adjacent_right_tab(self.right_tab(), true, |tab| {
                        !self.can_show_companion(tab) && self.enabled(&sidebar::command(tab))
                    })
                    .is_some())
    }

    pub(super) fn cycle_right(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.graph.is_some() || self.jump_busy(cx) {
            return;
        }
        let current = self.right_tab();
        if !self.right && self.enabled(&sidebar::command(current)) {
            self.right = true;
            return;
        }
        if let Some(tab) =
            self.adjacent_right_tab(current, forward, |tab|
                !self.can_show_companion(tab) && self.enabled(&sidebar::command(tab)))
        {
            self.action(sidebar::command(tab), w, cx);
        }
    }

    fn position_tab(&mut self, source: &Drag, change: Move, w: &mut Window, cx: &mut Context<Self>) {
        if self.v.name().is_none() || !source.vault.ptr_eq(&Arc::downgrade(&self.v)) {
            return;
        }
        if let Move::Dock(docked) = change {
            if source.side != Side::Right { return; }
            if let Some(id) = source.host {
                let _ = self.place_window_inspector(id, source.key, docked, w, cx);
            } else if source.docked == self.workspace.navigation_inspectors.contains(source.key) {
                let _ = self.dock_inspector(source.key, docked, cx);
            }
            return;
        }
        if let Err(e) = self.save_panel_order(source.side, source.key, change) {
            self.status = e;
        }
        cx.notify();
    }

    fn save_panel_order(&mut self, side: Side, key: &str, change: Move) -> vault::Result<()> {
        let mut next = self.workspace.clone();
        let mut keys = side.order(&next);
        let saved = match side {
            Side::Left => &mut next.left_tab_order,
            Side::Right => &mut next.right_tab_order,
        };
        saved.retain(|k| !keys.contains(&k.as_str()));
        if let Move::To(dest) = change {
            let i = keys
                .iter()
                .position(|&k| k == key)
                .ok_or("Неизвестная вкладка")?;
            let j = keys
                .iter()
                .position(|&k| k == dest)
                .ok_or("Неизвестная цель")?;
            if i == j {
                return Ok(());
            }
            let key = keys.remove(i);
            keys.insert(j, key);
            saved.extend(keys.into_iter().map(String::from));
        }
        if next != self.workspace {
            self.v.save_workspace(&self.workspace, &next)?;
            self.workspace = next;
        }
        Ok(())
    }

    fn set_navigation_percent(&mut self, host: Option<WindowId>, percent: u8) {
        if let Some(id) = host {
            if let Some(rail) = self.window_mentions.get_mut(&id) {
                rail.navigation_percent = percent;
            }
        } else if self.inspector_docked() || self.companion_kind().is_some() {
            self.navigation_percent = percent;
        }
    }

    pub(super) fn navigation_divider(&self, column: Div, host: Option<WindowId>, cx: &Context<Self>) -> Div {
        let accent = self.accent();
        let lang = self.appearance.language;
        let handle = div().id("navigation-height").h(px(5.)).w_full().flex_none()
            .bg(self.chrome_line()).hover(move |d| d.bg(accent))
            .cursor(CursorStyle::ResizeRow)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(lang.text("Высота панелей · Двойной щелчок для сброса", "Panel height · Double-click to reset")).build(w, cx))
            .on_mouse_down(MouseButton::Left, cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                if e.click_count == 2 {
                    s.set_navigation_percent(host, 50);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_drag(NavigationDivider(Arc::downgrade(&self.v), host), |drag, _, _, cx| cx.new(|_| drag.clone()));
        column.child(handle).on_drag_move::<NavigationDivider>(
            cx.listener(move |s, e: &DragMoveEvent<NavigationDivider>, _, cx| {
                let height = f32::from(e.bounds.size.height);
                if height > 0. && e.drag(cx).0.ptr_eq(&Arc::downgrade(&s.v)) && e.drag(cx).1 == host {
                    let y = f32::from(e.event.position.y - e.bounds.origin.y) - 2.5;
                    s.set_navigation_percent(host, (100. * y / height).round().clamp(20., 80.) as u8);
                    cx.notify();
                }
            })
        )
    }

    pub(crate) fn dock_inspector(&mut self, key: &str, docked: bool, cx: &mut Context<Self>) -> Result<(), &'static str> {
        if self.v.name().is_none() || self.resize.is_some() || !Side::Right.keys().contains(&key)
            || self.workspace.navigation_inspectors.contains(key) == docked
        {
            return Err("Inspector tab unavailable or already on this side");
        }
        let mut next = self.workspace.clone();
        if docked {
            next.navigation_inspectors.insert(key.into());
        } else {
            next.navigation_inspectors.remove(key);
        }
        if let Err(e) = self.v.save_workspace(&self.workspace, &next) {
            self.status = e;
            cx.notify();
            return Err("Could not save inspector position");
        }
        self.workspace = next;
        if docked { self.left = true; }
        if key == "history" {
            if docked {
                self.sidebar.saved.companion = Some(RightTab::History);
            } else if self.sidebar.secondary_history {
                self.dismiss_history();
            } else if self.sidebar.saved.companion == Some(RightTab::History) {
                self.sidebar.saved.companion = None;
            }
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn swap_sidebars(&mut self, cx: &mut Context<Self>) -> Result<(), &'static str> {
        if self.v.name().is_none() || self.resize.is_some() {
            return Err("Workspace unavailable or divider busy");
        }
        let mut next = self.workspace.clone();
        next.swapped_sidebars = !next.swapped_sidebars;
        if let Err(e) = self.v.save_workspace(&self.workspace, &next) {
            self.status = e;
            cx.notify();
            return Err("Could not save sidebar positions");
        }
        self.workspace = next;
        cx.notify();
        Ok(())
    }

    pub(crate) fn panel_positions(&self, data: &mut serde_json::Value) {
        data["swapped"] = self.workspace.swapped_sidebars.into();
        data["left"]["group"] = "navigation".into();
        data["right"]["group"] = "inspector".into();
        if self.workspace.swapped_sidebars {
            let navigation = data["left"].take();
            data["left"] = data["right"].take();
            data["right"] = navigation;
        }
    }

    pub(crate) fn panel_side(&self, a: &serde_json::Value) -> Result<Side, &'static str> {
        let left = match a["side"].as_str() {
            Some("left") => true,
            Some("right") => false,
            _ => return Err("Expected left or right"),
        };
        Ok(if left != self.workspace.swapped_sidebars { Side::Left } else { Side::Right })
    }

    pub(super) fn panel_tab(
        &self,
        element: Stateful<Div>,
        side: Side,
        key: &'static str,
        label: &'static str,
        visible: &[&'static str],
        host: Option<WindowId>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lang = self.appearance.language;
        let docked = side == Side::Right && match host {
            None => self.workspace.navigation_inspectors.contains(key),
            Some(id) => self.window_mentions.get(&id).is_some_and(|r| r.docked.contains(key)),
        };
        let source = Drag {
            host,
            docked,
            vault: Arc::downgrade(&self.v),
            side,
            key,
            label,
        };
        let desk = cx.weak_entity();
        let accent = self.accent();
        let index = visible.iter().position(|&k| k == key);
        let left = index
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| visible.get(i))
            .copied();
        let right = index.and_then(|i| visible.get(i + 1)).copied();
        let transfer = move |drag: &Drag| {
            host == drag.host && drag.side == Side::Right &&
                drag.docked != (side == Side::Left || docked)
        };
        element
            .on_drag(source.clone(), |d, _, _, cx| cx.new(|_| d.clone()))
            .drag_over::<Drag>(move |d, drag, _, _| {
                if transfer(drag) || drag.host == host && drag.side == side && drag.key != key {
                    d.bg(accent.opacity(0.25))
                } else {
                    d
                }
            })
            .on_drop(cx.listener(move |s, drag: &Drag, w, cx| {
                if drag.host != host { return; }
                if transfer(drag) {
                    s.position_tab(drag, Move::Dock(!drag.docked), w, cx)
                } else if drag.side == side {
                    s.position_tab(drag, Move::To(key), w, cx)
                }
            }))
            .context_menu(move |mut menu, _, _| {
                let item = |title: &'static str, op: Move| {
                    let desk = desk.clone();
                    let source = source.clone();
                    PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |s, cx| s.position_tab(&source, op, w, cx));
                    })
                };
                if let Some(k) = left {
                    menu = menu.item(item(lang.text("Переместить влево", "Move left"), Move::To(k)))
                }
                if let Some(k) = right {
                    menu = menu.item(item(lang.text("Переместить вправо", "Move right"), Move::To(k)))
                }
                if side == Side::Right {
                    let title = if docked { lang.text("Вернуть на панель заметки", "Return to note sidebar") } else { lang.text("Перенести под навигацию", "Move below navigation") };
                    menu = menu.item(item(title, Move::Dock(!docked)));
                }
                let owner = desk.clone();
                let vault = source.vault.clone();
                menu.item(item(lang.text("Восстановить порядок вкладок", "Reset tab order"), Move::Reset))
                    .item(PopupMenuItem::new(lang.text("Поменять панели местами во всех окнах", "Swap sidebars in all windows")).on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if vault.ptr_eq(&Arc::downgrade(&s.v)) {
                                let _ = s.swap_sidebars(cx);
                            }
                        });
                    }))
            })
    }
}

pub(super) fn operation(a: &serde_json::Value) -> Result<&str, &'static str> {
    let op = a["operation"].as_str().ok_or("Missing operation")?;
    if a.get("group").is_some() && (!matches!(op, "stack" | "unstack") || a.get("view").is_some()) {
        return Err("group is only for main window stack or unstack");
    }
    let fields: &[&str] = match op {
        "show" | "hide" | "resetWidth" | "resetOrder" | "swapSides" | "stack" | "unstack" | "allProperties" | "noteProperties" => &[],
        "pin" | "unpin" => &["tab", "path"],
        "select" | "dock" | "undock" => &["tab"],
        "resize" => &["width"],
        "splitHeight" => &["navigationPercent"],
        "move" => &["tab", "target"],
        _ => return Err("Unknown panel action"),
    };
    for k in ["tab", "target", "path", "width", "navigationPercent"] {
        if a.get(k).is_some() != fields.contains(&k) {
            return Err("Missing or unrelated panel parameter");
        }
    }

    Ok(op)
}
pub(super) fn width(a: &serde_json::Value) -> Result<u16, &'static str> {
    a["width"]
        .as_u64()
        .filter(|n| (160..=600).contains(n))
        .map(|n| n as u16)
        .ok_or("Expected width 160..600")
}
