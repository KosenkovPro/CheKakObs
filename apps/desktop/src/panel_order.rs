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
#[derive(Clone, Copy)]
enum Move {
    To(&'static str),
    Reset,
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

    fn left_keys(&self) -> Vec<&'static str> {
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
                        self.enabled(&sidebar::command(tab))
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
            self.adjacent_right_tab(current, forward, |tab| self.enabled(&sidebar::command(tab)))
        {
            self.action(sidebar::command(tab), w, cx);
        }
    }

    fn position_tab(&mut self, source: &Drag, change: Move, cx: &mut Context<Self>) {
        if self.v.name().is_none() || !source.vault.ptr_eq(&Arc::downgrade(&self.v)) {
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

    pub(super) fn panel_tab(
        &self,
        element: Stateful<Div>,
        side: Side,
        key: &'static str,
        label: &'static str,
        visible: &[&'static str],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let source = Drag {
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
        element
            .on_drag(source.clone(), |d, _, _, cx| cx.new(|_| d.clone()))
            .drag_over::<Drag>(move |d, drag, _, _| {
                if drag.side == side && drag.key != key {
                    d.bg(accent.opacity(0.25))
                } else {
                    d
                }
            })
            .on_drop(cx.listener(move |s, drag: &Drag, _, cx| {
                if drag.side == side {
                    s.position_tab(drag, Move::To(key), cx)
                }
            }))
            .context_menu(move |mut menu, _, _| {
                let item = |title: &'static str, op: Move| {
                    let desk = desk.clone();
                    let source = source.clone();
                    PopupMenuItem::new(title).on_click(move |_, _, cx| {
                        let _ = desk.update(cx, |s, cx| s.position_tab(&source, op, cx));
                    })
                };
                if let Some(k) = left {
                    menu = menu.item(item("Переместить влево", Move::To(k)))
                }
                if let Some(k) = right {
                    menu = menu.item(item("Переместить вправо", Move::To(k)))
                }
                menu.item(item("Восстановить порядок вкладок", Move::Reset))
            })
    }
}
