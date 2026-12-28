use super::*;
use gpui_component::menu::PopupMenu;

impl Desk {
    pub(crate) fn copy_tab_reference(
        &mut self,
        hit: &Hit,
        format: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        Views::guard_tabs(self, cx)?;
        let current = self
            .open_tab_hits()
            .into_iter()
            .find(|h| h.same(hit) && h.linked_path == hit.linked_path)
            .ok_or("View changed")?;
        let path = match &current.pick {
            Pick::Note(path) => Some(path.as_str()),
            Pick::Blank(_) => current.linked_path.as_deref(),
            _ => None,
        }
        .filter(|path| self.v.contains_note(path))
        .ok_or("Choose an available note or linked note")?;
        let copied = match format {
            "path" | "link" => self.try_copy_note_reference(path, format == "link", cx),
            "uri" | "obsidianUri" => self.try_copy_uri(path, format == "obsidianUri", cx),
            _ => return Err("Unknown reference format"),
        };
        cx.notify();
        copied
            .then_some(())
            .ok_or("Cannot create this note reference")
    }

    pub(crate) fn note_tab_menu(
        menu: PopupMenu,
        owner: &WeakEntity<Desk>,
        group: &std::sync::Weak<()>,
        path: &str,
        editor: EntityId,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(desk) = owner.upgrade() else {
            return menu;
        };
        let Some(hit) = desk.read(cx).open_tab_hits().into_iter().find(|h| {
            matches!(h.place, Place::Main(_))
                && h.editor == Some(editor)
                && matches!(&h.pick,Pick::Note(p) if p==path)
                && h.group.as_ref().is_some_and(|id| id.ptr_eq(group))
        }) else {
            return menu;
        };
        let lang = desk.read(cx).appearance.language;
        let target = desk.read(cx).tabs.iter()
            .find(|t| t.e.entity_id() == editor && t.conflict.is_some())
            .map(|t| desk.read(cx).conflict_target(t));
        let menu = if let Some(target) = target {
            let open = desk.clone();
            menu.item(PopupMenuItem::new(lang.text("Сравнить версии", "Compare versions"))
                .on_click(move |_,w,cx| {
                    open.update(cx, |s,cx| { s.inspect_conflict(&target,w,cx); });
                })).separator()
        } else { menu };
        let menu = Self::pin_menu_item(menu, desk.clone(), hit.clone(), cx);
        let menu = Views::move_menu(menu, &desk, &hit, w, cx);
        let menu = Self::reference_items(menu.separator(), &desk, &hit, cx);
        let target = hit.clone();
        let owner = desk.clone();
        let menu = menu.separator().item(
            PopupMenuItem::new(lang.text("Ещё действия с заметкой…", "More note actions…"))
                .on_click(move |_, w, cx| {
                    owner.update(cx, |s, cx| {
                        if Views::guard_tabs(s, cx).is_err() || !s.tab_still_open(&target) {
                            return;
                        }
                        s.jump_open_tab(target.clone(), w, cx);
                        if s.visible_note().is_some_and(|t| t.e.entity_id() == editor)
                            && target
                                .group
                                .as_ref()
                                .is_some_and(|g| g.ptr_eq(&Arc::downgrade(&s.main_links[0].group)))
                            && !s.mcp_dialog_open()
                        {
                            s.tab_menu = true;
                            cx.notify();
                        }
                    });
                }),
        );
        Self::close_tab_item(menu, desk, hit, cx)
    }

    pub(crate) fn blank_tab_menu(
        menu: PopupMenu,
        owner: &WeakEntity<Desk>,
        index: usize,
        slot: &SlotIdentity,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(desk) = owner.upgrade() else {
            return menu;
        };
        let Some(hit) = desk.read(cx).open_tab_hits().into_iter().find(|h| {
            matches!(h.place, Place::Main(_))
                && h.pick == Pick::Blank(index)
                && h.slot.as_ref() == Some(slot)
        }) else {
            return menu;
        };
        let menu = Self::pin_menu_item(menu, desk.clone(), hit.clone(), cx);
        let mut menu = Views::move_menu(menu, &desk, &hit, w, cx);
        if hit.linked_path.is_some() {
            menu = Self::reference_items(menu.separator(), &desk, &hit, cx);
        }
        Self::close_tab_item(menu.separator(), desk, hit, cx)
    }

    fn reference_items(mut menu: PopupMenu, desk: &Entity<Desk>, hit: &Hit, cx: &App) -> PopupMenu {
        let lang = desk.read(cx).appearance.language;
        for (format, label) in [
            (
                "link",
                lang.text("Копировать ссылку на заметку", "Copy note link"),
            ),
            (
                "path",
                lang.text(
                    "Копировать путь от корня хранилища",
                    "Copy vault-relative path",
                ),
            ),
            (
                "uri",
                lang.text("Копировать URI CheKakObs", "Copy CheKakObs URI"),
            ),
            (
                "obsidianUri",
                lang.text("Копировать URI Obsidian", "Copy Obsidian URI"),
            ),
        ] {
            let desk = desk.clone();
            let hit = hit.clone();
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                desk.update(cx, |s, cx| {
                    let _ = s.copy_tab_reference(&hit, format, cx);
                });
            }));
        }
        menu
    }

    pub(super) fn close_tab_item(
        menu: PopupMenu,
        desk: Entity<Desk>,
        hit: Hit,
        cx: &App,
    ) -> PopupMenu {
        let lang = desk.read(cx).appearance.language;
        let menu = Self::neighbor_items(menu, &desk, &hit, cx);
        menu.item(
            PopupMenuItem::new(lang.text("Закрыть вкладку", "Close tab")).on_click(
                move |_, w, cx| {
                    desk.update(cx, |s, cx| {
                        if s.open_tab_hits()
                            .iter()
                            .any(|h| h.same(&hit) && h.pinned == hit.pinned)
                            && let Some(role) = hit.main_group(s)
                        {
                            if let Err(message) = s.close_main_view(role, hit.pick.clone(), w, cx) {
                                s.status = message.into();
                            }
                            cx.notify();
                        }
                    });
                },
            ),
        )
    }
}
