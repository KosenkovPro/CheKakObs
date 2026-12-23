//! Windows-only measurements in the release test executable. No vault edits.
use super::{Desk, PASSED, TREE_POINTS};
use gpui::{
    App, Entity, PlatformInput, ScrollDelta, ScrollEvent, ScrollStrategy, Window, point, px,
};
use std::sync::{OnceLock, atomic::Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::{
    ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
    Threading::GetCurrentProcess,
};

static START: OnceLock<(usize, Instant)> = OnceLock::new();
pub(super) fn run_fixture(size: usize) {
    assert!(matches!(size, 100 | 10000 | 100000));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/generated")
        .join(size.to_string());
    assert!(root.join("Book000/Page000000.md").is_file());
    START.set((size, Instant::now())).unwrap();
    super::run(Some(root));
}

pub(super) fn memory() -> PROCESS_MEMORY_COUNTERS_EX {
    let mut m = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the pseudo-handle is for this process, cb includes the EX fields
    // and the pointer refers to a writable structure for the duration of the call.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            m.cb,
        )
    };
    assert_ne!(ok, 0);
    m
}

pub(super) fn start(desk: &Entity<Desk>, w: &Window) -> bool {
    let Some(&(notes, started)) = START.get() else {
        return false;
    };
    let probe = Probe {
        desk: desk.clone(),
        notes,
        rows: notes + notes.div_ceil(1000),
        started,
        step: 0,
        expected: 1,
    };
    w.on_next_frame(move |w, cx| probe.frame(w, cx));
    true
}

struct Probe {
    desk: Entity<Desk>,
    notes: usize,
    rows: usize,
    started: Instant,
    step: usize,
    expected: usize,
}
impl Probe {
    fn frame(mut self, w: &mut Window, cx: &mut App) {
        let elapsed = self.started.elapsed();
        let state = self.desk.read(cx);
        let scroll = state.tree_scroll.0.borrow().base_handle.clone();
        let bounds = scroll.bounds();
        let (ready, count) = TREE_POINTS.with_borrow(|p| {
            let visible = p
                .range(100..100 + self.rows)
                .filter(|(_, pos)| bounds.contains(pos))
                .count();
            let ready = p.get(&(100 + self.expected)).is_some_and(|pos| {
                bounds.contains(pos)
                    && (!(1..=100).contains(&self.step)
                        || (pos.y - bounds.top() - px(15.)).abs() < px(3.))
            });
            (ready, visible)
        });
        if !ready || state.paths.len() != self.rows {
            assert!(
                elapsed < Duration::from_secs(30),
                "tree step {}, expected {}, paths {}, offset {:?}",
                self.step,
                self.expected,
                state.paths.len(),
                scroll.offset()
            );
            w.on_next_frame(move |w, cx| self.frame(w, cx));
            return;
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        assert!(count > 1 && count < 100);
        if self.step == 0 {
            assert_eq!(state.paths[1], "Book000/Page000000.md");
            let last = self.notes - 1;
            assert_eq!(
                state.paths.last().unwrap(),
                &format!("Book{:03}/Page{last:06}.md", last / 1000)
            );
            println!(
                "tree_window,{},{:?},{:?},{}",
                self.notes,
                w.viewport_size(),
                bounds.size,
                w.scale_factor()
            );
        }
        let kind = match self.step {
            0 => "start",
            1..=100 => "wheel",
            101..=120 => "jump",
            121..=130 => "refresh",
            _ => "rebuild",
        };
        let m = memory();
        println!(
            "tree_sample,{},{kind},{},{},{},{},{},{},{},{}",
            self.notes,
            self.step,
            elapsed.as_micros(),
            self.rows,
            count,
            self.expected,
            m.WorkingSetSize,
            m.PrivateUsage,
            m.PeakWorkingSetSize
        );
        if self.step == 140 {
            PASSED.store(true, Ordering::SeqCst);
            w.remove_window();
            return;
        }
        self.step += 1;
        TREE_POINTS.with_borrow_mut(|p| p.clear());
        self.started = Instant::now();
        match self.step {
            1..=100 => {
                // Each wheel step moves by three rows. Require the new top row
                // to be painted in its new position before recording a sample.
                let n = self.step % 20;
                self.expected = 3 * n.min(20 - n);
                let dy = if n != 0 && n <= 10 { -90. } else { 90. };
                w.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: bounds.center(),
                        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                        ..Default::default()
                    }),
                    cx,
                );
            }
            101..=120 => {
                let slot = (self.step - 100) * 7 % 20;
                self.expected = slot * (self.rows - 1) / 19;
                state
                    .tree_scroll
                    .scroll_to_item_strict(self.expected, ScrollStrategy::Center);
                w.refresh();
            }
            _ => {
                self.expected = 1;
                self.desk.update(cx, |s, cx| {
                    let old = std::rc::Rc::downgrade(&s.paths);
                    if self.step > 130 {
                        s.tree_cache = None;
                    }
                    s.refresh(cx);
                    assert_eq!(
                        old.ptr_eq(&std::rc::Rc::downgrade(&s.paths)),
                        self.step <= 130
                    );
                });
            }
        }
        w.on_next_frame(move |w, cx| self.frame(w, cx));
    }
}
