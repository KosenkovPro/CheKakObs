use super::Result;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Opening,
    Comparing,
    Preparing,
    Writing,
    Finishing,
}

#[derive(Default, Clone, PartialEq, Eq)]
pub struct Status {
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
    pub path: String,
    pub stopped: bool,
    pub committed: bool,
}

// A single snapshot per operation. Slow clients never enqueue paths or file contents.
#[derive(Default)]
pub struct Progress {
    cancel: AtomicBool,
    state: Mutex<Status>,
}
impl Progress {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn stopping(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    pub fn status(&self) -> Status {
        self.state.lock().unwrap().clone()
    }
    pub(super) fn check(&self) -> Result<()> {
        if self.stopping() {
            self.state.lock().unwrap().stopped = true;
            return Err("Остановлено до записи изменений".into());
        }
        Ok(())
    }
    pub(super) fn update(&self, phase: Phase, done: usize, total: usize, path: &str) {
        let mut state = self.state.lock().unwrap();
        state.phase = phase;
        state.done = done;
        state.total = total;
        path.clone_into(&mut state.path);
        if matches!(phase, Phase::Writing | Phase::Finishing) {
            state.committed = true;
        }
    }
    pub(super) fn interrupted(&self) -> Result<usize> {
        self.state.lock().unwrap().stopped = true;
        Err("Синхронизация остановлена между файлами".into())
    }
}
