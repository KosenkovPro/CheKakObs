use super::*;
use crate::search_panel::{Action, Menu};
impl Popout {
    pub(super) fn option(&mut self, action: Action, cx: &mut Context<Self>) {
        let s = &mut self.search;
        let old = s.menu.take();
        s.message = None;
        cx.notify();
        match action {
            Action::Toggle(m) => s.menu = (old != Some(m)).then_some(m),
            Action::Copy(wiki) => {
                let current = !s.pending
                    && !s.input.read(cx).is_composing()
                    && s.input.read(cx).value().trim() == s.last_query
                    && self
                        .desk
                        .read_with(cx, |d, _| {
                            s.scope.as_ref().is_some_and(|scope| scope.current(d))
                        })
                        .unwrap_or(false);
                if current && let Some(text) = s.results.as_ref().and_then(|r| r.copy_text(wiki)) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    s.message = Some("Результаты скопированы".into());
                } else {
                    s.message = Some("Дождитесь полной выдачи или обновите поиск".into());
                }
            }
            Action::Order(_)
            | Action::Collapse
            | Action::FoldAll(_)
            | Action::More
            | Action::Explain => {
                let saved = self
                    .desk
                    .update(cx, |d, cx| {
                        let ok = d.search_display(action, cx);
                        cx.notify();
                        ok
                    })
                    .unwrap_or(false);
                if !saved {
                    s.message = Some("Не удалось сохранить настройки поиска".into());
                }
            }
            Action::History | Action::Forget | Action::ForgetOne(_) => {
                let saved = self
                    .desk
                    .update(cx, |d, cx| {
                        let saved = d.change_search_history(action);
                        cx.notify();
                        saved
                    })
                    .unwrap_or(false);
                if !saved {
                    s.message = Some("Не удалось изменить историю поиска".into());
                }
            }
            Action::Bookmark => self.bookmark_query(cx),
            Action::Recent(_) => {}
        }
    }
    pub(super) fn search_options(&self, d: &Desk, cx: &Context<Self>) -> Div {
        let p = &d.workspace.search;
        let hover = d.selected();
        let button = |id: usize, text: String, action: Action| {
            div()
                .id(("search-settings", id))
                .role(Role::Button)
                .cursor_pointer()
                .px_1()
                .py_1()
                .rounded_sm()
                .hover(move |b| b.bg(hover))
                .child(text)
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(move |v, _, _, cx| v.option(action.clone(), cx)))
        };
        let mut controls = div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(button(
                    0,
                    format!("↕ {}", p.order.label()),
                    Action::Toggle(Menu::Sort),
                ))
                .child(
                    button(1, "⋯".into(), Action::Toggle(Menu::Options))
                        .aria_label("Настройки поиска"),
                ),
        );
        let Some(menu) = self.search.menu else {
            return controls;
        };
        let mut rows = vec![];
        match menu {
            Menu::Sort => {
                for order in vault::SearchOrder::ALL {
                    rows.push((order.label(), p.order == order, Action::Order(order)));
                }
            }
            Menu::Options => {
                let term = self.search.input.read(cx).value().to_string();
                if d.workspace.bookmarks_enabled && !term.trim().is_empty() {
                    let saved = d.workspace.targets.contains(&vault::Bookmark::Search {
                        term,
                        case_sensitive: self.search.case,
                    });
                    rows.push(("Запрос в закладках…", saved, Action::Bookmark));
                }
                if !self.search.pending
                    && self
                        .search
                        .results
                        .as_ref()
                        .is_some_and(|r| !r.paths.is_empty() && r.paths.len() == r.files)
                {
                    rows.push(("Копировать результаты…", false, Action::Toggle(Menu::Copy)));
                }
                rows.extend([
                    ("Объяснить запрос", p.explain, Action::Explain),
                    ("Свернуть результаты", p.collapsed, Action::Collapse),
                    ("Больше контекста", p.extended, Action::More),
                    ("Запоминать запросы", !p.history_off, Action::History),
                    ("Очистить историю", false, Action::Forget),
                ]);
            }
            Menu::Copy => rows.extend([
                ("Список [[ссылок]]", false, Action::Copy(true)),
                ("Пути к файлам", false, Action::Copy(false)),
            ]),
        }
        let mut menu = div().id("search-menu").max_h(px(165.)).overflow_y_scroll();
        for (i, (label, checked, action)) in rows.into_iter().enumerate() {
            menu = menu.child(button(
                i + 2,
                format!("{}{}", if checked { "✓ " } else { "" }, label),
                action,
            ));
        }
        controls = controls.child(menu);
        controls
    }
}
