type RecentSelection = (std::sync::Weak<()>, Option<(usize, SlotIdentity)>, String);

use super::*;
use crate::picker::QuickTarget;

#[derive(Default)]
pub(crate) struct StartRecent {
    selected: Option<RecentSelection>,
    pub(super) scroll: ScrollHandle,
}

impl Desk {
    pub(crate) fn start_documents(&self) -> impl Iterator<Item = &String> {
        self.recent_documents
            .iter()
            .filter(|path| {
                self.v.contains_note(path)
                    || (self.workspace.canvas && self.v.is_board(path))
                    || (self.workspace.bases && self.v.is_base(path))
                    || self.v.local_media(path).is_some()
            })
            .take(50)
    }

    pub(crate) fn start_selection(&self) -> Option<usize> {
        let (session, slot, path) = self.start_recent.selected.as_ref()?;
        if !session.ptr_eq(&Arc::downgrade(&self.vault_session))
            || *slot != self.start_slot(PaneTarget::Active)
        {
            return None;
        }
        self.start_documents().position(|p| p == path)
    }

    pub(crate) fn move_start_recent(
        &mut self,
        op: &str,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let count = self.start_documents().count();
        if count == 0 {
            return false;
        }
        let last = count - 1;
        let current = self.start_selection();
        let index = match op {
            "select" => {
                let Some(i) = self.start_documents().position(|p| p == path) else {
                    return false;
                };
                i
            }
            "first" => 0,
            "last" => last,
            "moveDown" => current.map_or(0, |i| (i + 1) % count),
            "moveUp" => current.map_or(last, |i| (i + last) % count),
            "pageUp" | "pageDown" => {
                let step = (f32::from(self.start_recent.scroll.bounds().size.height) / 36.).floor()
                    as usize;
                let step = step.saturating_sub(1).max(1);
                if op == "pageUp" {
                    current.unwrap_or(last).saturating_sub(step)
                } else {
                    (current.unwrap_or(0) + step).min(last)
                }
            }
            _ => return false,
        };
        let Some(selected) = self.start_documents().nth(index).cloned() else {
            return false;
        };
        self.start_recent.selected = Some((
            Arc::downgrade(&self.vault_session),
            self.start_slot(PaneTarget::Active),
            selected,
        ));
        // Title, actions and recent-files heading precede the document rows.
        let actions = self.start_commands().count();
        self.start_recent.scroll.scroll_to_item(2 + actions + index);
        self.view_focus.focus(w, cx);
        cx.notify();
        true
    }

    pub(crate) fn clear_start_selection(&mut self, cx: &mut Context<Self>) {
        self.start_recent.selected = None;
        cx.notify();
    }

    pub(crate) fn start_scroll(&self) -> &ScrollHandle {
        &self.start_recent.scroll
    }

    pub(crate) fn start_recent_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(
            e.keystroke.key.as_str(),
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" | "enter" | "escape" | "right"
        ) || !self.view_focus.is_focused(w)
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.v.name().is_none()
            || self.selected_link(false).is_some()
            || (self.empty_index().is_none()
                && (!self.tabs.is_empty() || self.special_view() || self.graph.is_some()))
        {
            return false;
        }
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let menu = key == "right" && !m.modified() && self.workspace.quick_switcher;
        if key == "enter" || menu {
            let Some(path) = self
                .start_selection()
                .and_then(|i| self.start_documents().nth(i))
                .cloned()
            else {
                return false;
            };
            if !e.is_held {
                self.open_start_recent(
                    &path,
                    if menu {
                        QuickTarget::FileMenu
                    } else {
                        QuickTarget::from_modifiers(m)
                    },
                    w,
                    cx,
                );
            }
            return true;
        }
        if m.control || m.platform || m.alt || m.shift {
            return false;
        }
        let op = match key {
            "up" => "moveUp",
            "down" => "moveDown",
            "home" => "first",
            "end" => "last",
            "pageup" => "pageUp",
            "pagedown" => "pageDown",
            "escape" if self.start_selection().is_some() => {
                self.clear_start_selection(cx);
                return true;
            }
            _ => return false,
        };
        self.move_start_recent(op, "", w, cx)
    }

    pub(crate) fn open_start_recent(
        &mut self,
        path: &str,
        target: QuickTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let lang = self.appearance.language;
        let result = if !self.start_documents().any(|entry| entry == path) {
            Err(lang
                .text("Список недавних файлов изменился", "Recent files changed")
                .to_owned())
        } else if target == QuickTarget::FileMenu {
            return self.window_file_menu(path, None, w, cx);
        } else if target == QuickTarget::Views {
            self.quick_views(path, false, w, cx)
        } else if target == QuickTarget::Tab {
            self.quick_document_tab(path, w, cx)
        } else if !self.v.contains_note(path) {
            if let Some(down) = target.split_direction() {
                self.quick_file_split(path, down, w, cx)
            } else {
                self.open_quick_file(path, target == QuickTarget::Window, w, cx)
            }
        } else {
            match target {
                QuickTarget::FileMenu | QuickTarget::Views | QuickTarget::Tab => unreachable!(),
                QuickTarget::Current => {
                    self.action(Cmd::Open(path.to_owned()), w, cx);
                    Ok(())
                }
                QuickTarget::Right => self.note_to_right(path, w, cx),
                QuickTarget::Down => self.note_in_split(path, true, w, cx),
                QuickTarget::Window => self.quick_note_window(path, w, cx),
            }
        };
        let ok = result.is_ok();
        if let Err(message) = result {
            self.status = message;
        }
        cx.notify();
        ok
    }
}
