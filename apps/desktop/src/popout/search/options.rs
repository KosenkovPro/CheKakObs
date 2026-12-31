use super::*;
use crate::search_panel::{Action, Tool};
impl Popout {
    pub(super) fn option(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let s = &mut self.search;
        let old = s.menu.take();
        if matches!(
            action,
            Action::Copy(_) | Action::CopyQuery | Action::CopyUri(_)
        ) {
            let _ = self
                .desk
                .update(cx, |d, _| d.search_panel.match_copy = None);
        }
        s.message = None;
        cx.notify();
        match action {
            Action::Toggle(m) => {
                s.menu = (old != Some(m)).then_some(m);
                s.menu_cursor = Default::default();
                s.enter = None;
            }
            Action::Operator(op) => {
                s.enter = None;
                if let Err(message) = op.insert(&s.input, w, cx) {
                    s.message = Some(message.into());
                } else {
                    self.start_search(0, true, cx);
                }
            }
            Action::CopyUri(obsidian) => {
                if !s.input.read(cx).is_composing() {
                    let term = s.input.read(cx).value();
                    if let Ok((result, lang)) = self.desk.read_with(cx, |d, _| {
                        (
                            d.v.search_uri(&term, s.case, obsidian),
                            d.appearance.language,
                        )
                    }) {
                        s.message = Some(crate::search_panel::copy_uri(result, lang, cx));
                    }
                }
            }
            Action::CopyQuery => {
                if !s.input.read(cx).is_composing() {
                    s.message = Some(crate::search_panel::copy_query(
                        &s.input.read(cx).value(),
                        s.case,
                        cx,
                    ));
                }
            }
            Action::Copy(format) => {
                let ready = !s.pending
                    && !s.input.read(cx).is_composing()
                    && s.input.read(cx).value().trim() == s.last_query;
                if let Ok((lang, output)) = self.desk.read_with(cx, |d, _| {
                    let output = s
                        .results
                        .as_ref()
                        .filter(|_| ready && s.scope.as_ref().is_some_and(|scope| scope.current(d)))
                        .and_then(|r| r.copy_in(&d.v, format));
                    (d.appearance.language, output)
                }) {
                    s.message = Some(if let Some(text) = output {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        lang.text("Результаты скопированы", "Results copied").into()
                    } else {
                        format.copy_error(lang).into()
                    });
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
            Action::Bookmark => self.bookmark_query(w, cx),
            Action::Recent(_) => {}
        }
    }
    pub(super) fn search_options(&self, d: &Desk, cx: &Context<Self>) -> Div {
        let panel = &self.search;
        let term = panel.input.read(cx).value();
        let complete = !panel.pending
            && term.trim() == panel.last_query
            && panel
                .results
                .as_ref()
                .is_some_and(|r| !r.paths.is_empty() && r.paths.len() == r.files);
        d.search_toolbar(
            &term,
            panel.case,
            panel.menu,
            panel
                .results
                .as_ref()
                .filter(|_| complete && panel.scope.as_ref().is_some_and(|scope| scope.current(d))),
            &panel.menu_cursor,
            |button, tool| {
                button.on_click(cx.listener(move |p, _, w, cx| {
                    if p.search.input.read(cx).is_composing() {
                        return;
                    }
                    match tool.clone() {
                        Tool::Option(action) => {
                            if matches!(action, Action::Toggle(_)) {
                                p.search.input.update(cx, |q, cx| q.focus(w, cx));
                            }
                            p.option(action, w, cx)
                        }
                        Tool::Case => {
                            p.search.menu = None;
                            p.search.case = !p.search.case;
                            p.start_search(0, true, cx);
                            p.search.input.update(cx, |q, cx| q.focus(w, cx));
                        }
                        Tool::Refresh => {
                            p.search.menu = None;
                            p.start_search(p.search.page, false, cx);
                        }
                    }
                    cx.notify();
                }))
            },
        )
    }
}
