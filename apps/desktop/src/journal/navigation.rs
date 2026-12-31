use super::*;

pub(crate) enum DailyAnchor {
    Date(String, Arc<std::sync::atomic::AtomicBool>),
    Document(WindowId, String),
}

impl Desk {
    pub(crate) fn lookup_daily(
        &mut self,
        anchor: DailyAnchor,
        next: bool,
        w: &Window,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Desk, Option<vault::Result<String>>, &mut Window, &mut Context<Desk>)
        + 'static,
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let cancel = match &anchor {
            DailyAnchor::Date(_, token) => token.clone(),
            DailyAnchor::Document(id, _) => {
                self.daily_lookup
                    .retain(|_, token| token.strong_count() > 0);
                let token = Arc::new(AtomicBool::new(false));
                if let Some(previous) = self
                    .daily_lookup
                    .insert(*id, Arc::downgrade(&token))
                    .and_then(|old| old.upgrade())
                {
                    previous.store(true, Ordering::Relaxed);
                }
                token
            }
        };
        let window = w.window_handle();
        let epoch = Arc::downgrade(&self.window_epoch);
        let snapshot = Arc::downgrade(&self.v);
        let vault = self.v.clone();
        let journal = self.workspace.journal.clone();
        let stop = cancel.clone();
        let job = cx.background_executor().spawn(async move {
            let cancelled = || stop.load(Ordering::Relaxed);
            let result = match anchor {
                DailyAnchor::Date(date, _) => {
                    vault.adjacent_daily_date_until(&journal, &date, next, cancelled)
                }
                DailyAnchor::Document(_, path) => {
                    vault.nearby_daily_until(&journal, &path, next, cancelled)
                }
            };
            (journal, result)
        });
        cx.spawn(async move |this, cx| {
            let (journal, result) = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |d, cx| {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let current = epoch.ptr_eq(&Arc::downgrade(&d.window_epoch))
                        && snapshot.ptr_eq(&Arc::downgrade(&d.v))
                        && journal == d.workspace.journal;
                    finish(d, current.then_some(result), w, cx);
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(super) fn nearby_command(
        &mut self,
        current: Option<String>,
        next: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let target = |d: &Desk| {
            (
                d.tabs
                    .get(d.active)
                    .map(|t| (t.e.entity_id(), t.n.path.clone())),
                d.selected_link(false)
                    .map(|link| (link.visit_id, link.path(d).to_owned())),
                d.empty_index()
                    .map(|i| (i, popout::linked::SlotIdentity::at(&d.main_links[0], i))),
                d.graph.as_ref().map(|g| g.tab_key()),
                d.active_file_path(),
            )
        };
        let source = target(self);
        let web = self.current_web_key();
        let group = Arc::downgrade(&self.main_links[0].group);
        let anchor =
            DailyAnchor::Document(w.window_handle().window_id(), current.unwrap_or_default());
        self.lookup_daily(anchor, next, w, cx, move |d, result, w, cx| {
            let same_web = match (&web, d.current_web_key()) {
                (None, None) => true,
                (Some(old), Some(active)) => old.ptr_eq(&active),
                _ => false,
            };
            if !same_web
                || !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                || target(d) != source
                || d.jump_busy(cx)
                || d.mcp_dialog_open()
            {
                return;
            }
            match result {
                Some(Ok(path)) if d.v.contains_note(&path) => d.edit_note(path, w, cx),
                Some(Err(message)) => d.status = message,
                _ => {
                    d.status = d
                        .appearance
                        .language
                        .text(
                            "Дневник изменился. Повторите переход",
                            "Journal changed. Try again",
                        )
                        .into()
                }
            }
        });
    }
}
