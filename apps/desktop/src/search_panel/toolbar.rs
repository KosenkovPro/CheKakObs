use super::*;

#[derive(Clone)]
pub(crate) enum Tool {
    Case,
    Refresh,
    Option(Action),
}

impl Desk {
    pub(crate) fn search_copy_hint(
        &self,
        button: Stateful<Div>,
        results: &vault::Results,
        format: vault::SearchCopy,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let mut lines = vec![format!("{} · {}", format.label(lang), results.files)];
        for index in 0..results.files.min(3) {
            let Some(row) = results.copy_row(&self.v, format, index) else {
                lines.push(format.copy_error(lang).into());
                break;
            };
            let mut chars = row.chars();
            let mut preview: String = chars.by_ref().take(80).collect();
            if chars.next().is_some() {
                preview.push('…');
            }
            lines.push(preview);
        }
        if results.files > 3 {
            lines.push(format!("+{}", results.files - 3));
        }
        let hint = lines.join("\n");
        button
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx))
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn search_toolbar(
        &self,
        window: Option<vault::LayoutSearch>,
        term: &str,
        case: bool,
        menu: Option<Menu>,
        copy_source: Option<&vault::Results>,
        cursor: &MenuCursor,
        bind: impl Fn(Stateful<Div>, Tool) -> Stateful<Div>,
    ) -> Div {
        use super::Action::*;
        let lang = self.appearance.language;
        let prefs = self.search_view_for(window);
        let hover = self.chrome_hover();
        let selected = self.selected();
        let tool =
            |id: &'static str, label: &'static str, icon: Option<Icon>, active: bool, action| {
                let item = div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .size(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded_md()
                    .when(active, |b| b.bg(selected).text_color(self.accent()))
                    .hover(move |b| b.bg(hover))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default());
                bind(
                    match icon {
                        Some(icon) => item.child(self.glyph(icon, 16.)),
                        None => item.text_sm().child("Aa"),
                    },
                    action,
                )
            };
        let fold = if prefs.collapsed {
            (
                Icon::UnfoldFolders,
                lang.text("Развернуть результаты", "Expand results"),
            )
        } else {
            (
                Icon::FoldFolders,
                lang.text("Свернуть результаты", "Collapse results"),
            )
        };
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(1.))
            .child(tool(
                "search-case",
                lang.text("Учитывать регистр", "Match case"),
                None,
                case,
                Tool::Case,
            ))
            .child(tool(
                "search-fold",
                fold.1,
                Some(fold.0),
                prefs.collapsed,
                Tool::Option(Collapse),
            ))
            .child(tool(
                "search-context",
                lang.text("Больше контекста", "Show more context"),
                Some(Icon::SearchContext),
                prefs.extended,
                Tool::Option(More),
            ))
            .child(tool(
                "search-refresh",
                lang.text("Повторить поиск", "Repeat search"),
                Some(Icon::Refresh),
                false,
                Tool::Refresh,
            ))
            .child(tool(
                "search-operators",
                lang.text("Операторы поиска", "Search operators"),
                Some(Icon::Filter),
                menu == Some(Menu::Operators),
                Tool::Option(Toggle(Menu::Operators)),
            ))
            .child(tool(
                "search-order",
                prefs.order.label_in(lang),
                Some(Icon::SortFiles),
                menu == Some(Menu::Sort),
                Tool::Option(Toggle(Menu::Sort)),
            ))
            .child(tool(
                "search-more",
                lang.text("Настройки поиска", "Search options"),
                Some(Icon::More),
                menu == Some(Menu::Options) || menu == Some(Menu::Copy),
                Tool::Option(Toggle(Menu::Options)),
            ));
        let controls = div().flex().flex_col().text_xs().child(bar);
        let Some(menu) = menu else { return controls };
        let rows = self.search_menu_items(window, term, case, menu, copy_source.is_some());
        let selected_index = cursor.index(&rows);
        let mut list = div()
            .id(("search-menu", menu as usize))
            .max_h(px(180.))
            .overflow_y_scroll()
            .track_scroll(&cursor.scroll)
            .rounded_md()
            .bg(self.panel())
            .p_1();
        for (i, (label, checked, action)) in rows.into_iter().enumerate() {
            let entry = div()
                .id(("search-settings", i))
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .min_h(px(26.))
                .when(selected_index == Some(i), |b| {
                    b.bg(selected).text_color(self.accent())
                })
                .px_1()
                .cursor_pointer()
                .rounded_sm()
                .hover(move |b| b.bg(hover))
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .child(
                    div()
                        .w(px(20.))
                        .flex_none()
                        .when(checked, |b| b.child(self.glyph(Icon::Confirm, 14.))),
                )
                .child(div().flex_1().min_w_0().child(label));
            let entry = if let (Copy(format), Some(results)) = (&action, copy_source) {
                self.search_copy_hint(entry, results, *format)
            } else {
                entry
            };
            list = list.child(bind(entry, Tool::Option(action)));
        }
        controls.child(list)
    }
}

pub(crate) type MenuItem = (&'static str, bool, Action);

#[derive(Default)]
pub(crate) struct MenuCursor {
    choice: Option<Action>,
    scroll: ScrollHandle,
}

impl MenuCursor {
    pub(crate) fn index(&self, rows: &[MenuItem]) -> Option<usize> {
        let choice = self.choice.as_ref()?;
        rows.iter().position(|(_, _, action)| action == choice)
    }
    pub(crate) fn select(&mut self, index: usize, action: Action) {
        self.choice = Some(action);
        self.scroll.scroll_to_item(index);
    }
}

pub(crate) enum MenuKey {
    Close,
    Select(usize, Action),
    Run(Action),
    Ignore,
}

impl Desk {
    pub(crate) fn search_menu_items(
        &self,
        window: Option<vault::LayoutSearch>,
        term: &str,
        case: bool,
        menu: Menu,
        can_copy: bool,
    ) -> Vec<MenuItem> {
        use super::Action::*;
        let lang = self.appearance.language;
        let prefs = self.search_view_for(window);
        let mut rows = Vec::new();
        match menu {
            Menu::Operators => {
                for op in super::Operator::all() {
                    rows.push((op.label(lang), false, Action::Operator(op)));
                }
            }
            Menu::Sort => {
                for order in SearchOrder::SEARCH {
                    rows.push((order.label_in(lang), prefs.order == order, Order(order)));
                }
            }
            Menu::Options => {
                if !term.trim().is_empty() {
                    rows.push((
                        lang.text("Копировать блок поиска", "Copy search query block"),
                        false,
                        CopyQuery,
                    ));
                    if self.workspace.bookmarks_enabled {
                        let saved = self.workspace.targets.contains(&vault::Bookmark::Search {
                            term: term.trim().to_owned(),
                            case_sensitive: case,
                        });
                        rows.push((
                            lang.text("Запрос в закладках…", "Bookmark search…"),
                            saved,
                            Bookmark,
                        ));
                    }
                    rows.push((
                        lang.text("Копировать ссылку или результаты…", "Copy URI or results…"),
                        false,
                        Toggle(Menu::Copy),
                    ));
                }
                rows.extend([
                    (
                        lang.text("Объяснить запрос", "Explain search"),
                        prefs.explain,
                        Explain,
                    ),
                    (
                        lang.text("Свернуть результаты", "Collapse results"),
                        prefs.collapsed,
                        Collapse,
                    ),
                    (
                        lang.text("Больше контекста", "Show more context"),
                        prefs.extended,
                        More,
                    ),
                    (
                        lang.text("Запоминать запросы", "Remember searches"),
                        !self.workspace.search.history_off,
                        History,
                    ),
                    (
                        lang.text("Очистить историю", "Clear history"),
                        false,
                        Forget,
                    ),
                ]);
                if !window
                    .unwrap_or(self.sidebar.saved.search_display)
                    .inherited()
                {
                    rows.push((
                        if window.is_some() {
                            lang.text(
                                "Использовать настройки поиска из раскладки",
                                "Use layout search preferences",
                            )
                        } else {
                            lang.text(
                                "Вернуть настройки поиска из хранилища",
                                "Use vault search preferences",
                            )
                        },
                        false,
                        InheritDisplay,
                    ));
                }
            }
            Menu::Copy => {
                if can_copy {
                    rows.extend(
                        vault::SearchCopy::ALL
                            .map(|format| (format.label(lang), false, Copy(format))),
                    );
                }
                rows.extend(uri_options(lang));
            }
        }
        rows
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn search_menu_key(
        &self,
        window: Option<vault::LayoutSearch>,
        event: &KeyDownEvent,
        term: &str,
        case: bool,
        menu: Option<Menu>,
        can_copy: bool,
        cursor: &MenuCursor,
    ) -> Option<MenuKey> {
        let k = &event.keystroke;
        let m = &k.modifiers;
        let key = k.key.as_str();
        let modified = m.control || m.platform || m.shift;
        if crate::hotkeys::chord(k).as_deref() == Some("Alt+F") {
            return Some(if event.is_held {
                MenuKey::Ignore
            } else {
                MenuKey::Run(Action::Toggle(Menu::Operators))
            });
        }
        if m.alt && !modified && matches!(key, "up" | "down") {
            let target = if key == "up" {
                Menu::Sort
            } else {
                Menu::Options
            };
            return Some(if event.is_held {
                MenuKey::Ignore
            } else {
                MenuKey::Run(Action::Toggle(target))
            });
        }
        let menu = menu?;
        if modified || m.alt {
            // Never activate a result behind a menu via Ctrl+Enter or page keys.
            return matches!(key, "enter" | "up" | "down" | "pageup" | "pagedown")
                .then_some(MenuKey::Ignore);
        }
        if key == "escape" {
            return Some(MenuKey::Close);
        }
        if key == "left" && menu == Menu::Copy {
            return Some(MenuKey::Run(Action::Toggle(Menu::Options)));
        }
        if !matches!(
            key,
            "up" | "down" | "home" | "end" | "enter" | "right" | "pageup" | "pagedown"
        ) {
            return None;
        }
        let rows = self.search_menu_items(window, term, case, menu, can_copy);
        let current = cursor.index(&rows);
        let last = rows.len().checked_sub(1)?;
        let index = match key {
            "home" | "pageup" => 0,
            "end" | "pagedown" => last,
            "up" => current.and_then(|i| i.checked_sub(1)).unwrap_or(last),
            "down" => current.filter(|&i| i < last).map_or(0, |i| i + 1),
            "enter" | "right" if event.is_held => return Some(MenuKey::Ignore),
            "right" if current.is_none_or(|i| !matches!(rows[i].2, Action::Toggle(Menu::Copy))) => {
                return None;
            }
            _ => {
                if let Some(i) = current {
                    return Some(MenuKey::Run(rows[i].2.clone()));
                }
                // Don't execute an unseen item when results change under an open menu.
                0
            }
        };
        Some(MenuKey::Select(index, rows[index].2.clone()))
    }
}

impl Desk {
    pub(crate) fn search_copy_button(&self, active: bool) -> Stateful<Div> {
        let label = self
            .appearance
            .language
            .text("Копировать результаты поиска", "Copy search results");
        let hover = self.chrome_hover();
        div()
            .id("search-results-copy")
            .role(Role::Button)
            .aria_label(label)
            .size(px(26.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .when(active, |b| b.bg(self.selected()))
            .hover(move |b| b.bg(hover))
            .child(self.glyph(Icon::More, 16.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
    }

    pub(crate) fn main_search_info(&self, info: String, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .py_1()
                    .text_color(self.accent())
                    .child(info),
            )
            .children(self.search_canvas_button(cx))
            .when(
                self.results
                    .as_ref()
                    .is_some_and(|r| r.files > 0 && r.files == r.paths.len()),
                |b| {
                    b.child(
                        self.search_copy_button(self.search_panel.menu == Some(Menu::Copy))
                            .on_click(cx.listener(|d, _, w, cx| {
                                if !d.q.read(cx).is_composing() {
                                    d.panel_action(Action::Toggle(Menu::Copy), w, cx);
                                    cx.notify();
                                }
                            })),
                    )
                },
            )
    }
}
