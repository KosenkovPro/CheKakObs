use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};

#[derive(Clone)]
pub(crate) struct ConflictTarget {
    id: EntityId,
    source_closed: bool,
    path: String,
    revision: String,
    window: Option<AnyWindowHandle>,
    vault: std::sync::Weak<()>,
}

impl ConflictTarget {
    pub(crate) fn label(&self, lang: vault::UiLanguage) -> &'static str {
        if self.source_closed {
            lang.text("Вернуть редактор и сравнить", "Restore editor and compare")
        } else {
            lang.text("Сравнить версии", "Compare versions")
        }
    }

    pub(crate) fn visible_in_window(&self, desk: &Desk, window: AnyWindowHandle) -> bool {
        self.in_window(window)
            || desk
                .window_rows
                .get(&window.window_id())
                .is_some_and(|row| row.links.values().any(|link| link.source == self.id))
    }

    pub(crate) fn in_window(&self, window: AnyWindowHandle) -> bool {
        self.window == Some(window)
    }
}

impl Desk {
    pub(crate) fn open_conflict_target(&self, id: EntityId) -> Option<ConflictTarget> {
        self.link_source(id)
            .filter(|t| !t.opening && t.conflict.is_some())
            .map(|t| self.conflict_target(t))
    }

    pub(crate) fn conflict_target(&self, t: &Tab) -> ConflictTarget {
        ConflictTarget {
            id: t.e.entity_id(),
            source_closed: self.linked_sources.contains_key(&t.e.entity_id()),
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            window: t.popout,
            vault: Arc::downgrade(&self.vault_session),
        }
    }

    /// Menu entries can outlive a tab transfer, a reload, or even a vault change.
    /// Always load the latest local buffer only after checking its owner.
    pub(crate) fn inspect_conflict(
        &mut self,
        target: &ConflictTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let lang = self.appearance.language;
        if self.review.is_some() {
            return false;
        }
        if self.mcp_dialog_open()
            || cx.has_active_drag()
            || self.q.read(cx).is_composing()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            self.status = lang
                .text(
                    "Завершите текущую операцию перед сравнением",
                    "Finish the current operation before comparing",
                )
                .into();
            cx.notify();
            return false;
        }
        if !target.vault.ptr_eq(&Arc::downgrade(&self.vault_session))
            || target.source_closed != self.linked_sources.contains_key(&target.id)
            || !self.link_source(target.id).is_some_and(|t| {
                t.e.entity_id() == target.id
                    && t.n.path == target.path
                    && t.n.rev == target.revision
                    && t.popout == target.window
                    && !t.opening
                    && t.conflict.is_some()
            })
        {
            self.status = lang
                .text("Список конфликтов изменился", "Conflict list changed")
                .into();
            cx.notify();
            return false;
        }
        if target.source_closed {
            // Normal opening reads the source first, which cannot work for
            // deleted files. Promote the retained entity only on explicit
            // recovery. Never manufacture a second writer or save its bytes.
            let Some(tab) = self.linked_sources.get(&target.id) else {
                return false;
            };
            if tab.e.read(cx).is_composing()
                || tab.e.read(cx).committed_text() != tab.n.text.as_str()
                // An external read failure creates a recovery draft even for
                // a clean parked editor. Move it with the editor. Action::Show
                // verifies the bytes again, including a missing/damaged draft.
                || tab.popout.is_some()
                || self.tabs.iter().any(|other| other.n.path == target.path)
                || self.pending_save.as_ref().is_some_and(|p| p.contains(target.id))
                || self.move_progress.is_some()
                || !self.v.changed(&target.path, &target.revision)
            {
                self.status = lang
                    .text("Обновите список конфликтов", "Refresh the conflict list")
                    .into();
                cx.notify();
                return false;
            }
            if !self.guard_file_edit(cx) {
                return false;
            }
            let Some(mut tab) = self.linked_sources.remove(&target.id) else {
                return false;
            };
            tab.reading = false;
            tab.outline.clear_restore();
            self.sweep.pending.remove(&target.id);
            self.tabs.push(tab);
            self.open(target.path.clone(), w, cx);
        }
        self.review_action(Action::Show(target.id), w, cx);
        self.review.as_ref().is_some_and(|r| r.id == target.id)
    }

    pub(crate) fn conflict_chooser<'a>(
        &self,
        tabs: impl Iterator<Item = &'a Tab>,
        open: impl Fn(&ConflictTarget, &mut Window, &mut App) + Clone + 'static,
    ) -> Option<AnyElement> {
        if self.review.is_some() {
            return None;
        }
        let targets: Vec<_> = tabs
            .filter(|t| t.conflict.is_some())
            .map(|t| self.conflict_target(t))
            .collect();
        if targets.len() < 2 {
            return None;
        }
        let lang = self.appearance.language;
        let label = format!(
            "{} · {} ▾",
            lang.text("Конфликты", "Conflicts"),
            targets.len()
        );
        Some(
            Button::new("choose-conflict")
                .ghost()
                .label(label)
                .tooltip(lang.text("Выбрать заметку для сравнения", "Choose a note to compare"))
                .dropdown_menu(move |mut menu, _, _| {
                    for target in &targets {
                        let open = open.clone();
                        let entry = target.clone();
                        let label = if target.source_closed {
                            format!("{} · {}", target.path, target.label(lang))
                        } else if target.window.is_some() {
                            format!(
                                "{} · {}",
                                target.path,
                                lang.text("Отдельное окно", "Separate window")
                            )
                        } else {
                            target.path.clone()
                        };
                        menu = menu.item(
                            PopupMenuItem::new(label).on_click(move |_, w, cx| open(&entry, w, cx)),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }
}
