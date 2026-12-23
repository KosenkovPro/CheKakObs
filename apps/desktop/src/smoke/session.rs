//! Repeat the ordinary P1 route without restarting GPUI between vaults.
use super::{App, Window, scripted_key, tree_bench};
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
};

pub(super) struct Session {
    pairs: usize,
    completed: usize,
    start: Option<Instant>,
    previous: Option<(Instant, u64)>,
}

fn resources() -> (u64, u32) {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut handles = 0;
    // SAFETY: this process's pseudo-handle is valid; all outputs point at
    // disjoint initialized records of the requested type.
    unsafe {
        let process = GetCurrentProcess();
        assert_ne!(
            GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user),
            0
        );
        assert_ne!(GetProcessHandleCount(process, &mut handles), 0);
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    ((ticks(kernel) + ticks(user)) / 10, handles)
}
impl Session {
    pub(super) fn new() -> Self {
        let pairs = std::env::var("CK_SESSION_PAIRS").map_or(1, |s| s.parse::<usize>().unwrap());
        assert!((1..=240).contains(&pairs));
        Self {
            pairs,
            completed: 0,
            start: None,
            previous: None,
        }
    }
    pub(super) fn extra_ticks(&self) -> usize {
        (self.pairs - 1) * 150
    }
    pub(super) fn route(&self) -> usize {
        self.completed
    }
    pub(super) fn begin(&mut self, pass: usize) {
        assert_eq!(self.completed % 2, pass);
        if self.pairs == 1 {
            return;
        }
        let (cpu, handles) = resources();
        let now = Instant::now();
        if self.start.is_none() {
            self.start = Some(now);
            println!(
                "session_start,{},{},{}",
                std::process::id(),
                self.pairs,
                handles
            );
        }
        self.previous = Some((now, cpu));
    }
    pub(super) fn send(&self, stage: usize, key: &'static str, w: &mut Window) {
        let run = self.completed + 1;
        let measure = self.pairs > 1;
        w.on_next_frame(move |w, cx: &mut App| {
            let at = Instant::now();
            scripted_key(key, w, cx);
            if measure {
                let dispatch = at.elapsed().as_micros();
                w.on_next_frame(move |_, _| {
                    println!(
                        "session_key,{run},{stage},{dispatch},{}",
                        at.elapsed().as_micros()
                    );
                });
                w.refresh();
            }
        });
    }
    pub(super) fn finish(&mut self) -> bool {
        self.completed += 1;
        if let Some(start) = self.start {
            let (last, before) = self.previous.take().unwrap();
            let (cpu, handles) = resources();
            let now = Instant::now();
            let mem = tree_bench::memory();
            println!(
                "session_route,{},{},{},{},{},{},{},{}",
                self.completed,
                now.duration_since(start).as_micros(),
                now.duration_since(last).as_micros(),
                cpu - before,
                mem.WorkingSetSize,
                mem.PrivateUsage,
                mem.PeakWorkingSetSize,
                handles
            );
        }
        self.completed == 2 * self.pairs
    }
}
