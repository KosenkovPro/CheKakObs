use super::*;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Schedule {
    next: Option<Instant>,
    running: Option<Arc<BTreeSet<String>>>,
    pub(super) report: Option<vault::Result<vault::ExpirySummary>>,
}
impl Schedule {
    pub(super) fn running(&self) -> bool {
        self.running.is_some()
    }
}

impl Desk {
    pub(super) fn poll_history_expiry(&mut self, ready: bool, cx: &mut Context<Self>) {
        let Some(policy) = self.workspace.automatic_expiry() else {
            self.history_expiry.running = None;
            return;
        };
        let now = Instant::now();
        let busy = !ready
            || self.pending_save.is_some()
            || self.preferences_pending
            || self.preferences_window.is_some()
            || self.history.is_some()
            || self.recovery_in_progress()
            || self.review.is_some()
            || self.opening_vault.is_some();
        let paths = || {
            self.tabs
                .iter()
                .chain(self.linked_sources.values())
                .map(|tab| &tab.n.path)
        };
        if let Some(open) = &self.history_expiry.running {
            if busy || paths().any(|path| !open.contains(path)) {
                self.history_expiry.running = None;
                self.history_expiry.next = Some(now + Duration::from_secs(60));
            }
            return;
        }
        let next = self
            .history_expiry
            .next
            .get_or_insert_with(|| now + Duration::from_secs(60));
        if busy || now < *next {
            return;
        }
        let open = Arc::new(paths().cloned().collect::<BTreeSet<_>>());
        let ticket = Arc::downgrade(&open);
        let token = ticket.clone();
        let skip = (*open).clone();
        self.history_expiry.running = Some(open);
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            v.expire_closed_history(policy, &skip, || token.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |desk, cx| {
                let schedule = &mut desk.history_expiry;
                if !schedule
                    .running
                    .as_ref()
                    .is_some_and(|open| ticket.ptr_eq(&Arc::downgrade(open)))
                {
                    return;
                }
                schedule.running = None;
                schedule.next = Some(Instant::now() + Duration::from_secs(24 * 60 * 60));
                schedule.report = Some(result);
                cx.notify();
            });
        })
        .detach();
    }
}
