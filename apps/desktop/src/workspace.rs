use super::*;
impl Desk {
    pub(super) fn document_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut menu = div()
            .id("document-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.tab_menu = false;
                cx.notify()
            }))
            .absolute()
            .top(px(49.))
            .right(px(10.))
            .w(px(272.))
            .max_h(px(470.))
            .overflow_y_scroll()
            .bg(self.panel())
            .border_1()
            .border_color(self.selected())
            .rounded_lg()
            .shadow_lg()
            .p_1();
        if self.web.active.is_some() {
            for (i, (label, cmd)) in [
                ("Разделить вправо", Cmd::Split(false)),
                ("Разделить вниз", Cmd::Split(true)),
                ("Перейти в соседнюю группу", Cmd::SwitchGroup),
                ("Объединить группы вкладок", Cmd::MergeGroups),
                ("Открыть в отдельном окне", Cmd::Popout),
                ("Палитра команд", Cmd::Palette),
                ("Закрыть вкладку", Cmd::Close),
            ]
            .into_iter()
            .enumerate()
            {
                if self.split.is_none() && matches!(cmd, Cmd::SwitchGroup | Cmd::MergeGroups) {
                    continue;
                }
                menu = menu.child(self.btn(187030 + i, label.into(), cmd, cx));
            }
            return menu;
        }
        if let Some(path) = self.active_file_path() {
            for (i, (label, cmd)) in [
                ("Разделить вправо", Cmd::Split(false)),
                ("Разделить вниз", Cmd::Split(true)),
                ("Перейти в соседнюю группу", Cmd::SwitchGroup),
                ("Объединить группы вкладок", Cmd::MergeGroups),
                ("Разнести вложения вправо", Cmd::Spread(false)),
                ("Разнести вложения вниз", Cmd::Spread(true)),
                ("Вынести вкладку в окно", Cmd::Popout),
                ("Палитра команд", Cmd::Palette),
                ("Закрыть вкладку", Cmd::Close),
            ]
            .into_iter()
            .enumerate()
            {
                if !self.enabled(&cmd)
                    || (matches!(cmd, Cmd::SwitchGroup | Cmd::MergeGroups) && self.split.is_none())
                    || (matches!(cmd, Cmd::Popout)
                        && (self.shared_file(&path) || self.grid.file(&path).is_some()))
                    || (matches!(cmd, Cmd::Split(_)) && self.files_out.contains_key(&path))
                {
                    continue;
                }
                menu = menu.child(self.btn(187010 + i, label.into(), cmd, cx));
            }
            return menu.child(self.btn(80999, "Закрыть меню".into(), Cmd::Cancel, cx));
        }
        if self.empty_index().is_some() {
            if let Some(link) = self.selected_link(false) {
                menu = menu
                    .child(self.btn(80043, "Редактировать здесь".into(), Cmd::Read, cx))
                    .child(
                        self.btn(
                            80040,
                            if link.pinned.get() {
                                "Открепить вкладку"
                            } else {
                                "Закрепить вкладку"
                            }
                            .into(),
                            Cmd::Pin,
                            cx,
                        ),
                    )
                    .child(self.btn(
                        80041,
                        "Открыть связанный вид во вкладке".into(),
                        Cmd::LinkedTab,
                        cx,
                    ))
                    .child(self.btn(
                        80042,
                        "Открыть связанный вид в новом окне".into(),
                        Cmd::LinkedPopout,
                        cx,
                    ));
                for (i, (label, cmd)) in [
                    ("Переименовать или переместить", Cmd::Rename),
                    ("Переместить в папку…", Cmd::MoveCurrent),
                    ("Скопировать ссылку", Cmd::CopyNoteLink),
                    ("Скопировать URI", Cmd::CopyUri),
                    ("Скопировать путь от корня", Cmd::CopyVaultPath),
                    ("Скопировать полный путь", Cmd::CopyPath),
                    ("Показать текущий файл в дереве", Cmd::RevealTree),
                    ("Показать в проводнике", Cmd::Reveal),
                    ("Открыть во внешней программе", Cmd::OpenExternal),
                    ("Локальный граф", Cmd::Graph(true)),
                    ("История версий", Cmd::History),
                    ("Обратные ссылки для заметки", Cmd::LinkedBacklinks),
                    ("Найти в заметке", Cmd::FindInNote(false)),
                ]
                .into_iter()
                .enumerate()
                {
                    if self.enabled(&cmd) {
                        menu = menu.child(self.btn(80050 + i, label.into(), cmd, cx));
                    }
                }
            }
            let toggle = if self.stacked {
                "Развернуть вкладки"
            } else {
                "Сложить вкладки в стопку"
            };
            menu = menu
                .child(self.btn(80002, toggle.into(), Cmd::Stack, cx))
                .child(self.btn(80032, "Вынести вкладку в окно".into(), Cmd::Popout, cx))
                .child(self.btn(80033, "Разделить вправо".into(), Cmd::Split(false), cx))
                .child(self.btn(80034, "Разделить вниз".into(), Cmd::Split(true), cx))
                .when(self.split.is_some(), |d| {
                    d.child(self.btn(
                        80035,
                        "Перейти в другую группу".into(),
                        Cmd::SwitchGroup,
                        cx,
                    ))
                    .child(self.btn(
                        80036,
                        "Объединить группы вкладок".into(),
                        Cmd::MergeGroups,
                        cx,
                    ))
                })
                .child(self.btn(80030, "Палитра команд".into(), Cmd::Palette, cx))
                .when(!self.closed.is_empty(), |d| {
                    d.child(self.btn(80060, "Открыть закрытую вкладку".into(), Cmd::Reopen, cx))
                })
                .child(self.btn(80031, "Закрыть вкладку".into(), Cmd::Close, cx));
            let mut seen = std::collections::HashSet::new();
            for (j, t) in self.tabs.iter().enumerate() {
                if let Some(h) = t.popout
                    && seen.insert(h.window_id())
                    && let Some(tab) = self.window_tab(h)
                {
                    menu = menu.child(self.btn(
                        81000 + j,
                        format!("В окно · {}", tab.n.path),
                        Cmd::ToWindow(h),
                        cx,
                    ));
                }
            }
        } else if let Some(t) = self.tabs.get(self.active) {
            let entries = [
                (
                    if t.pinned {
                        "Открепить вкладку"
                    } else {
                        "Закрепить вкладку"
                    },
                    Cmd::Pin,
                ),
                (
                    if self.workspace.bookmarks.contains(&t.n.path) {
                        "Изменить закладку"
                    } else {
                        "Добавить в закладки"
                    },
                    Cmd::Bookmark,
                ),
                (
                    if self.stacked {
                        "Развернуть вкладки"
                    } else {
                        "Сложить вкладки в стопку"
                    },
                    Cmd::Stack,
                ),
                (
                    if t.popout.is_some() {
                        "Перейти в окно редактора"
                    } else {
                        "Вынести редактор в окно"
                    },
                    Cmd::Popout,
                ),
                ("Открыть связанный вид во вкладке", Cmd::LinkedTab),
                ("Открыть связанный вид в новом окне", Cmd::LinkedPopout),
                ("Обратные ссылки для заметки", Cmd::LinkedBacklinks),
                ("Разделить вправо", Cmd::Split(false)),
                ("Разделить вниз", Cmd::Split(true)),
                ("Перейти в соседнюю группу", Cmd::SwitchGroup),
                ("Объединить группы вкладок", Cmd::MergeGroups),
                ("Свернуть всё", Cmd::FoldAll(true)),
                ("Развернуть всё", Cmd::FoldAll(false)),
                ("Свернуть или раскрыть блок", Cmd::ToggleFold),
                ("Начать презентацию", Cmd::Slides),
                ("Извлечь выделение…", Cmd::Compose(true)),
                ("Объединить с другой заметкой…", Cmd::Compose(false)),
                ("Переименовать или переместить", Cmd::Rename),
                ("Переместить в папку…", Cmd::MoveCurrent),
                ("Создать дубликат", Cmd::Duplicate),
                ("Добавить свойство…", Cmd::AddProperty),
                ("Найти в заметке", Cmd::FindInNote(false)),
                ("Найти и заменить в заметке", Cmd::FindInNote(true)),
                ("Перейти к строке…", Cmd::GoToLine),
                ("Скопировать ссылку на заметку", Cmd::CopyNoteLink),
                ("Скопировать URI CheKakObs", Cmd::CopyUri),
                ("Скопировать путь от корня", Cmd::CopyVaultPath),
                ("Скопировать полный путь", Cmd::CopyPath),
                ("Открыть во внешней программе", Cmd::OpenExternal),
                ("Показать текущий файл в дереве", Cmd::RevealTree),
                ("Показать в проводнике", Cmd::Reveal),
                ("Вкладки в закладки", Cmd::MarkTabs),
                ("Локальный граф", Cmd::Graph(true)),
                ("История версий", Cmd::History),
                ("Открыть закрытую вкладку", Cmd::Reopen),
                ("Закрыть другие вкладки", Cmd::CloseOthers),
                ("Закрыть вкладку", Cmd::Close),
                ("Удалить заметку…", Cmd::Delete),
                ("Экспорт в PDF, HTML и печать…", Cmd::ExportNote),
                (
                    if self.workspace.sync_scroll {
                        "Отключить синхронную прокрутку"
                    } else {
                        "Включить синхронную прокрутку"
                    },
                    Cmd::SyncScroll,
                ),
            ];
            for (i, (label, cmd)) in entries.into_iter().enumerate() {
                if matches!(
                    cmd,
                    Cmd::History
                        | Cmd::AddProperty
                        | Cmd::FindInNote(_)
                        | Cmd::GoToLine
                        | Cmd::SyncScroll
                        | Cmd::LinkedTab
                        | Cmd::LinkedPopout
                        | Cmd::LinkedBacklinks
                        | Cmd::FoldAll(_)
                        | Cmd::ToggleFold
                        | Cmd::RevealTree
                        | Cmd::Graph(_)
                        | Cmd::Compose(_)
                        | Cmd::Slides
                        | Cmd::Bookmark
                        | Cmd::MarkTabs
                ) && !self.enabled(&cmd)
                {
                    continue;
                }
                if matches!(cmd, Cmd::AddProperty)
                    && (t.opening || t.conflict.is_some() || !t.e.read(cx).is_editable())
                {
                    continue;
                }
                if self.split.is_none() && matches!(cmd, Cmd::SwitchGroup | Cmd::MergeGroups) {
                    continue;
                }
                if matches!(cmd, Cmd::Popout) {
                    let mut seen = std::collections::HashSet::new();
                    for (j, other) in self.tabs.iter().enumerate() {
                        if let Some(h) = other.popout
                            && t.popout.is_none_or(|old| old.window_id() != h.window_id())
                            && seen.insert(h.window_id())
                        {
                            let title = self.window_tab(h).unwrap().n.path.clone();
                            menu = menu.child(self.btn(
                                81000 + j,
                                format!("В окно · {title}"),
                                Cmd::ToWindow(h),
                                cx,
                            ));
                        }
                    }
                }
                menu = menu.child(self.btn(80000 + i, label.into(), cmd, cx))
            }
        }
        for (j, &h) in self.popouts.iter().enumerate() {
            if self.window_tab(h).is_none() {
                menu = menu.child(self.btn(
                    81000 + self.tabs.len() + j,
                    format!("В окно · Новая вкладка {}", j + 1),
                    Cmd::ToWindow(h),
                    cx,
                ));
            }
        }
        menu.child(self.btn(80999, "Закрыть меню".into(), Cmd::Cancel, cx))
    }
    pub(super) fn panel(&self) -> Rgba {
        rgb(if self.appearance.light {
            0xf6f6f6
        } else {
            0x262626
        })
    }
    pub(super) fn tab_surface(&self) -> Rgba {
        rgb(if self.appearance.light {
            0xffffff
        } else {
            0x1e1e20
        })
    }
    pub(super) fn chrome_hover(&self) -> Rgba {
        rgb(if self.appearance.light {
            0xeaeaea
        } else {
            0x303030
        })
    }
    pub(super) fn panel_active(&self) -> Rgba {
        rgb(if self.appearance.light {
            0xe0e0e0
        } else {
            0x393939
        })
    }
    pub(super) fn chrome_line(&self) -> Rgba {
        rgb(if self.appearance.light {
            0xdcdcdc
        } else {
            0x383838
        })
    }
    pub(super) fn muted_text(&self) -> Rgba {
        rgb(if self.appearance.light {
            0x606060
        } else {
            0xb3b3b3
        })
    }
    pub(super) fn left_toolbar(&self, search: bool, cx: &Context<Self>) -> Div {
        let side = panel_order::Side::Left;
        let mut tabs = [
            (
                "files",
                (
                    80063,
                    Icon::Folder,
                    Cmd::FilesPane,
                    "Файлы",
                    !self.bookmarks && !search,
                ),
            ),
            (
                "search",
                (
                    80064,
                    Icon::Search,
                    Cmd::SearchPane,
                    "Поиск",
                    !self.bookmarks && search,
                ),
            ),
            (
                "bookmarks",
                (
                    80062,
                    Icon::Bookmark,
                    Cmd::Bookmarks,
                    "Закладки",
                    self.bookmarks,
                ),
            ),
        ];
        side.sort(&self.workspace, &mut tabs);
        let visible: Vec<_> = tabs
            .iter()
            .filter(|(_, (_, _, cmd, _, _))| self.enabled(cmd))
            .map(|(key, _)| *key)
            .collect();
        let mut bar = div().flex().flex_none().items_center().h(px(40.)).px_1();
        for (key, (id, icon, cmd, title, active)) in tabs {
            if !visible.contains(&key) {
                continue;
            }
            let item = div()
                .id(("left-tab", id))
                .rounded_md()
                .flex_none()
                .when(active, |d| d.bg(self.panel_active()))
                .child(self.tool(id, icon, cmd, cx));
            bar = bar.child(self.panel_tab(item, side, key, title, &visible, cx));
        }
        bar
    }
}
