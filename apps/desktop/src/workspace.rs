use super::*;
impl Desk {
    pub(super) fn document_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let menu = div()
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
        menu.children(
            self.document_menu_rows(cx)
                .into_iter()
                .map(|(id, label, cmd)| self.btn(id, label, cmd, cx)),
        )
    }

    pub(super) fn document_menu_rows(&self, cx: &App) -> Vec<(usize, String, Cmd)> {
        let lang = self.appearance.language;
        let mut rows = Vec::new();
        let count = self.group_mark_items(None, cx).len();
        if count > 0 {
            rows.push((187090, self.mark_group_label(count), Cmd::MarkTabs));
        }
        if let Some(page) = self.web.active.and_then(|i| self.web.items.get(i)) {
            let pin = if page.pinned {
                lang.text("Открепить вкладку", "Unpin tab")
            } else {
                lang.text("Закрепить вкладку", "Pin tab")
            };
            rows.push((187055, pin.into(), Cmd::Pin));
            for (i, (label, cmd)) in [
                (
                    lang.text(
                        "Разделить вправо без загрузки",
                        "Split right without loading",
                    ),
                    Cmd::Split(false),
                ),
                (
                    lang.text("Разделить вниз без загрузки", "Split down without loading"),
                    Cmd::Split(true),
                ),
                (
                    lang.text("Перейти в соседнюю группу", "Switch to adjacent group"),
                    Cmd::SwitchGroup,
                ),
                (
                    lang.text("Объединить группы вкладок", "Merge tab groups"),
                    Cmd::MergeGroups,
                ),
                (
                    lang.text("Открыть в отдельном окне", "Open in new window"),
                    Cmd::Popout,
                ),
                (lang.text("Палитра команд", "Command palette"), Cmd::Palette),
                (lang.text("Закрыть вкладку", "Close tab"), Cmd::Close),
            ]
            .into_iter()
            .enumerate()
            {
                if matches!(cmd, Cmd::Split(_)) && !self.enabled(&cmd) {
                    continue;
                }
                if self.split.is_none() && matches!(cmd, Cmd::SwitchGroup | Cmd::MergeGroups) {
                    continue;
                }
                rows.push((187030 + i, label.into(), cmd));
            }
            rows.push((
                80999,
                lang.text("Закрыть меню", "Close menu").into(),
                Cmd::Cancel,
            ));
            return rows;
        }
        if let Some(path) = self.active_file_path() {
            let pin = if self.main_links[0].file_pins.contains(&path) {
                lang.text("Открепить вкладку", "Unpin tab")
            } else {
                lang.text("Закрепить вкладку", "Pin tab")
            };
            rows.push((187054, pin.into(), Cmd::Pin));
            for (i, (label, cmd)) in [
                (
                    lang.text("Разделить вправо", "Split right"),
                    Cmd::Split(false),
                ),
                (lang.text("Разделить вниз", "Split down"), Cmd::Split(true)),
                (
                    lang.text("Перейти в соседнюю группу", "Switch to adjacent group"),
                    Cmd::SwitchGroup,
                ),
                (
                    lang.text("Объединить группы вкладок", "Merge tab groups"),
                    Cmd::MergeGroups,
                ),
                (
                    lang.text("Копировать ссылку на документ", "Copy document link"),
                    Cmd::CopyNoteLink,
                ),
                (
                    lang.text(
                        "Копировать путь от корня хранилища",
                        "Copy vault-relative path",
                    ),
                    Cmd::CopyVaultPath,
                ),
                (
                    lang.text("Копировать URI CheKakObs", "Copy CheKakObs URI"),
                    Cmd::CopyUri,
                ),
                (
                    lang.text("Копировать URI Obsidian", "Copy Obsidian URI"),
                    Cmd::CopyObsidianUri,
                ),
                (
                    lang.text("Разнести вложения вправо", "Split attachments to the right"),
                    Cmd::Spread(false),
                ),
                (
                    lang.text("Разнести вложения вниз", "Split attachments below"),
                    Cmd::Spread(true),
                ),
                (
                    lang.text("Закрыть другие вкладки", "Close other tabs"),
                    Cmd::CloseOthers,
                ),
                (
                    lang.text("Закрыть вкладки слева", "Close tabs to the left"),
                    Cmd::CloseSide(false),
                ),
                (
                    lang.text("Закрыть вкладки справа", "Close tabs to the right"),
                    Cmd::CloseSide(true),
                ),
                (
                    lang.text("Вынести вкладку в окно", "Move tab to new window"),
                    Cmd::Popout,
                ),
                (lang.text("Палитра команд", "Command palette"), Cmd::Palette),
                (lang.text("Закрыть вкладку", "Close tab"), Cmd::Close),
            ]
            .into_iter()
            .enumerate()
            {
                if !self.enabled(&cmd)
                    || (matches!(cmd, Cmd::SwitchGroup | Cmd::MergeGroups) && self.split.is_none())
                    || (matches!(cmd, Cmd::Popout)
                        && !self.supports_group_window(&path)
                        && (self.shared_file(&path) || self.grid.file(&path).is_some()))
                    || (matches!(cmd, Cmd::Split(_)) && !self.can_split_quick_file(&path))
                {
                    continue;
                }
                rows.push((187010 + i, label.into(), cmd));
            }
            rows.push((
                80999,
                lang.text("Закрыть меню", "Close menu").into(),
                Cmd::Cancel,
            ));
            return rows;
        }
        if self.empty_index().is_some() {
            if let Some(link) = self.selected_link(false) {
                rows.push((
                    80043,
                    lang.text("Редактировать здесь", "Edit here").into(),
                    Cmd::Read,
                ));
                rows.push((
                    80040,
                    if link.pinned.get() {
                        lang.text("Открепить вкладку", "Unpin tab")
                    } else {
                        lang.text("Закрепить вкладку", "Pin tab")
                    }
                    .into(),
                    Cmd::Pin,
                ));
                rows.push((
                    80041,
                    lang.text(
                        "Открыть связанный вид во вкладке",
                        "Open linked view in tab",
                    )
                    .into(),
                    Cmd::LinkedTab,
                ));
                rows.push((
                    80042,
                    lang.text(
                        "Открыть связанный вид в новом окне",
                        "Open linked view in new window",
                    )
                    .into(),
                    Cmd::LinkedPopout,
                ));
                for (i, (label, cmd)) in [
                    (
                        lang.text("Переименовать или переместить", "Rename or move"),
                        Cmd::Rename,
                    ),
                    (
                        lang.text("Переместить в папку…", "Move to folder…"),
                        Cmd::MoveCurrent,
                    ),
                    (
                        lang.text("Скопировать ссылку", "Copy link"),
                        Cmd::CopyNoteLink,
                    ),
                    (
                        lang.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"),
                        Cmd::CopyUri,
                    ),
                    (
                        lang.text("Скопировать URI Obsidian", "Copy Obsidian URI"),
                        Cmd::CopyObsidianUri,
                    ),
                    (
                        lang.text("Скопировать путь от корня", "Copy vault-relative path"),
                        Cmd::CopyVaultPath,
                    ),
                    (
                        lang.text("Скопировать полный путь", "Copy full path"),
                        Cmd::CopyPath,
                    ),
                    (
                        lang.text(
                            "Показать текущий файл в дереве",
                            "Reveal current file in explorer",
                        ),
                        Cmd::RevealTree,
                    ),
                    (
                        crate::hotkeys::reveal_title(lang),
                        Cmd::Reveal,
                    ),
                    (
                        lang.text("Открыть во внешней программе", "Open in external app"),
                        Cmd::OpenExternal,
                    ),
                    (lang.text("Локальный граф", "Local graph"), Cmd::Graph(true)),
                    (
                        lang.text("Локальный граф в новом окне", "Local graph in new window"),
                        Cmd::LocalGraphWindow,
                    ),
                    (lang.text("История версий", "Version history"), Cmd::History),
                    (
                        lang.text("Обратные ссылки для заметки", "Backlinks for this note"),
                        Cmd::LinkedBacklinks,
                    ),
                    (
                        lang.text("Найти в заметке", "Find in note"),
                        Cmd::FindInNote(false),
                    ),
                    (
                        lang.text("Перейти к заголовку…", "Go to heading…"),
                        Cmd::GoToHeading,
                    ),
                    (
                        lang.text("Перейти к блоку…", "Go to block…"),
                        Cmd::GoToBlock,
                    ),
                    (lang.text("Перейти к строке…", "Go to line…"), Cmd::GoToLine),
                    (lang.text("Свернуть всё", "Fold all"), Cmd::FoldAll(true)),
                    (
                        lang.text("Развернуть всё", "Unfold all"),
                        Cmd::FoldAll(false),
                    ),
                    (
                        lang.text("Свернуть или раскрыть блок", "Toggle fold"),
                        Cmd::ToggleFold,
                    ),
                    (
                        lang.text("Свернуть ветки под курсорами", "Fold branches at cursors"),
                        Cmd::FoldBranch(true),
                    ),
                    (
                        lang.text(
                            "Развернуть ветки под курсорами",
                            "Unfold branches at cursors",
                        ),
                        Cmd::FoldBranch(false),
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    if self.enabled(&cmd) {
                        // Keep the existing menu ids and avoid the sidebar buttons at 80063/4.
                        let id = match cmd {
                            Cmd::GoToHeading => 80350,
                            Cmd::GoToBlock => 80355,
                            Cmd::GoToLine => 80351,
                            Cmd::FoldAll(true) => 80352,
                            Cmd::FoldAll(false) => 80353,
                            Cmd::ToggleFold => 80354,
                            Cmd::FoldBranch(true) => 80356,
                            Cmd::FoldBranch(false) => 80357,
                            _ => 80050 + i,
                        };
                        rows.push((id, label.into(), cmd));
                    }
                }
            }
            let toggle = if self.stacked {
                lang.text("Развернуть вкладки", "Unstack tabs")
            } else {
                lang.text("Сложить вкладки в стопку", "Stack tabs")
            };

            rows.push((80002, toggle.into(), Cmd::Stack));
            if self.enabled(&Cmd::PanStack(false)) {
                rows.push((
                    80091,
                    lang.text(
                        "Показать вкладку слева в стопке",
                        "Reveal tab to the left in stack",
                    )
                    .into(),
                    Cmd::PanStack(false),
                ));
            }
            if self.enabled(&Cmd::PanStack(true)) {
                rows.push((
                    80092,
                    lang.text(
                        "Показать вкладку справа в стопке",
                        "Reveal tab to the right in stack",
                    )
                    .into(),
                    Cmd::PanStack(true),
                ));
            }
            if self.enabled(&Cmd::CenterStack) {
                rows.push((
                    80090,
                    lang.text(
                        "Вернуть активную вкладку в центр стопки",
                        "Center active tab in stack",
                    )
                    .into(),
                    Cmd::CenterStack,
                ));
            }
            rows.push((
                80032,
                lang.text("Вынести вкладку в окно", "Move tab to new window")
                    .into(),
                Cmd::Popout,
            ));
            rows.push((
                80033,
                lang.text("Разделить вправо", "Split right").into(),
                Cmd::Split(false),
            ));
            rows.push((
                80034,
                lang.text("Разделить вниз", "Split down").into(),
                Cmd::Split(true),
            ));
            if self.split.is_some() {
                rows.push((
                    80035,
                    lang.text("Перейти в другую группу", "Switch group").into(),
                    Cmd::SwitchGroup,
                ));
                rows.push((
                    80036,
                    lang.text("Объединить группы вкладок", "Merge tab groups")
                        .into(),
                    Cmd::MergeGroups,
                ));
            }
            rows.push((
                80030,
                lang.text("Палитра команд", "Command palette").into(),
                Cmd::Palette,
            ));
            if !self.closed.is_empty() {
                rows.push((
                    80060,
                    lang.text("Открыть закрытую вкладку", "Reopen closed tab")
                        .into(),
                    Cmd::Reopen,
                ));
            }
            rows.push((
                80031,
                lang.text("Закрыть вкладку", "Close tab").into(),
                Cmd::Close,
            ));
            let mut seen = std::collections::HashSet::new();
            for (j, t) in self.tabs.iter().enumerate() {
                if let Some(h) = t.popout
                    && seen.insert(h.window_id())
                    && let Some(tab) = self.window_tab(h)
                {
                    rows.push((
                        81000 + j,
                        format!(
                            "{} · {}",
                            lang.text("В окно", "Switch to window"),
                            tab.n.path
                        ),
                        Cmd::ToWindow(h),
                    ));
                }
            }
        } else if let Some(t) = self.tabs.get(self.active) {
            let entries = [
                (
                    if t.pinned {
                        lang.text("Открепить вкладку", "Unpin tab")
                    } else {
                        lang.text("Закрепить вкладку", "Pin tab")
                    },
                    Cmd::Pin,
                ),
                (
                    if self.workspace.bookmarks.contains(&t.n.path) {
                        lang.text("Изменить закладку", "Edit bookmark")
                    } else {
                        lang.text("Добавить в закладки", "Add bookmark")
                    },
                    Cmd::Bookmark,
                ),
                (
                    if self.stacked {
                        lang.text("Развернуть вкладки", "Unstack tabs")
                    } else {
                        lang.text("Сложить вкладки в стопку", "Stack tabs")
                    },
                    Cmd::Stack,
                ),
                (
                    lang.text(
                        "Показать вкладку слева в стопке",
                        "Reveal tab to the left in stack",
                    ),
                    Cmd::PanStack(false),
                ),
                (
                    lang.text(
                        "Показать вкладку справа в стопке",
                        "Reveal tab to the right in stack",
                    ),
                    Cmd::PanStack(true),
                ),
                (
                    lang.text(
                        "Вернуть активную вкладку в центр стопки",
                        "Center active tab in stack",
                    ),
                    Cmd::CenterStack,
                ),
                (
                    if t.popout.is_some() {
                        lang.text("Перейти в окно редактора", "Focus editor window")
                    } else {
                        lang.text("Вынести редактор в окно", "Move editor to new window")
                    },
                    Cmd::Popout,
                ),
                (
                    lang.text(
                        "Открыть связанный вид во вкладке",
                        "Open linked view in tab",
                    ),
                    Cmd::LinkedTab,
                ),
                (
                    lang.text(
                        "Открыть связанный вид в новом окне",
                        "Open linked view in new window",
                    ),
                    Cmd::LinkedPopout,
                ),
                (
                    lang.text("Обратные ссылки для заметки", "Backlinks for this note"),
                    Cmd::LinkedBacklinks,
                ),
                (
                    lang.text("Разделить вправо", "Split right"),
                    Cmd::Split(false),
                ),
                (lang.text("Разделить вниз", "Split down"), Cmd::Split(true)),
                (
                    lang.text("Перейти в соседнюю группу", "Switch to adjacent group"),
                    Cmd::SwitchGroup,
                ),
                (
                    lang.text("Объединить группы вкладок", "Merge tab groups"),
                    Cmd::MergeGroups,
                ),
                (lang.text("Свернуть всё", "Fold all"), Cmd::FoldAll(true)),
                (
                    lang.text("Развернуть всё", "Unfold all"),
                    Cmd::FoldAll(false),
                ),
                (
                    lang.text("Свернуть или раскрыть блок", "Toggle fold"),
                    Cmd::ToggleFold,
                ),
                (
                    lang.text("Свернуть ветки под курсорами", "Fold branches at cursors"),
                    Cmd::FoldBranch(true),
                ),
                (
                    lang.text(
                        "Развернуть ветки под курсорами",
                        "Unfold branches at cursors",
                    ),
                    Cmd::FoldBranch(false),
                ),
                (
                    lang.text("Начать презентацию", "Start presentation"),
                    Cmd::Slides,
                ),
                (
                    lang.text("Извлечь выделение…", "Extract selection…"),
                    Cmd::Compose(true),
                ),
                (
                    lang.text("Объединить с другой заметкой…", "Merge with another note…"),
                    Cmd::Compose(false),
                ),
                (
                    lang.text("Переименовать или переместить", "Rename or move"),
                    Cmd::Rename,
                ),
                (
                    lang.text("Переместить в папку…", "Move to folder…"),
                    Cmd::MoveCurrent,
                ),
                (
                    lang.text("Создать дубликат", "Duplicate note"),
                    Cmd::Duplicate,
                ),
                (
                    lang.text("Добавить свойство…", "Add property…"),
                    Cmd::AddProperty,
                ),
                (
                    lang.text("Найти в заметке", "Find in note"),
                    Cmd::FindInNote(false),
                ),
                (
                    lang.text("Найти и заменить в заметке", "Find and replace in note"),
                    Cmd::FindInNote(true),
                ),
                (
                    lang.text("Перейти к заголовку…", "Go to heading…"),
                    Cmd::GoToHeading,
                ),
                (
                    lang.text("Перейти к блоку…", "Go to block…"),
                    Cmd::GoToBlock,
                ),
                (lang.text("Перейти к строке…", "Go to line…"), Cmd::GoToLine),
                (
                    lang.text("Скопировать ссылку на заметку", "Copy note link"),
                    Cmd::CopyNoteLink,
                ),
                (
                    lang.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"),
                    Cmd::CopyUri,
                ),
                (
                    lang.text("Скопировать URI Obsidian", "Copy Obsidian URI"),
                    Cmd::CopyObsidianUri,
                ),
                (
                    lang.text("Скопировать путь от корня", "Copy vault-relative path"),
                    Cmd::CopyVaultPath,
                ),
                (
                    lang.text("Скопировать полный путь", "Copy full path"),
                    Cmd::CopyPath,
                ),
                (
                    lang.text("Открыть во внешней программе", "Open in external app"),
                    Cmd::OpenExternal,
                ),
                (
                    lang.text(
                        "Показать текущий файл в дереве",
                        "Reveal current file in explorer",
                    ),
                    Cmd::RevealTree,
                ),
                (
                    crate::hotkeys::reveal_title(lang),
                    Cmd::Reveal,
                ),
                (lang.text("Локальный граф", "Local graph"), Cmd::Graph(true)),
                (
                    lang.text("Локальный граф в новом окне", "Local graph in new window"),
                    Cmd::LocalGraphWindow,
                ),
                (lang.text("История версий", "Version history"), Cmd::History),
                (
                    lang.text("Открыть закрытую вкладку", "Reopen closed tab"),
                    Cmd::Reopen,
                ),
                (
                    lang.text("Закрыть другие вкладки", "Close other tabs"),
                    Cmd::CloseOthers,
                ),
                (
                    lang.text("Закрыть вкладки слева", "Close tabs to the left"),
                    Cmd::CloseSide(false),
                ),
                (
                    lang.text("Закрыть вкладки справа", "Close tabs to the right"),
                    Cmd::CloseSide(true),
                ),
                (lang.text("Закрыть вкладку", "Close tab"), Cmd::Close),
                (lang.text("Удалить заметку…", "Delete note…"), Cmd::Delete),
                (
                    lang.text(
                        "Экспорт в PDF, HTML и печать…",
                        "Export to PDF or HTML and print…",
                    ),
                    Cmd::ExportNote,
                ),
                (
                    if self.workspace.sync_scroll {
                        lang.text("Отключить синхронную прокрутку", "Disable synced scrolling")
                    } else {
                        lang.text("Включить синхронную прокрутку", "Enable synced scrolling")
                    },
                    Cmd::SyncScroll,
                ),
            ];
            for (i, (label, cmd)) in entries.into_iter().enumerate() {
                if matches!(
                    cmd,
                    Cmd::History
                        | Cmd::CloseSide(_)
                        | Cmd::AddProperty
                        | Cmd::FindInNote(_)
                        | Cmd::GoToLine
                        | Cmd::GoToHeading
                        | Cmd::GoToBlock
                        | Cmd::SyncScroll
                        | Cmd::LinkedTab
                        | Cmd::LinkedPopout
                        | Cmd::LinkedBacklinks
                        | Cmd::FoldAll(_)
                        | Cmd::ToggleFold
                        | Cmd::FoldCursor(_)
                        | Cmd::FoldBranch(_)
                        | Cmd::RevealTree
                        | Cmd::Graph(_)
                        | Cmd::LocalGraphWindow
                        | Cmd::Compose(_)
                        | Cmd::Slides
                        | Cmd::Bookmark
                        | Cmd::CenterStack
                        | Cmd::PanStack(_)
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
                            rows.push((
                                81000 + j,
                                format!("{} · {title}", lang.text("В окно", "Switch to window")),
                                Cmd::ToWindow(h),
                            ));
                        }
                    }
                }
                rows.push((80000 + i, label.into(), cmd));
            }
        }
        for (j, &h) in self.popouts.iter().enumerate() {
            if self.window_tab(h).is_none() {
                rows.push((
                    81000 + self.tabs.len() + j,
                    format!(
                        "{} {}",
                        lang.text("В окно · Новая вкладка", "Switch to window · New tab"),
                        j + 1
                    ),
                    Cmd::ToWindow(h),
                ));
            }
        }
        rows.push((
            80999,
            lang.text("Закрыть меню", "Close menu").into(),
            Cmd::Cancel,
        ));
        rows
    }
    pub(super) fn css_color(&self, key: &str, fallback: u32) -> Rgba {
        self.appearance
            .theme_colors
            .get(self.appearance.light, key)
            .map(rgba)
            .unwrap_or_else(|| rgb(fallback))
    }
    pub(super) fn panel(&self) -> Rgba {
        self.css_color(
            "--background-secondary",
            if self.appearance.light {
                0xf6f6f6
            } else {
                0x262626
            },
        )
    }
    pub(super) fn tab_surface(&self) -> Rgba {
        self.css_color(
            "--background-primary",
            if self.appearance.light {
                0xffffff
            } else {
                0x1e1e20
            },
        )
    }
    pub(super) fn chrome_hover(&self) -> Rgba {
        self.css_color(
            "--background-modifier-hover",
            if self.appearance.light {
                0xeaeaea
            } else {
                0x303030
            },
        )
    }
    pub(super) fn panel_active(&self) -> Rgba {
        self.css_color(
            "--background-modifier-active-hover",
            if self.appearance.light {
                0xe0e0e0
            } else {
                0x393939
            },
        )
    }
    pub(super) fn chrome_line(&self) -> Rgba {
        self.css_color(
            "--background-modifier-border",
            if self.appearance.light {
                0xdcdcdc
            } else {
                0x383838
            },
        )
    }
    pub(super) fn muted_text(&self) -> Rgba {
        self.css_color(
            "--text-muted",
            if self.appearance.light {
                0x606060
            } else {
                0xb3b3b3
            },
        )
    }
    pub(super) fn normal_text(&self) -> Rgba {
        self.css_color(
            "--text-normal",
            if self.appearance.light {
                0x272433
            } else {
                0xeeeaf9
            },
        )
    }
    pub(super) fn left_toolbar(&self, search: bool, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let side = panel_order::Side::Left;
        let mut tabs = [
            (
                "files",
                (
                    80063,
                    Icon::Folder,
                    Cmd::FilesPane,
                    lang.text("Файлы", "Files"),
                    !self.bookmarks && !search,
                ),
            ),
            (
                "search",
                (
                    80064,
                    Icon::Search,
                    Cmd::SearchPane,
                    lang.text("Поиск", "Search"),
                    !self.bookmarks && search,
                ),
            ),
            (
                "bookmarks",
                (
                    80062,
                    Icon::Bookmark,
                    Cmd::Bookmarks,
                    lang.text("Закладки", "Bookmarks"),
                    self.bookmarks,
                ),
            ),
        ];
        side.sort(self, &mut tabs);
        let visible: Vec<_> = tabs
            .iter()
            .filter(|(_, (_, _, cmd, _, _))| self.enabled(cmd))
            .map(|(key, _)| *key)
            .collect();
        let labels = self.left && self.sidebar_labels();
        let mut selected = None;
        let mut bar = div().flex().flex_none().items_center().h(px(40.)).px_1();
        for (key, (id, icon, cmd, title, active)) in tabs {
            if !visible.contains(&key) {
                continue;
            }
            if active {
                selected = visible.iter().position(|k| *k == key);
            }
            let item = div()
                .id(("left-tab", id))
                .rounded_md()
                .flex_none()
                .when(active, |d| d.bg(self.panel_active()))
                .child(self.tool(id, icon, cmd.clone(), cx))
                .when(labels, |item| {
                    item.flex()
                        .items_center()
                        .max_w(px(152.))
                        .pr_2()
                        .cursor_pointer()
                        .child(panel_order::caption(title))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if PaneTarget::Active.focus(s, w, cx) {
                                s.action(cmd.clone(), w, cx);
                            }
                        }))
                });
            bar = bar.child(self.panel_tab(item, side, key, title, &visible, None, false, cx));
        }
        if self.left {
            self.panel_headers
                .render(self, bar, None, "navigation", &visible, selected, false)
        } else {
            bar
        }
    }
}
