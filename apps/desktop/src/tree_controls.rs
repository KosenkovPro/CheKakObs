use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};
use vault::TreeOrder;

impl Desk {
    pub(super) fn tree_sort_menu(&self, desk: WeakEntity<Desk>) -> impl IntoElement {
        let lang = self.appearance.language;
        use TreeOrder::*;
        Button::new("tree-sort")
            .ghost()
            .compact()
            .w(px(28.))
            .child(self.glyph(Icon::SortFiles, 17.))
            .tooltip(lang.text("Сортировка файлов", "Sort files"))
            .accessibility_label(lang.text("Сортировка файлов", "Sort files"))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, cx| {
                let Some(owner) = desk.upgrade() else {
                    return menu;
                };
                let state = owner.read(cx);
                let current = state.workspace.tree_order.unwrap_or_default();
                let source = Arc::downgrade(&state.v);
                for (order, title) in [
                    (Name, lang.text("Имя · А–Я", "Name · A to Z")),
                    (Reverse, lang.text("Имя · Я–А", "Name · Z to A")),
                    (
                        ModifiedNewest,
                        lang.text("Изменены · сначала новые", "Modified · Newest first"),
                    ),
                    (
                        ModifiedOldest,
                        lang.text("Изменены · сначала старые", "Modified · Oldest first"),
                    ),
                    (
                        CreatedNewest,
                        lang.text("Созданы · сначала новые", "Created · Newest first"),
                    ),
                    (
                        CreatedOldest,
                        lang.text("Созданы · сначала старые", "Created · Oldest first"),
                    ),
                ] {
                    let desk = desk.clone();
                    let source = source.clone();
                    menu = menu.item(
                        PopupMenuItem::new(title)
                            .checked(order == current)
                            .on_click(move |_, _, cx| {
                                let _ = desk.update(cx, |s, cx| {
                                    if source.ptr_eq(&Arc::downgrade(&s.v)) {
                                        s.set_tree_order(order, cx);
                                    }
                                });
                            }),
                    );
                }
                let show = state.workspace.show_other_files;
                let toggle = desk.clone();
                let tree = source.clone();
                menu = menu.item(
                    PopupMenuItem::new(
                        lang.text("Показывать все расширения", "Show all file extensions"),
                    )
                    .checked(show)
                    .on_click(move |_, _, cx| {
                        let _ = toggle.update(cx, |s, cx| {
                            if tree.ptr_eq(&Arc::downgrade(&s.v))
                                && s.workspace.show_other_files == show
                            {
                                s.set_other_files(!show, cx);
                            }
                        });
                    }),
                );
                let follow = state.workspace.follow_active_file;
                let desk = desk.clone();
                menu.item(
                    PopupMenuItem::new(lang.text(
                        "Показывать активный файл автоматически",
                        "Auto-reveal active file",
                    ))
                    .checked(follow)
                    .on_click(move |_, _, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            if source.ptr_eq(&Arc::downgrade(&s.v))
                                && s.workspace.follow_active_file == follow
                            {
                                s.set_follow_file(!follow, cx);
                            }
                        });
                    }),
                )
            })
    }

    pub(super) fn follow_file_button(&self, desk: WeakEntity<Desk>) -> impl IntoElement {
        let lang = self.appearance.language;
        let follow = self.workspace.follow_active_file;
        let title = if follow {
            lang.text(
                "Отключить автопоказ активного файла",
                "Disable auto-reveal active file",
            )
        } else {
            lang.text(
                "Включить автопоказ активного файла",
                "Enable auto-reveal active file",
            )
        };
        let source = Arc::downgrade(&self.v);
        let hover = self.chrome_hover();
        div()
            .id("explorer-auto-reveal")
            .role(Role::Button)
            .aria_label(title)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .rounded_md()
            .when(follow, |b| b.bg(self.selected()).text_color(self.accent()))
            .hover(move |d| d.bg(hover))
            .child(self.glyph(Icon::FollowFile, 17.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(move |_, _, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if source.ptr_eq(&Arc::downgrade(&s.v))
                        && s.workspace.follow_active_file == follow
                    {
                        s.set_follow_file(!follow, cx);
                    }
                });
            })
    }

    pub(super) fn tree_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let sort = self.tree_sort_menu(cx.weak_entity());
        let root_target = !crate::vault_menu::Profile::resolve(self).visible;
        let accent = self.accent();
        div()
            .id("file-explorer-tools")
            .when(root_target, |bar| {
                let label = lang.text(
                    "Перетащите сюда для переноса в корень",
                    "Drop here to move to vault root",
                );
                bar.aria_label(label)
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .drag_over::<tree_selection::FileDrag>(move |bar, _, _, _| {
                        bar.bg(accent.opacity(0.25))
                    })
                    .on_drop(cx.listener(|s, drag: &tree_selection::FileDrag, w, cx| {
                        s.drop_tree(drag, "", w, cx);
                    }))
            })
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .flex_wrap()
            .px_1()
            .child(self.tool(80060, Icon::New, Cmd::New, cx))
            .child(self.tool(80061, Icon::FolderPlus, Cmd::NewFolder, cx))
            .child(sort)
            .child(self.follow_file_button(cx.weak_entity()))
            .child(
                Button::new("tree-reveal")
                    .ghost()
                    .compact()
                    .w(px(28.))
                    .child(self.glyph(Icon::LocateFile, 17.))
                    .tooltip(lang.text("Показать активный файл", "Reveal active file"))
                    .accessibility_label(lang.text("Показать активный файл", "Reveal active file"))
                    .on_click(cx.listener(|s, _, w, cx| s.reveal_current(w, cx))),
            )
            .children(
                [
                    (
                        true,
                        Icon::FoldFolders,
                        lang.text("Свернуть все папки", "Collapse all folders"),
                    ),
                    (
                        false,
                        Icon::UnfoldFolders,
                        lang.text("Развернуть все папки", "Expand all folders"),
                    ),
                ]
                .into_iter()
                .map(|(fold, icon, title)| {
                    Button::new(title)
                        .ghost()
                        .compact()
                        .w(px(28.))
                        .child(self.glyph(icon, 17.))
                        .tooltip(title)
                        .accessibility_label(title)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.fold_tree(fold, cx);
                        }))
                }),
            )
    }

    pub(super) fn set_follow_file(&mut self, enabled: bool, cx: &mut Context<Self>) -> bool {
        if enabled == self.workspace.follow_active_file {
            return true;
        }
        let mut next = self.workspace.clone();
        next.follow_active_file = enabled;
        if let Err(e) = self.v.save_workspace(&self.workspace, &next) {
            self.status = e;
            cx.notify();
            return false;
        }
        self.workspace = next;
        self.followed_file = None;
        cx.notify();
        true
    }

    // Follow transitions only. Manual folding and scrolling last until the
    // next document change. Never park search or move focus out of an editor.
    pub(super) fn follow_tree_file(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !self.workspace.follow_active_file || !self.workspace.files_enabled {
            self.followed_file = None;
            return;
        }
        let Some(path) = self.active_tree_path() else {
            self.followed_file = None;
            return;
        };
        if self.followed_file.as_deref() == Some(path) {
            return;
        }
        if !self.left
            || self.bookmarks
            || self.main_search_visible(w, cx)
            || !self.term.is_empty()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || self.tree_focus.is_focused(w)
            || !self.selection.files.is_empty()
        {
            return;
        }
        let path = path.to_owned();
        let before = self.collapsed.len();
        if self.v.expand_tree_path(&path, &mut self.collapsed).is_err() {
            return;
        }
        self.followed_file = Some(path.clone());
        self.tree_cursor = Some(path.clone());
        if before == self.collapsed.len()
            && let Some(index) = self.paths.iter().position(|p| p == &path)
        {
            self.tree_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        } else {
            self.refresh_at(self.v.clone(), Some(path), cx);
        }
    }

    pub(super) fn set_other_files(&mut self, show: bool, cx: &mut Context<Self>) -> bool {
        if show == self.workspace.show_other_files {
            return true;
        }
        let mut next = self.workspace.clone();
        next.show_other_files = show;
        if let Err(message) = self.v.save_workspace(&self.workspace, &next) {
            self.status = message;
            cx.notify();
            return false;
        }
        self.workspace = next;
        if !show {
            self.tree_cursor.take_if(|p| self.v.is_other_file(p));
            self.selection.hide_other_files(&self.v);
        }
        self.tree_cache = None;
        self.refresh_at(self.v.clone(), self.tree_cursor.clone(), cx);
        true
    }

    pub(super) fn set_tree_order(&mut self, order: TreeOrder, cx: &mut Context<Self>) -> bool {
        if self.workspace.tree_order.unwrap_or_default() == order {
            return true;
        }
        let mut next = self.workspace.clone();
        next.tree_order = (order != TreeOrder::Name).then_some(order);
        if let Err(e) = self.v.save_workspace(&self.workspace, &next) {
            self.status = e;
            cx.notify();
            return false;
        }
        self.workspace = next;
        self.refresh_tree_order(cx);
        true
    }

    pub(super) fn refresh_tree_order(&mut self, cx: &mut Context<Self>) {
        self.tree_cache = None;
        self.refresh_at(
            self.v.clone(),
            self.tree_cursor
                .clone()
                .or_else(|| self.active_tree_path().map(str::to_owned)),
            cx,
        );
    }

    pub(super) fn keep_manual_tree_position(&mut self) {
        if self.workspace.follow_active_file {
            self.followed_file = self.active_tree_path().map(str::to_owned);
        }
    }

    pub(super) fn fold_tree(&mut self, fold: bool, cx: &mut Context<Self>) {
        self.keep_manual_tree_position();
        self.collapsed.clear();
        if fold {
            self.collapsed.clone_from(self.v.all_folder_paths());
        }
        self.tree_cursor = None;
        self.selection = Default::default();
        self.refresh(cx);
    }

    pub(super) fn tree_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        let m = k.modifiers;
        if !self.tree_focus.is_focused(w)
            || !self.term.is_empty()
            || self.search_open
            || self.bookmarks
            || !self.left
        {
            return false;
        }
        if self.paths.is_empty() {
            if k.key == "escape" && !m.alt && !m.control && !m.platform {
                if !e.is_held {
                    self.focus_document(w, cx);
                }
                return true;
            }
            return false;
        }
        if k.key == "delete" && !m.alt && !m.control && !m.platform && !m.shift {
            if !e.is_held
                && !self.mcp_dialog_open()
                && !self.jump_busy(cx)
                && !cx.has_active_drag()
                && let Some(path) = crate::tree_menu::delete_target(
                    &self.selection.files,
                    self.tree_cursor.as_deref(),
                    &self.paths,
                )
                .map(str::to_owned)
                && tree_selection::selectable(&self.v, &path, &self.collapsed)
            {
                let result = if self.v.contains_note(&path) {
                    self.tree_note_action(&path, Cmd::Delete, w, cx)
                } else {
                    self.request_attachment(&path, false, cx)
                };
                if result.is_err() {
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Удаление недоступно. Проверьте тип файла и открытые вкладки",
                            "Cannot remove this file. Check its type and open tabs",
                        )
                        .into();
                    cx.notify();
                }
            }
            return true;
        }
        if k.key == "enter" && m.alt && !m.control && !m.platform && !m.shift {
            let Some(path) = self
                .tree_cursor
                .as_deref()
                .or_else(|| self.active_tree_path())
                .filter(|p| {
                    self.paths.iter().any(|r| r == p)
                        && tree_selection::selectable(&self.v, p, &self.collapsed)
                })
                .map(str::to_owned)
            else {
                return false;
            };
            if !e.is_held {
                self.reveal_tree_entry_in_system(&path, cx);
            }
            return true;
        }
        if k.key == "enter" && m.secondary(cx) && (m.alt || !m.shift) {
            let path = self
                .tree_cursor
                .as_deref()
                .or_else(|| self.active_tree_path())
                .filter(|p| {
                    (self.v.contains_note(p) || m.alt && self.can_split_quick_file(p))
                        && self.paths.iter().any(|r| r == p)
                })
                .map(str::to_owned);
            let Some(path) = path else { return false };
            if !e.is_held {
                let result = if m.alt {
                    self.split_document(&path, m.shift, w, cx)
                } else {
                    self.new_note_tab(path, w, cx)
                };
                match result {
                    Ok(()) => self.selection = Default::default(),
                    Err(message) => self.status = message,
                }
                cx.notify();
            }
            return true;
        }
        if m.alt || ((m.control || m.platform) && !m.secondary(cx)) {
            return false;
        }
        if m.secondary(cx) && k.key == "space" {
            if !e.is_held
                && let Some(path) = self
                    .tree_cursor
                    .clone()
                    .or_else(|| self.active_tree_path().map(str::to_owned))
                    .filter(|p| self.paths.contains(p))
                    .or_else(|| self.paths.first().cloned())
            {
                self.tree_cursor = Some(path.clone());
                self.click_tree_file(&path, m, cx);
            }
            return true;
        }
        if m.secondary(cx) && !tree_selection::vertical_key(&k.key) {
            let cmd = match k.key.as_str() {
                "a" if !m.shift => Cmd::SelectTreeFiles,
                "c" if m.shift => Cmd::CopyTreeLinks,
                "c" => Cmd::CopyTreePaths,
                _ => return false,
            };
            if !e.is_held {
                if self.enabled(&cmd) {
                    self.action(cmd, w, cx)
                } else if matches!(cmd, Cmd::CopyTreePaths | Cmd::CopyTreeLinks)
                    && self.selection.files.is_empty()
                {
                    if let Some(path) = self
                        .tree_cursor
                        .clone()
                        .or_else(|| self.active_tree_path().map(str::to_owned))
                        && self.paths.contains(&path)
                        && (self.v.visible_file(&path, &self.collapsed)
                            || (!m.shift
                                && self.workspace.show_other_files
                                && self.v.is_other_file(&path)))
                    {
                        self.copy_tree_files(&[&path], m.shift, cx)
                    }
                } else {
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Для ссылок выберите файлы без папок",
                            "Select files without folders to copy links",
                        )
                        .into();
                    cx.notify()
                }
            }
            return true;
        }
        if k.key == "enter"
            && !m.shift
            && let Some(path) = self
                .selection
                .group_target(&self.paths, self.tree_cursor.as_deref())
        {
            if !e.is_held {
                let paths = self.selection.files.clone();
                let rows = self.paths.clone();
                let ready = self.tree_cache.as_ref().is_some_and(|cache| {
                    cache.order == self.workspace.tree_order.unwrap_or_default()
                        && cache.matches(&self.v, &self.collapsed)
                        && std::rc::Rc::ptr_eq(&cache.paths, &rows)
                });
                let path = path.to_owned();
                if ready
                    && self.send_explorer_notes(
                        &paths,
                        &path,
                        w.window_handle(),
                        tree_selection::NoteOrder::Local(&rows),
                        w,
                        cx,
                    )
                {
                    self.selection = Default::default();
                } else {
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Не удалось открыть группу. Выберите заметки, не занятые в другом окне",
                            "Could not open the group. Select notes not in another window",
                        )
                        .into();
                }
                cx.notify();
            }
            return true;
        }
        if let Some(nav) = tree_selection::Navigation::keyboard(&k.key, m.shift, m.secondary(cx)) {
            self.navigate_tree(nav, e.is_held, w, cx);
            return true;
        }
        let current = self
            .tree_cursor
            .as_deref()
            .or_else(|| self.active_tree_path())
            .and_then(|path| self.paths.iter().position(|p| p == path));
        let i = current.unwrap_or(0);
        let path = self.paths[i].clone();
        let folder = path.ends_with('/');
        match k.key.as_str() {
            "insert" if !e.is_held => {
                let cmd = if m.shift { Cmd::NewFolder } else { Cmd::New };
                if folder {
                    self.create_in_folder(&path, &cmd, w, cx);
                } else if let Some((parent, _)) = path.rsplit_once('/') {
                    self.create_in_folder(&format!("{parent}/"), &cmd, w, cx);
                } else if self.enabled(&cmd) {
                    self.start_picker_in(
                        if m.shift {
                            picker::Mode::NewFolder
                        } else {
                            picker::Mode::NewNote
                        },
                        Some(String::new()),
                        w,
                        cx,
                    );
                }
                true
            }
            "enter" | "space" | "f2" => {
                if e.is_held {
                    return true;
                }
                self.tree_cursor = Some(path.clone());
                if k.key == "space" && !folder {
                    self.click_tree_file(&path, Modifiers { control: true, ..m }, cx);
                } else if k.key == "f2" {
                    if !self.selection.files.is_empty() && self.enabled(&Cmd::MoveTreeFiles) {
                        self.action(Cmd::MoveTreeFiles, w, cx)
                    } else if self.selection.files.is_empty()
                        && self.can_move_tree()
                        && (self.v.contains_note(&path) || self.v.movable_entry(&path))
                    {
                        self.action(Cmd::RenameEntry(path), w, cx)
                    } else {
                        self.status =
                            "Переименование или перенос выбранных элементов недоступны".into();
                        cx.notify()
                    }
                } else if folder {
                    self.action(Cmd::Collapse(path), w, cx);
                } else {
                    self.click_tree_file(&path, m, cx);
                    self.action(Cmd::Open(path), w, cx);
                }
                true
            }
            "escape" if e.is_held => true,
            "escape" if !self.selection.files.is_empty() => {
                self.selection = Default::default();
                cx.notify();
                true
            }
            "escape" => {
                self.focus_document(w, cx);
                true
            }
            _ => false,
        }
    }
}
