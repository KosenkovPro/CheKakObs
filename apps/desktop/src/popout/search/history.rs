use super::*;
use std::time::{Duration, Instant};
use vault::{Bookmark, MarkItem};

pub(super) struct Pending {
    due: Instant,
    epoch: Weak<()>,
}
impl Pending {
    pub(super) fn new(d: &Desk, term: &str) -> Option<Self> {
        (!term.is_empty() && !d.workspace.search.history_off && d.workspace.search_enabled).then(
            || Self {
                due: Instant::now() + Duration::from_secs(2),
                epoch: Arc::downgrade(&d.search_history_epoch),
            },
        )
    }
}
impl Popout {
    pub(super) fn schedule_history(&self, cx: &mut Context<Self>) {
        let Some(pending) = self.search.history.as_ref() else {
            return;
        };
        if pending.epoch.upgrade().is_none()
            || self
                .search
                .results
                .as_ref()
                .is_none_or(|r| r.error.is_some())
        {
            return;
        }
        let delay = cx
            .background_executor()
            .timer(pending.due.saturating_duration_since(Instant::now()));
        let cancel = Arc::downgrade(&self.search.cancel);
        cx.spawn(async move |this, cx| {
            delay.await;
            let _ = this.update(cx, |p, cx| {
                if cancel.ptr_eq(&Arc::downgrade(&p.search.cancel)) {
                    p.remember_window_query(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn remember_window_query(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.search;
        if s.history.is_none()
            || !s.visible
            || s.pending
            || s.results.as_ref().is_none_or(|r| r.error.is_some())
            || s.input.read(cx).is_composing()
            || s.input.read(cx).value().trim() != s.last_query
        {
            return;
        }
        let Some(request) = s.history.take() else {
            return;
        };
        let saved = self.desk.update(cx, |d, cx| {
            if !d.workspace.search_enabled
                || d.workspace.search.history_off
                || !request
                    .epoch
                    .ptr_eq(&Arc::downgrade(&d.search_history_epoch))
                || !s.scope.as_ref().is_some_and(|scope| scope.current(d))
            {
                return true;
            }
            let saved = d.record_search(&s.last_query);
            cx.notify();
            saved
        });
        if matches!(saved, Ok(false)) {
            s.message = Some("Не удалось сохранить историю поиска".into());
            cx.notify();
        }
    }

    pub(super) fn bookmark_query(&mut self, cx: &mut Context<Self>) {
        let s = &self.search;
        let term = s.input.read(cx).value().to_string();
        if s.input.read(cx).is_composing() || term.trim().is_empty() || term.trim() != s.last_query
        {
            return;
        }
        let opened = self
            .owner
            .update(cx, |_, main, cx| {
                self.desk
                    .update(cx, |d, cx| {
                        if !d.workspace.bookmarks_enabled
                            || !d.workspace.search_enabled
                            || d.jump_busy(cx)
                            || d.mark_edit.is_some()
                            || !s.scope.as_ref().is_some_and(|scope| scope.current(d))
                        {
                            return false;
                        }
                        let mark = Bookmark::Search {
                            term,
                            case_sensitive: s.case,
                        };
                        main.activate_window();
                        d.place_marks(vec![MarkItem::Target(mark)], main, cx);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if !opened {
            self.search.message =
                Some("Проверьте открытые диалоги в главном окне и повторите попытку".into());
        }
    }

    pub(super) fn search_suggestions(&self, d: &Desk, cx: &Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("window-search-suggestions")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let hover = d.selected();
        let row = |i: usize, term: String, case: Option<bool>, title: String| {
            let tooltip = term.clone();
            div()
                .id(("window-query", i))
                .role(Role::Button)
                .cursor_pointer()
                .px_1()
                .py_1()
                .truncate()
                .hover(move |b| b.bg(hover))
                .child(title)
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                })
                .on_click(cx.listener(move |p, _, w, cx| {
                    let s = &mut p.search;
                    if !s.visible
                        || s.input.read(cx).is_composing()
                        || !s.input.read(cx).value().trim().is_empty()
                    {
                        return;
                    }
                    let valid = p
                        .desk
                        .read_with(cx, |d, _| {
                            let ws = &d.workspace;
                            ws.search_enabled
                                && match case {
                                    Some(case_sensitive) => {
                                        ws.bookmarks_enabled
                                            && ws.targets.contains(&Bookmark::Search {
                                                term: term.clone(),
                                                case_sensitive,
                                            })
                                    }
                                    None => {
                                        !ws.search.history_off && ws.search.recent.contains(&term)
                                    }
                                }
                        })
                        .unwrap_or(false);
                    if !valid {
                        return;
                    }
                    if let Some(case) = case {
                        s.case = case;
                    }
                    s.input.update(cx, |q, cx| {
                        q.set_value(term.clone(), w, cx);
                        q.focus(w, cx);
                        q.select_all(w, cx);
                    });
                    p.start_search(0, true, cx);
                }))
        };
        let ws = &d.workspace;
        let mut index = 0;
        if !ws.search.history_off && !ws.search.recent.is_empty() {
            list = list.child(
                div()
                    .py_2()
                    .text_color(d.accent())
                    .child("Недавние запросы"),
            );
            for term in &ws.search.recent {
                let query = term.clone();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            row(index, term.clone(), None, term.clone())
                                .min_w_0()
                                .flex_1(),
                        )
                        .child(d.forget_query_button(index, term).on_click(cx.listener(
                            move |p, _, _, cx| {
                                p.option(search_panel::Action::ForgetOne(query.clone()), cx)
                            },
                        ))),
                );
                index += 1;
            }
        }
        if ws.bookmarks_enabled
            && ws
                .targets
                .iter()
                .any(|b| matches!(b, Bookmark::Search { .. }))
        {
            list = list.child(
                div()
                    .py_2()
                    .text_color(d.accent())
                    .child("Запросы в закладках"),
            );
            for item in ws.mark_rows() {
                if let MarkItem::Target(Bookmark::Search {
                    term,
                    case_sensitive,
                }) = item.item
                {
                    let label = if item.title.is_empty() {
                        term.clone()
                    } else {
                        item.title
                    };
                    let title = if case_sensitive {
                        format!("Aa · {label}")
                    } else {
                        label
                    };
                    list = list.child(row(index, term, Some(case_sensitive), title));
                    index += 1;
                }
            }
        }
        list
    }
}
