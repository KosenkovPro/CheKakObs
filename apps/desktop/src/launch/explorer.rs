//! Explorer can request a newly copied file before the next vault scan.
//! Wake the existing scanner. Only it can add a path to the index.
use super::*;
use std::collections::VecDeque;

struct Pending {
    id: u64,
    request: Request,
    // Only the first item owns the selection until the whole batch is checked.
    selection: Option<(Arc<Vec<String>>, u64)>,
}

#[derive(Default)]
pub(crate) struct Queue {
    pending: VecDeque<Pending>,
    checking: Option<Arc<()>>,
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

    pub(crate) fn request_scan(&self) {
        if let Some(tx) = &self.wake {
            let _ = tx.try_send(());
        }
    }

    pub(crate) fn watermark(&self) -> u64 {
        self.sequence
    }

    pub(crate) fn scanned(&mut self, through: u64, success: bool) {
        if success {
            self.scanned = self.scanned.max(through);
        } else {
            self.pending
                .retain(|item| item.id <= self.scanned || item.id > through);
        }
    }

    pub(crate) fn clear(&mut self) {
        // Keep the sequence monotone across cancellation and vault switches.
        self.checking = None;
        self.pending.clear();
    }

    fn reject_selection(&mut self, through: u64) {
        self.pending.retain(|item| item.id > through);
    }

    pub(crate) fn count(&self) -> usize {
        self.pending.len()
    }

    fn contains(&self, file: &str) -> bool {
        self.pending
            .iter()
            .any(|item| item.request.explorer_document() == Some(file))
    }

    pub(super) fn can_accept(&self, req: &Request) -> bool {
        let added = req
            .explorer_documents()
            .iter()
            .filter(|file| !self.contains(file))
            .count();
        self.pending.len() + added <= DOCUMENT_LIMIT
    }

    pub(super) fn push_selection(&mut self, files: Vec<String>, scan: bool) -> Result<(), String> {
        let requests = files
            .iter()
            .filter(|file| !self.contains(file))
            .map(|file| Request::document(file))
            .collect::<Result<Vec<_>, _>>()?;
        self.enqueue(requests, scan, Some(Arc::new(files)))
    }

    pub(super) fn push(&mut self, req: Request) -> Result<(), String> {
        let file = req
            .explorer_document()
            .ok_or("Ожидается путь к документу")?;
        if self.contains(file) {
            return Ok(());
        }
        self.enqueue(vec![req], true, None)
    }

    fn enqueue(
        &mut self,
        requests: Vec<Request>,
        scan: bool,
        mut selection: Option<Arc<Vec<String>>>,
    ) -> Result<(), String> {
        if requests.is_empty() {
            return Ok(());
        }
        if self.pending.len() + requests.len() > DOCUMENT_LIMIT {
            return Err("Дождитесь открытия предыдущих документов".into());
        }
        // Never advance the watermark past an earlier unscanned file.
        let ready = !scan && (self.pending.is_empty() || self.scanned == self.sequence);
        if !ready {
            let tx = self.wake.as_ref().ok_or("Недоступно обновление дерева")?;
            if let Err(async_channel::TrySendError::Closed(_)) = tx.try_send(()) {
                return Err("Недоступно обновление дерева".into());
            }
        }
        let through = self.sequence + requests.len() as u64;
        for request in requests {
            self.sequence += 1;
            self.pending.push_back(Pending {
                id: self.sequence,
                request,
                selection: selection.take().map(|files| (files, through)),
            });
        }
        if ready {
            self.scanned = self.sequence;
        }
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
    fn check_explorer_selection(
        &mut self,
        files: Arc<Vec<String>>,
        through: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ticket = Arc::new(());
        self.explorer.checking = Some(ticket.clone());
        let cancel = Arc::downgrade(&ticket);
        let vault = self.v.clone();
        let snapshot = Arc::downgrade(&vault);
        let main = w.window_handle();
        self.status = format!(
            "{} · {}",
            self.appearance.language.text(
                "Проверяем документы…  Esc для отмены",
                "Checking documents…  Esc to cancel"
            ),
            files.len()
        );
        let checking_status = self.status.clone();
        let job = cx.background_executor().spawn(async move {
            vault.check_shell_documents(&files, || cancel.strong_count() == 0)
        });
        let owner = Arc::downgrade(&ticket);
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = main.update(cx, |_, w, cx| {
                let _ = this.update(cx, |desk, cx| {
                    let Some(current) = owner.upgrade() else {
                        return;
                    };
                    if !desk
                        .explorer
                        .checking
                        .as_ref()
                        .is_some_and(|id| Arc::ptr_eq(id, &current))
                    {
                        return;
                    }
                    desk.explorer.checking = None;
                    if desk.status == checking_status {
                        desk.status.clear();
                        cx.notify();
                    }
                    if !snapshot.ptr_eq(&Arc::downgrade(&desk.v)) || desk.move_progress.is_some() {
                        // A newer index must pass its own check on the next tick.
                        return;
                    }
                    if let Err(message) = result {
                        desk.explorer.reject_selection(through);
                        desk.status = message;
                        cx.notify();
                        return;
                    }
                    if let Some(first) = desk.explorer.pending.front_mut() {
                        first.selection = None;
                    }
                    desk.poll_explorer(w, cx);
                });
            });
        })
        .detach();
    }

    pub(crate) fn poll_explorer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.explorer.pending.front() else {
            return;
        };
        if first.id > self.explorer.scanned || self.explorer.checking.is_some() {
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
        } else if let Some((files, through)) = first.selection.clone() {
            self.check_explorer_selection(files, through, w, cx);
        } else if let Some(Pending { request, .. }) = self.explorer.pending.pop_front() {
            // Terminal dispatch. A missing file must not start another scan.
            if let Err(e) = self.apply_request(request, w, cx) {
                self.status = e;
            }
            // Let the UI paint and accept Esc between documents. The normal
            // timer remains a fallback when a window stops drawing frames.
            if let Some(next) = self.explorer.pending.front().map(|item| item.id)
                && next <= self.explorer.scanned
            {
                let owner = cx.weak_entity();
                w.on_next_frame(move |w, cx| {
                    let _ = owner.update(cx, |desk, cx| {
                        if desk.move_progress.is_none()
                            && desk
                                .explorer
                                .pending
                                .front()
                                .is_some_and(|item| item.id == next)
                        {
                            desk.poll_explorer(w, cx);
                        }
                    });
                });
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_batch_and_refresh_queue_preserve_order_and_capacity() {
        let urls: Vec<_> = (0..DOCUMENT_LIMIT)
            .map(|i| format!("file:///notes/{i}.md"))
            .collect();
        assert_eq!(
            system_batch([urls[0].clone(), "https://example.org".into()]),
            (vec![], 2)
        );
        let mut oversized = urls.clone();
        oversized.push("file:///notes/extra.md".into());
        assert_eq!(system_batch(oversized), (vec![], DOCUMENT_LIMIT + 1));
        assert_eq!(
            system_batch([urls[0].clone(), format!("file:///{}", "a".repeat(32768))]),
            (vec![], 2)
        );
        let (batch, skipped) = system_batch(urls);
        assert_eq!(batch.len(), DOCUMENT_LIMIT);
        assert_eq!(skipped, 0);
        let document = |i| {
            let path = if cfg!(windows) {
                format!(r"C:\notes\{i}.md")
            } else {
                format!("/notes/{i}.md")
            };
            Request::document(&path).unwrap()
        };
        let mut queue = Queue::default();
        let _wake = queue.subscribe();
        for (i, url) in batch.iter().enumerate() {
            assert_eq!(url, &format!("file:///notes/{i}.md"));
            let req = document(i);
            assert!(queue.can_accept(&req));
            queue.push(req).unwrap();
        }
        assert!(queue.can_accept(&document(0)));
        queue.push(document(0)).unwrap();
        assert_eq!(queue.count(), DOCUMENT_LIMIT);
        assert!(!queue.can_accept(&document(DOCUMENT_LIMIT)));
        assert!(queue.push(document(DOCUMENT_LIMIT)).is_err());
        queue.clear();
        assert!(queue.can_accept(&document(DOCUMENT_LIMIT)));
    }

    #[test]
    fn finder_and_relay_use_the_same_document_selection() {
        let root = if cfg!(windows) {
            "file:///C:/notes/"
        } else {
            "file:///notes/"
        };
        let a = format!("{root}A%20B.md");
        let b = format!("{root}C.canvas");
        let args = system_arguments(vec![a.clone(), b, a.clone()]);
        let event = system_event_request(&args).unwrap();
        let routed = parse_request(&args).unwrap().unwrap();
        assert_eq!(event.explorer_documents(), routed.explorer_documents());
        assert_eq!(event.explorer_documents().len(), 2);
        assert!(event.explorer_documents()[0].ends_with("A B.md"));
        assert!(
            system_event_request(&system_arguments(vec![
                a.clone(),
                "chekakobs://daily".into()
            ]))
            .is_err()
        );
        assert!(
            system_event_request(&system_arguments(vec![a, format!("{root}bad%2Fname.md")]))
                .is_err()
        );
        let large = system_arguments(vec![format!("{root}{}.md", "a".repeat(30_000)); 9]);
        assert!(system_event_request(&large).is_err());
        assert!(parse_request(&large).is_err());
    }

    #[test]
    fn selection_is_validated_before_queueing_and_keeps_scan_order() {
        let path = |name: &str| {
            if cfg!(windows) {
                format!(r"C:\notes\{name}.md")
            } else {
                format!("/notes/{name}.md")
            }
        };
        let files = vec![path("A"), path("B"), path("A")];
        let request = Request::documents(&files).unwrap();
        assert_eq!(request.explorer_documents(), &files[..2]);
        assert!(Request::documents(&[path("A"), "chekakobs://daily".into()]).is_err());
        let mut q = Queue::default();
        let _wake = q.subscribe();
        q.push_selection(request.explorer_documents().to_vec(), false)
            .unwrap();
        q.scanned(0, true);
        assert_eq!(q.scanned, 2);
        q.push(Request::document(&path("C")).unwrap()).unwrap();
        let through = q.watermark();
        q.push_selection(vec![path("D"), path("B")], false).unwrap();
        assert_eq!(q.scanned, 2);
        assert_eq!(q.count(), 4);
        q.scanned(through, false);
        assert_eq!(q.count(), 3);
        let through = q.pending.front().unwrap().selection.as_ref().unwrap().1;
        q.reject_selection(through);
        assert_eq!(q.count(), 1);
        assert!(q.pending.front().unwrap().selection.is_some());
        assert_eq!(
            q.pending.back().unwrap().request.explorer_document(),
            Some(path("D").as_str())
        );
    }
}
