//! Explorer can request a newly copied file before the next vault scan.
//! Wake the existing scanner. Only it can add a path to the index.
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct Queue {
    pending: VecDeque<(u64, Request)>,
    sequence: u64,
    scanned: u64,
    wake: Option<async_channel::Sender<()>>,
}

impl Queue {
    pub(crate) fn subscribe(&mut self) -> async_channel::Receiver<()> {
        let (tx, rx) = async_channel::bounded(1);
        self.wake = Some(tx);
        rx
    }

    pub(crate) fn watermark(&self) -> u64 {
        self.sequence
    }

    pub(crate) fn scanned(&mut self, through: u64, success: bool) {
        if success {
            self.scanned = through;
        } else {
            self.pending.retain(|(id, _)| *id > through);
        }
    }

    pub(crate) fn clear(&mut self) {
        // Keep the sequence monotone across cancellation and vault switches.
        self.pending.clear();
    }

    pub(crate) fn count(&self) -> usize {
        self.pending.len()
    }

    #[cfg(windows)]
    pub(super) fn push(&mut self, req: Request) -> Result<(), String> {
        if self
            .pending
            .iter()
            .any(|(_, r)| r.explorer_document() == req.explorer_document())
        {
            return Ok(());
        }
        if self.pending.len() >= 16 {
            return Err("Дождитесь открытия предыдущих документов".into());
        }
        let tx = self.wake.as_ref().ok_or("Недоступно обновление дерева")?;
        if let Err(async_channel::TrySendError::Closed(_)) = tx.try_send(()) {
            return Err("Недоступно обновление дерева".into());
        }
        self.sequence += 1;
        self.pending.push_back((self.sequence, req));
        Ok(())
    }
}

pub(crate) async fn wait_for_scan(
    timer: impl Future<Output = ()>,
    wake: &async_channel::Receiver<()>,
) {
    use std::{future::poll_fn, pin::pin, task::Poll};
    let mut timer = pin!(timer);
    let mut signal = pin!(wake.recv());
    poll_fn(|cx| {
        if signal.as_mut().poll(cx).is_ready() {
            return Poll::Ready(());
        }
        timer.as_mut().poll(cx)
    })
    .await;
}

impl Desk {
    pub(crate) fn poll_explorer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.explorer.pending.front() else {
            return;
        };
        if *id > self.explorer.scanned {
            return;
        }
        if self.mcp_dialog_open()
            || self.recovery_in_progress()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.opening_vault.is_some()
        {
            self.explorer.clear();
            self.status = self
                .appearance
                .language
                .text(
                    "Завершите действие и откройте документы повторно",
                    "Finish the current operation and reopen the documents",
                )
                .into();
        } else if let Some((_, request)) = self.explorer.pending.pop_front() {
            // Terminal dispatch. A missing file must not start another scan.
            if let Err(e) = self.apply_request(request, w, cx) {
                self.status = e;
            }
        }
        cx.notify();
    }
}
