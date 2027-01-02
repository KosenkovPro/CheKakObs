use super::*;
use crate::conflict::Action;

pub(super) fn old() -> String {
    format!(
        "{}Хвост без перевода строки",
        "Предыдущая версия 🧭\n".repeat(160)
    )
}
struct Probe {
    desk: Entity<Desk>,
    stage: usize,
    wait: usize,
    slot: Option<vault::Draft>,
    target: usize,
    switched: bool,
    ready: bool,
}
pub(super) fn start(desk: Entity<Desk>, w: &mut Window) {
    w.on_next_frame(move |w, cx| {
        let mut slot = None;
        desk.update(cx, |s, cx| {
            if s.history.is_some() {
                s.action(Cmd::History, w, cx);
            }
            s.v.checkpoint("A.md", "Подсказка", &mut slot).unwrap();
            s.open("A.md".into(), w, cx);
            assert_eq!(s.tabs[s.active].n.path, "A.md");
            assert!(s.review.is_none());
            assert!(s.sidebar.history_request.is_some());
            assert!(s.history.is_none());
        });
        Probe {
            desk,
            stage: 0,
            wait: 0,
            slot,
            target: 0,
            switched: false,
            ready: false,
        }
        .step(w)
    })
}
impl Probe {
    fn step(mut self, w: &mut Window) {
        let entry = 20000 + self.target;
        let ids = [
            19992, 19991, 19990, 20000, 156106, 156100, 156101, 19990, 19992, entry, 156103,
            156105, 156105, 156102, 156105, 156101, entry, 156106,
        ];
        let n = self.stage;
        if !self.ready && n < ids.len() {
            MERGE_POINT.with(|p| p.set((ids[n], None)))
        }
        w.refresh();
        w.on_next_frame(move |w, cx| {
            assert_ne!(
                w.display(cx).unwrap().id(),
                cx.primary_display().unwrap().id()
            );
            let s = self.desk.read(cx);
            if n == 0 && self.slot.is_some() && s.sidebar.history_request.is_none() {
                assert!(s.history.is_none());
                assert_eq!(s.status, "A.md · Есть черновик в истории");
                self.slot.take().unwrap().clear().unwrap();
                self.desk.update(cx, |s, cx| {
                    s.action(Cmd::History, w, cx);
                    assert!(s.sidebar.history_request.is_some());
                    assert!(s.history.as_ref().unwrap().is_empty());
                });
                self.wait = 0;
                return self.step(w);
            }
            // live_click delivers MouseUp on the following frame.
            if self.wait > 0 && matches!(n, 4 | 10 | 17) {
                assert!(
                    s.review.is_some(),
                    "No snapshot after click, stage {n}, status {}",
                    s.status
                );
            }
            if n == ids.len() {
                if s.review.is_some() {
                    assert!(self.wait < 300, "Restore did not finish: {}", s.status);
                    self.wait += 1;
                    return self.step(w);
                }
                assert!(s.review.is_none());
                assert_eq!(s.tabs[s.active].n.text, old());
                assert_eq!(s.v.read("A.md").unwrap().text, BASE);
                PASSED.store(true, Ordering::SeqCst);
                w.remove_window();
                return;
            }
            // Do not reuse hitboxes from the list before an async reload.
            // Arm the click only after the new model has had a full paint.
            let loaded = s.sidebar.history_request.is_none()
                && (n != 5 || !s.review.as_ref().unwrap().notice.is_empty())
                && (n != 6 || s.review.as_ref().unwrap().history_text().is_some());
            if !self.ready || !loaded || MERGE_POINT.with(|p| p.get().1.is_none()) {
                self.ready = loaded;
                MERGE_POINT.with(|p| p.set((ids[n], None)));
                assert!(
                    self.wait < 300,
                    "history step {n}, button {}, ready={loaded}, review={}, status={}",
                    ids[n],
                    s.review.is_some(),
                    s.status
                );
                self.wait += 1;
                return self.step(w);
            }
            let scroll = s.sidebar.history_scroll.0.borrow().base_handle.clone();
            assert!(!s.v.contains_note("A — копия 1.md"));
            let pos = MERGE_POINT.with(|p| p.get().1.unwrap());
            match n {
                0 => {
                    let items = s.history.as_ref().unwrap();
                    assert_eq!(items.len(), 126);
                    self.target = items
                        .iter()
                        .position(|entry| s.v.snapshot_text("A.md", entry).unwrap() == old())
                        .unwrap();
                    assert!(self.target >= 100);
                }
                1 | 9 => {
                    assert!(scroll.offset().y < gpui::px(-3000.));
                    if n == 9 {
                        assert!(scroll.bounds().contains(&pos));
                    }
                }
                2 => {
                    assert_eq!(scroll.offset().y, gpui::px(0.));
                    s.v.checkpoint("A.md", "До", &mut self.slot).unwrap();
                }
                3 => assert!(s.history.as_ref().unwrap()[0].draft),
                4 => {
                    assert_eq!(s.review.as_ref().unwrap().history_text(), Some("До"));
                    s.v.checkpoint("A.md", "После", &mut self.slot).unwrap();
                }
                5 => assert!(
                    s.review
                        .as_ref()
                        .unwrap()
                        .notice
                        .contains("Черновик изменился")
                ),
                6 => {
                    assert_eq!(s.review.as_ref().unwrap().history_text(), Some("После"));
                    assert_eq!(
                        s.v.snapshot_text("A.md", &s.history.as_ref().unwrap()[0])
                            .unwrap(),
                        "После"
                    );
                    self.slot.take().unwrap().clear().unwrap();
                }
                8 => {
                    assert!(!s.history.as_ref().unwrap()[0].draft);
                    if !self.switched {
                        self.desk.update(cx, |s, cx| {
                            s.action(Cmd::ReloadHistory, w, cx);
                            let previous = std::sync::Arc::downgrade(
                                s.sidebar.history_request.as_ref().unwrap(),
                            );
                            s.open(OUTLINE_NOTE.into(), w, cx);
                            assert!(s.history.as_ref().unwrap().is_empty());
                            assert!(previous.upgrade().is_none());
                            let other = std::sync::Arc::downgrade(
                                s.sidebar.history_request.as_ref().unwrap(),
                            );
                            s.open("A.md".into(), w, cx);
                            assert!(other.upgrade().is_none());
                            assert!(s.history.as_ref().unwrap().is_empty());
                            assert!(s.sidebar.history_request.is_some());
                        });
                        self.switched = true;
                        self.ready = false;
                        self.wait = 0;
                        return self.step(w);
                    }
                    let entries = s.history.as_ref().unwrap();
                    assert_eq!(entries.len(), 126);
                    assert!(entries.iter().all(|item| item.path == "A.md"));
                }
                10..=15 => {
                    assert!(s.review.as_ref().unwrap().notice.is_empty());
                    // The history cursor is independent of the merge review page.
                    // Check each actual click through the desktop MCP view.
                    let state = self.desk.update(cx, |s, cx| {
                        s.mcp_history_preview(
                            &mut Default::default(),
                            "",
                            &serde_json::json!({}),
                            w,
                            cx,
                        )
                        .unwrap()
                    });
                    assert_eq!(state["phase"], "preview");
                    assert_eq!(
                        state["mode"],
                        if (11..=13).contains(&n) {
                            "text"
                        } else {
                            "diff"
                        }
                    );
                    assert_eq!(state["page"], [0, 0, 1, 2, 0, 1][n - 10]);
                }
                17 => {
                    self.desk
                        .update(cx, |s, cx| s.action(Cmd::Review(Action::Merge), w, cx));
                    assert!(self.desk.read(cx).review.is_some());
                }
                _ => assert!(s.review.is_none()),
            }
            live_click(pos, false, w, cx);
            self.ready = false;
            self.stage += 1;
            self.wait = 0;
            self.step(w)
        });
    }
}
