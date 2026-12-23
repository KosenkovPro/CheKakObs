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
            return menu.child(self.btn(80020, "Закрыть меню".into(), Cmd::Cancel, cx));
        }
        if self.empty_index().is_some() {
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
                ("Разделить вправо", Cmd::Split(false)),
                ("Разделить вниз", Cmd::Split(true)),
                ("Перейти в соседнюю группу", Cmd::SwitchGroup),
                ("Объединить группы вкладок", Cmd::MergeGroups),
                ("Начать презентацию", Cmd::Slides),
                ("Извлечь выделение…", Cmd::Compose(true)),
                ("Объединить с другой заметкой…", Cmd::Compose(false)),
                ("Переименовать или переместить", Cmd::Rename),
                ("Создать дубликат", Cmd::Duplicate),
                ("Скопировать путь", Cmd::CopyPath),
                ("Показать текущий файл в дереве", Cmd::RevealTree),
                ("Показать в проводнике", Cmd::Reveal),
                ("Вкладки в закладки", Cmd::MarkTabs),
                ("Локальный граф", Cmd::Graph(true)),
                ("История версий", Cmd::History),
                ("Открыть закрытую вкладку", Cmd::Reopen),
                ("Закрыть другие вкладки", Cmd::CloseOthers),
                ("Закрыть вкладку", Cmd::Close),
                ("Удалить заметку…", Cmd::Delete),
            ];
            for (i, (label, cmd)) in entries.into_iter().enumerate() {
                if matches!(
                    cmd,
                    Cmd::History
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
        menu.child(self.btn(80020, "Закрыть меню".into(), Cmd::Cancel, cx))
    }
    pub(super) fn panel(&self) -> Rgba {
        rgb(if self.appearance.light {
            0xf0eef5
        } else {
            0x262628
        })
    }
    pub(super) fn accent(&self) -> Rgba {
        rgb(if self.appearance.light {
            0x65439c
        } else {
            0xc1bcca
        })
    }
    pub(super) fn selected(&self) -> Rgba {
        rgb(if self.appearance.light {
            0xddd4ef
        } else {
            0x414044
        })
    }
    pub(super) fn left_toolbar(&self, search: bool, cx: &Context<Self>) -> Div {
        let tab = |id, icon, cmd, active| {
            div()
                .rounded_md()
                .when(active, |d| d.bg(self.selected()))
                .child(self.tool(id, icon, cmd, cx))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(40.))
            .px_1()
            .when(self.workspace.files_enabled, |d| {
                d.child(tab(
                    80063,
                    Icon::Folder,
                    Cmd::FilesPane,
                    !self.bookmarks && !search,
                ))
            })
            .when(self.workspace.search_enabled, |d| {
                d.child(tab(
                    80064,
                    Icon::Search,
                    Cmd::SearchPane,
                    !self.bookmarks && search,
                ))
            })
            .when(self.workspace.bookmarks_enabled, |d| {
                d.child(tab(80062, Icon::Bookmark, Cmd::Bookmarks, self.bookmarks))
            })
            .child(div().flex_1())
            .when(
                self.workspace.files_enabled && !self.bookmarks && !search,
                |d| {
                    d.child(self.tool(80060, Icon::New, Cmd::New, cx))
                        .child(self.tool(80061, Icon::FolderPlus, Cmd::NewFolder, cx))
                },
            )
    }
    pub(super) fn ribbon(&self, cx: &Context<Self>) -> impl IntoElement {
        let bar = div()
            .flex()
            .flex_col()
            .h_full()
            .flex_none()
            .items_center()
            .w(px(43.))
            .py_2()
            .bg(self.panel())
            .border_r_1()
            .border_color(self.selected())
            .text_lg();
        let mut tools = div()
            .id("ribbon-tools")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        use Icon::*;
        for (i, (icon, action)) in [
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
        ]
        .into_iter()
        .enumerate()
        {
            if self.enabled(&action) {
                tools = tools.child(self.tool(81000 + i, icon, action, cx))
            }
        }
        bar.child(tools).when(!self.left, |bar| {
            bar.child(self.tool(81020, Settings, Cmd::Settings, cx))
        })
    }
}
