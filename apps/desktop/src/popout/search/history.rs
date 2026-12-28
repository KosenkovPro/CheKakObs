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

    pub(super) fn pick_search_suggestion(&mut self, pick: search_panel::Pick,w:&mut Window,cx:&mut Context<Self>) {
        use search_panel::Pick;
        let s = &self.search;
        if !s.visible || s.input.read(cx).is_composing() || !s.input.read(cx).value().trim().is_empty() || s.menu.is_some() {
            return;
        }
        match pick {
            Pick::Run(item) => {
                if self.desk.read_with(cx,|d,_|d.workspace.search_enabled && d.search_suggestion_rows().contains(&item)).unwrap_or(false) {
                    self.saved_search(item.term, item.case.unwrap_or(self.search.case),w,cx);
                }
            }
            Pick::Forget(term) => self.option(search_panel::Action::ForgetOne(term),w,cx),
            Pick::Handled => {}
        }
        cx.notify();
    }

    pub(super) fn search_suggestions(&self, d:&Desk, cx:&Context<Self>) -> impl IntoElement {
        d.suggestion_list(&self.search.suggestions,|button,pick| {
            button.on_click(cx.listener(move|p,_,w,cx|p.pick_search_suggestion(pick.clone(),w,cx)))
        })
    }
}
