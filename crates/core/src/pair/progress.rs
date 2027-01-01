use super::{Result, Vault, preferences};
use std::path::PathBuf;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncState {
    pub paused: bool,
    pub generation: u64,
}

impl Vault {
    pub fn sync_state(&self) -> Result<SyncState> {
        preferences::read(&self.state_dir("sync-control", &self.root)?)
    }

    pub fn set_sync_paused(&self, before: SyncState, paused: bool) -> Result<SyncState> {
        let dir = self.state_dir("sync-control", &self.root)?;
        if before.paused == paused {
            if self.sync_state()? != before {
                return Err("Состояние синхронизации изменилось".into());
            }
            return Ok(before);
        }
        let next = SyncState {
            paused,
            generation: before
                .generation
                .checked_add(1)
                .ok_or("Недоступен номер изменения")?,
        };
        preferences::store(&dir, &before, &next)?;
        Ok(next)
    }

    pub fn sync_transfer(&self) -> Result<Progress> {
        let dir = self.state_dir("sync-control", &self.root)?;
        let state: SyncState = preferences::read(&dir)?;
        if state.paused {
            return Err("Синхронизация приостановлена".into());
        }
        Ok(Progress {
            transfer: Some((dir, state)),
            ..Progress::default()
        })
    }
}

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
    transfer: Option<(PathBuf, SyncState)>,
    cancel: AtomicBool,
    state: Mutex<Status>,
}
impl Progress {
    pub(crate) fn transfer_guard(&self, local: &Vault) -> Result<TransferGuard<'_>> {
        let dir = local.state_dir("sync-control", &local.root)?;
        let state: SyncState = preferences::read(&dir)?;
        if state.paused
            || self
                .transfer
                .as_ref()
                .is_some_and(|(path, original)| path != &dir || *original != state)
        {
            self.stop();
        }
        self.check()?;
        Ok(TransferGuard {
            progress: self,
            dir,
            state,
        })
    }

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

// Check only at transaction boundaries. A file already being written must
// finish together with its recovery record. A quick off/on invalidates
// the old batch even if it missed the pause between two files.
pub(crate) struct TransferGuard<'a> {
    progress: &'a Progress,
    dir: PathBuf,
    state: SyncState,
}

impl TransferGuard<'_> {
    pub(crate) fn stopping(&self) -> bool {
        if preferences::read::<SyncState>(&self.dir).ok() != Some(self.state) {
            self.progress.stop();
        }
        self.progress.stopping()
    }
    pub(crate) fn check(&self) -> Result<()> {
        if self.stopping() {
            return self.progress.check();
        }
        Ok(())
    }
}
