use super::*;

pub(super) struct Expiry {
    pub(super) plan: Arc<vault::HistoryPlan>,
    pub(super) start: usize,
    pub(super) base: Option<usize>,
    pub(super) scroll: ScrollHandle,
}

impl WindowHistory {
    pub(super) fn list_visible(&self) -> bool {
        !self.loading && self.preview.is_none() && !self.dates.open && self.expiry.is_none()
    }
    pub(super) fn can_preview(&self, policy: vault::Retention) -> bool {
        self.list_visible()
            && !self.interrupted
            && !self.items.is_empty()
            && policy != vault::Retention::Unlimited
    }
    pub(super) fn can_apply(&self, policy: vault::Retention) -> bool {
        !self.interrupted
            && self.preview.is_none()
            && !self.loading
            && self.expiry.as_ref().is_some_and(|e| {
                e.plan.retention() == policy
                    && e.plan.path() == self.path
                    && e.plan.revision() == self.revision
                    && !e.plan.entries().is_empty()
            })
    }
}

impl Desk {
    pub(crate) fn invalidate_window_history(&mut self, path: Option<&str>) {
        for rail in self.window_mentions.values_mut() {
            if rail
                .history
                .as_ref()
                .is_some_and(|s| path.is_none_or(|p| s.path == p))
            {
                rail.history = None;
            }
        }
    }

    pub(super) fn local_history(&self, h: AnyWindowHandle, s: &WindowHistory, cx: &App) -> bool {
        Target::current(self, h) == Some(Target::Editor(s.owner))
            && self.window_tab(h).is_some_and(|t| {
                s.matches(t) && !t.opening && t.conflict.is_none() && !t.e.read(cx).is_composing()
            })
    }

    pub(super) fn window_expiry_action(
        &mut self,
        h: AnyWindowHandle,
        key: &std::sync::Weak<()>,
        action: Action,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if matches!(action, Action::ApplyExpiry | Action::RecoverExpiry)
            && (!self.finish_periodic(cx) || self.wait_for_recovery(cx))
        {
            return Err(STALE);
        }
        let policy = self.workspace.retention;
        let s = self
            .window_mentions
            .get(&h.window_id())
            .and_then(|r| r.history.as_ref())
            .ok_or(STALE)?;
        if !self.local_history(h, s, cx) {
            return Err("Focus the original note and resolve any conflict first");
        }
        let s = self.history_request(h, key).ok_or(STALE)?;
        let path = s.path.clone();
        match action {
            Action::PreviewExpiry if s.can_preview(policy) => {
                s.stamp = Arc::new(());
                s.loading = true;
                s.planning_expiry = true;
                s.error = None;
                let request = Arc::downgrade(&s.stamp);
                let v = self.v.clone();
                let job = cx
                    .background_executor()
                    .spawn(async move { v.plan_history_cleanup(&path, policy) });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |d, cx| {
                        let current = d.workspace.retention;
                        let Some(s) = d.history_request(h, &request) else {
                            return;
                        };
                        s.loading = false;
                        s.planning_expiry = false;
                        s.stamp = Arc::new(());
                        match result {
                            Ok(plan)
                                if plan.path() == s.path
                                    && plan.retention() == current
                                    && plan.revision() == s.revision =>
                            {
                                s.expiry = Some(Expiry {
                                    plan: Arc::new(plan),
                                    start: 0,
                                    base: None,
                                    scroll: ScrollHandle::new(),
                                });
                            }
                            Ok(_) => {
                                s.error = Some(
                                    "Заметка или срок хранения изменились. Обновите список.".into(),
                                )
                            }
                            Err(e) => s.error = Some(e),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Action::ApplyExpiry if s.can_apply(policy) => {
                let plan = s.expiry.take().ok_or(STALE)?.plan;
                s.loading = true;
                s.stamp = Arc::new(());
                self.history_job(
                    "Очистка истории версий…",
                    path,
                    move |v| {
                        v.apply_history_cleanup(&plan)
                            .map(|count| format!("Удалено старых версий · {count}"))
                    },
                    cx,
                );
            }
            Action::RecoverExpiry if s.list_visible() && s.interrupted => {
                s.loading = true;
                s.stamp = Arc::new(());
                self.history_job(
                    "Восстановление истории…",
                    path.clone(),
                    move |v| {
                        v.recover_history_cleanup(&path)
                            .map(|count| format!("Восстановлено снимков · {count}"))
                    },
                    cx,
                );
            }
            _ => return Err(STALE),
        }
        cx.notify();
        Ok(())
    }
}
