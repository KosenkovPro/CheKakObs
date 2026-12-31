use super::*;

#[derive(Clone, PartialEq)]
pub(crate) struct Suggestion {
    pub term: String,
    pub case: Option<bool>,
    pub bookmarked: bool,
    pub title: String,
}

#[derive(Default)]
pub(crate) struct Suggestions {
    selected: Option<Suggestion>,
    scroll: ScrollHandle,
}

#[derive(Clone)]
pub(crate) enum Pick {
    Run(Suggestion),
    Forget(String),
    Handled,
}

impl Suggestions {
    pub(crate) fn index(&self, rows: &[Suggestion]) -> Option<usize> {
        let target = self.selected.as_ref()?;
        rows.iter().position(|row| row == target)
    }

    pub(crate) fn select(&mut self, index: usize, item: Suggestion) {
        self.selected = Some(item);
        self.scroll.scroll_to_item(index);
    }

    pub(crate) fn key(&mut self, e: &KeyDownEvent, rows: &[Suggestion]) -> Option<Pick> {
        let k = &e.keystroke;
        let m = &k.modifiers;
        if m.control || m.platform || m.alt {
            return None;
        }
        let current = self.index(rows);
        if m.shift {
            if k.key == "delete"
                && let Some(i) = current
                && !rows[i].bookmarked
            {
                if e.is_held {
                    return Some(Pick::Handled);
                }
                self.selected = None;
                return Some(Pick::Forget(rows[i].term.clone()));
            }
            return None;
        }
        let last = rows.len().checked_sub(1)?;
        let index = match k.key.as_str() {
            "escape" if current.is_some() => {
                self.selected = None;
                return Some(Pick::Handled);
            }
            "enter" if current.is_some() => {
                if e.is_held {
                    return Some(Pick::Handled);
                }
                return Some(Pick::Run(rows[current?].clone()));
            }
            "down" => current.map_or(0, |i| (i + 1).min(last)),
            "up" => current.map_or(last, |i| i.saturating_sub(1)),
            "pagedown" => current.map_or(0, |i| (i + 8).min(last)),
            "pageup" => current.map_or(last, |i| i.saturating_sub(8)),
            "home" => 0,
            "end" => last,
            _ => return None,
        };
        self.select(index, rows[index].clone());
        Some(Pick::Handled)
    }
}

impl Desk {
    pub(crate) fn search_suggestion_rows(&self) -> Vec<Suggestion> {
        let ws = &self.workspace;
        let mut rows = Vec::new();
        if !ws.search.history_off {
            rows.extend(
                ws.search
                    .recent
                    .iter()
                    .enumerate()
                    .map(|(i, term)| Suggestion {
                        term: term.clone(),
                        case: ws.search.recent_case.get(i).copied(),
                        bookmarked: false,
                        title: term.clone(),
                    }),
            );
        }
        if ws.bookmarks_enabled
            && ws
                .targets
                .iter()
                .any(|b| matches!(b, vault::Bookmark::Search { .. }))
        {
            for row in ws.mark_rows() {
                if let vault::MarkItem::Target(vault::Bookmark::Search {
                    term,
                    case_sensitive,
                }) = row.item
                {
                    let title = if row.title.is_empty() {
                        term.clone()
                    } else {
                        row.title
                    };
                    rows.push(Suggestion {
                        term,
                        case: Some(case_sensitive),
                        bookmarked: true,
                        title,
                    });
                }
            }
        }
        rows
    }

    pub(crate) fn suggestion_list(
        &self,
        cursor: &Suggestions,
        bind: impl Fn(Stateful<Div>, Pick) -> Stateful<Div>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let mut list = div()
            .id("recent-search")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&cursor.scroll)
            .text_xs();
        let rows = self.search_suggestion_rows();
        let selected = cursor.index(&rows);
        let hover = self.chrome_hover();
        for (i, item) in rows.iter().enumerate() {
            let recent = !item.bookmarked;
            let header = i == 0 || item.bookmarked != rows[i - 1].bookmarked;
            let label = if item.case == Some(true) {
                format!("Aa · {}", item.title)
            } else {
                item.title.clone()
            };
            let tooltip = item.term.clone();
            let button = div()
                .id(("search-suggestion", i))
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .flex_1()
                .min_w_0()
                .flex()
                .gap_1()
                .items_center()
                .p_1()
                .child(self.glyph(if recent { Icon::Clock } else { Icon::Bookmark }, 15.))
                .child(div().min_w_0().flex_1().truncate().child(label))
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                });
            let row = div()
                .flex()
                .items_center()
                .rounded_sm()
                .hover(move |b| b.bg(hover))
                .when(selected == Some(i), |b| {
                    b.bg(self.selected()).text_color(self.accent())
                })
                .child(bind(button, Pick::Run(item.clone())))
                .when(recent, |b| {
                    b.child(bind(
                        self.forget_query_button(i, &item.term),
                        Pick::Forget(item.term.clone()),
                    ))
                });
            list = list.child(
                div()
                    .when(header, |b| {
                        b.child(div().py_2().text_color(self.accent()).child(if recent {
                            lang.text("Недавние запросы", "Recent searches")
                        } else {
                            lang.text("Запросы в закладках", "Bookmarked searches")
                        }))
                    })
                    .child(row),
            );
        }
        list
    }

    pub(super) fn pick_search(&mut self, pick: Pick, w: &mut Window, cx: &mut Context<Self>) {
        if self.q.read(cx).is_composing()
            || !self.q.read(cx).value().trim().is_empty()
            || self.search_panel.menu.is_some()
        {
            return;
        }
        match pick {
            Pick::Run(item) if self.search_suggestion_rows().contains(&item) => {
                self.search_panel.suggestions = Default::default();
                if item.bookmarked
                    && let Some(case_sensitive) = item.case
                {
                    self.visit_mark(
                        vault::Bookmark::Search {
                            term: item.term,
                            case_sensitive,
                        },
                        w,
                        cx,
                    );
                } else {
                    self.panel_action(Action::Recent(item.term), w, cx);
                }
            }
            Pick::Forget(term) => self.panel_action(Action::ForgetOne(term), w, cx),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn recent_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let show = self.search_panel.menu.is_none();
        let recent = !self.workspace.search.history_off && !self.workspace.search.recent.is_empty();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.search_controls(cx))
            .when(show, |b| {
                b.child(
                    self.suggestion_list(&self.search_panel.suggestions, |button, pick| {
                        button.on_click(
                            cx.listener(move |d, _, w, cx| d.pick_search(pick.clone(), w, cx)),
                        )
                    }),
                )
                .when(recent, |b| {
                    b.child(self.btn(
                        94530,
                        lang.text("Очистить историю", "Clear history").into(),
                        Cmd::SearchPanel(Action::Forget),
                        cx,
                    ))
                })
            })
    }
}
