use super::*;
use gpui_component::menu::PopupMenu;

impl Hit {
    pub(crate) fn reference_path<'a>(&'a self, desk: &Desk) -> Option<&'a str> {
        match &self.pick {
            Pick::Note(path) | Pick::File(path) => Some(path.as_str()),
            Pick::Blank(_) => self.linked_path.as_deref(),
            Pick::Current => self.video_path.as_deref(),
            _ => None,
        }
        .filter(|path| desk.v.document_kind_at(path).is_some())
    }

    // Full link ambiguity checks scan the vault. Run them only for the chosen
    // target when copying, never once per view during enumeration.
    pub(super) fn copy_formats(&self, desk: &Desk) -> Vec<&'static str> {
        let Some(path) = self.reference_path(desk) else {
            return Vec::new();
        };
        let mut formats = vec!["path", "absolute"];
        if !path.contains(['#', '|', '[', ']', '\r', '\n']) {
            formats.extend(["link", "wiki", "markdown"]);
        }
        if desk.v.document_uri(path, false).is_some() {
            formats.push("uri");
        }
        if desk.v.document_uri(path, true).is_some() {
            formats.push("obsidianUri");
        }
        formats
    }
}

impl Desk {
    fn checked_tab_path(&self, hit: &Hit, cx: &App) -> Result<String, &'static str> {
        Views::guard_tabs(self, cx)?;
        self.open_tab_hits()
            .into_iter()
            .find(|h| h.same(hit) && h.linked_path == hit.linked_path)
            .ok_or("View changed")?
            .reference_path(self)
            .map(str::to_owned)
            .ok_or("Choose an available document or local media view")
    }

    pub(crate) fn reveal_tab_file(
        &mut self,
        hit: &Hit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        let path = self.checked_tab_path(hit, cx)?;
        if !self.workspace.files_enabled
            || self.picker.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.mark_edit.is_some()
            || self.q.read(cx).is_composing()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return Err("Enable Files and finish editing or composing first");
        }
        if !self.try_reveal_tree_path(path.clone(), w, cx) {
            return Err("Cannot reveal this document");
        }
        self.tree_focus.focus(w, cx);
        cx.notify();
        Ok(path)
    }

    pub(crate) fn copy_tab_reference(
        &mut self,
        hit: &Hit,
        format: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let path = self.checked_tab_path(hit, cx)?;
        let path = path.as_str();
        let copied = match format {
            "path" | "link" => self.try_copy_note_reference(path, format == "link", cx),
            "uri" | "obsidianUri" => self.try_copy_uri(path, format == "obsidianUri", cx),
            "absolute" | "wiki" | "markdown" => {
                let mode =
                    crate::tree_menu::TreeCopy::parse(Some(format), self.workspace.links.markdown)?;
                self.copy_tree_entries(&[path], mode, cx)
            }
            _ => return Err("Unknown reference format"),
        };
        cx.notify();
        copied
            .then_some(())
            .ok_or("Cannot create this document reference")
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
        let menu = Self::compare_tab_item(menu, &desk, &hit, cx);
        let menu = Self::pin_menu_item(menu, desk.clone(), hit.clone(), cx);
        let menu = Views::move_menu(menu, &desk, &hit, w, cx);
        let menu = Self::reference_items(menu.separator(), &desk, &hit, None, w, cx);
        let target = hit.clone();
        let owner = desk.clone();
        let menu = menu.separator().item(
            PopupMenuItem::new(lang.text("Ещё действия с заметкой…", "More note actions…"))
                .on_click(move |_, w, cx| {
                    owner.update(cx, |s, cx| {
                        let _ = s.open_note_actions(&target, w, cx);
                    });
                }),
        );
        Self::close_tab_item(menu, desk, hit, cx)
    }

    pub(crate) fn open_note_actions(
        &mut self,
        target: &Hit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        Views::guard_tabs(self, cx)?;
        if !matches!(target.pick, Pick::Note(_))
            || target.main_group(self).is_none()
            || !self.tab_still_open(target)
        {
            return Err("Choose a current main note tab");
        }
        let editor = target.editor.ok_or("Missing note editor")?;
        self.jump_open_tab(target.clone(), w, cx);
        if self.selected_link(false).is_some()
            || !self
                .visible_note()
                .is_some_and(|t| t.e.entity_id() == editor)
            || !target
                .group
                .as_ref()
                .is_some_and(|g| g.ptr_eq(&Arc::downgrade(&self.main_links[0].group)))
            || self.mcp_dialog_open()
        {
            return Err("Unable to activate the requested note. Refresh desktop_views");
        }
        self.tab_menu = true;
        cx.notify();
        Ok(())
    }

    fn compare_tab_item(menu: PopupMenu, desk: &Entity<Desk>, hit: &Hit, cx: &App) -> PopupMenu {
        let d = desk.read(cx);
        let Some(target) = hit.editor.and_then(|id| d.open_conflict_target(id)) else {
            return menu;
        };
        let label = target.label(d.appearance.language);
        let expected = hit.clone();
        let open = desk.clone();
        menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
            open.update(cx, |s, cx| {
                if s.open_tab_hits().iter().any(|h| h.same(&expected)) {
                    s.inspect_conflict(&target, w, cx);
                }
            });
        }))
        .separator()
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
        let menu = Self::compare_tab_item(menu, &desk, &hit, cx);
        let menu = Self::pin_menu_item(menu, desk.clone(), hit.clone(), cx);
        let mut menu = Views::move_menu(menu, &desk, &hit, w, cx);
        if hit.linked_path.is_some() {
            menu = Self::reference_items(menu.separator(), &desk, &hit, None, w, cx);
        }
        Self::close_tab_item(menu.separator(), desk, hit, cx)
    }

    pub(crate) fn detached_document_menu(
        menu: PopupMenu,
        owner: &WeakEntity<Desk>,
        window: AnyWindowHandle,
        editor: EntityId,
        parent: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(desk) = owner.upgrade() else {
            return menu;
        };
        let Some(hit) = desk.read(cx).open_tab_hits().into_iter().find(|h| {
            h.place == Place::Detached(window) && h.editor == Some(editor)
                && matches!(&h.pick, Pick::File(path) if desk.read(cx).v.document_kind_at(path).is_some())
        }) else { return menu };
        Self::reference_items(menu, &desk, &hit, Some(parent), w, cx)
    }

    pub(super) fn reference_items(
        mut menu: PopupMenu,
        desk: &Entity<Desk>,
        hit: &Hit,
        parent: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let lang = desk.read(cx).appearance.language;
        let formats = hit.copy_formats(desk.read(cx));
        if formats.is_empty() {
            return menu;
        }
        if desk.read(cx).workspace.files_enabled {
            let desk = desk.clone();
            let hit = hit.clone();
            menu = menu.item(
                PopupMenuItem::new(
                    lang.text("Показать в дереве файлов", "Reveal in file explorer"),
                )
                .on_click(move |_, w, cx| {
                    let reveal = |w: &mut Window, cx: &mut App| {
                        desk.update(cx, |d, cx| {
                            if d.reveal_tab_file(&hit, w, cx).is_ok() && parent.is_some() {
                                w.activate_window();
                            }
                        });
                    };
                    if let Some(parent) = parent {
                        let _ = parent.update(cx, |_, main, cx| reveal(main, cx));
                    } else {
                        reveal(w, cx);
                    }
                }),
            );
        }
        let desk = desk.clone();
        let hit = hit.clone();
        let file = matches!(hit.pick, Pick::File(_));
        let item = move |format: &'static str, label: &'static str| {
            let desk = desk.clone();
            let hit = hit.clone();
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                desk.update(cx, |s, cx| {
                    let _ = s.copy_tab_reference(&hit, format, cx);
                });
            })
        };
        if formats.contains(&"link") {
            menu = menu.item(item(
                "link",
                if file {
                    lang.text("Копировать ссылку на документ", "Copy document link")
                } else {
                    lang.text("Копировать ссылку на заметку", "Copy note link")
                },
            ));
        }
        menu.submenu(
            lang.text("Копировать как…", "Copy as…"),
            w,
            cx,
            move |mut sub, _, _| {
                for (format, label) in [
                    ("wiki", lang.text("Вики-ссылка", "Wikilink")),
                    ("markdown", lang.text("Ссылка Markdown", "Markdown link")),
                    (
                        "path",
                        lang.text("Путь от корня хранилища", "Vault-relative path"),
                    ),
                    ("absolute", lang.text("Полный путь", "Absolute path")),
                    ("uri", lang.text("URI CheKakObs", "CheKakObs URI")),
                    ("obsidianUri", lang.text("URI Obsidian", "Obsidian URI")),
                ] {
                    if !formats.contains(&format) {
                        continue;
                    }
                    sub = sub.item(item(format, label));
                }
                sub
            },
        )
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
