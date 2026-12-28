use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};

#[derive(Clone)]
pub(crate) struct ConflictTarget {
    id: EntityId,
    path: String,
    revision: String,
    window: Option<AnyWindowHandle>,
    vault: std::sync::Weak<()>,
}

impl ConflictTarget {
    pub(crate) fn in_window(&self, window: AnyWindowHandle) -> bool {
        self.window == Some(window)
    }
}

impl Desk {
    pub(crate) fn conflict_target(&self, t: &Tab) -> ConflictTarget {
        ConflictTarget {
            id: t.e.entity_id(),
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
            || !self.tabs.iter().any(|t| {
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
                        let label = if target.window.is_some() {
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
