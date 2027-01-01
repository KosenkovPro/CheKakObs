use super::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub enum SnapshotInterval {
    #[default]
    EverySave,
    Minute,
    FiveMinutes,
    TenMinutes,
    FifteenMinutes,
    HalfHour,
    Hour,
}
impl SnapshotInterval {
    pub const OPTIONS: [(&'static str, Self); 7] = [
        ("0", Self::EverySave),
        ("1", Self::Minute),
        ("5", Self::FiveMinutes),
        ("10", Self::TenMinutes),
        ("15", Self::FifteenMinutes),
        ("30", Self::HalfHour),
        ("60", Self::Hour),
    ];
    pub fn minutes(self) -> u64 {
        match self {
            Self::EverySave => 0,
            Self::Minute => 1,
            Self::FiveMinutes => 5,
            Self::TenMinutes => 10,
            Self::FifteenMinutes => 15,
            Self::HalfHour => 30,
            Self::Hour => 60,
        }
    }
    pub fn next_period(self) -> Self {
        Self::OPTIONS
            .iter()
            .map(|(_, i)| *i)
            .find(|i| i.minutes() > self.minutes())
            .unwrap_or_default()
    }
    pub fn every_save(&self) -> bool {
        *self == Self::EverySave
    }
}

// An interval applies only to a contiguous chain of this editor's successful
// automatic writes. A restart, another writer, or a policy change breaks it.
#[derive(Clone, Default)]
pub struct SnapshotClock(Option<Chain>);
#[derive(Clone)]
struct Chain {
    history: PathBuf,
    rev: String,
    interval: SnapshotInterval,
    at: Instant,
}
impl SnapshotClock {
    pub(crate) fn due(
        &self,
        history: &Path,
        rev: &str,
        interval: SnapshotInterval,
        now: Instant,
    ) -> bool {
        self.0.as_ref().is_none_or(|last| {
            last.history != history
                || last.rev != rev
                || last.interval != interval
                || now.saturating_duration_since(last.at)
                    >= Duration::from_secs(interval.minutes() * 60)
        })
    }
    pub(crate) fn committed(
        &mut self,
        history: PathBuf,
        rev: &str,
        interval: Option<SnapshotInterval>,
        saved: bool,
    ) {
        match interval {
            None | Some(SnapshotInterval::EverySave) => self.0 = None,
            Some(interval) if saved => {
                self.0 = Some(Chain {
                    history,
                    rev: rev.to_owned(),
                    interval,
                    at: Instant::now(),
                })
            }
            Some(_) => {
                if let Some(last) = &mut self.0 {
                    rev.clone_into(&mut last.rev);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_continuous_autosave_chain_can_share_a_snapshot() {
        let path = Path::new("editor");
        let mut clock = SnapshotClock::default();
        let five = SnapshotInterval::FiveMinutes;
        clock.committed(path.to_owned(), "one", Some(five), true);
        let at = clock.0.as_ref().unwrap().at;
        clock.committed(path.to_owned(), "two", Some(five), false);
        assert!(!clock.due(path, "two", five, at + Duration::from_secs(299)));
        assert!(clock.due(path, "two", five, at + Duration::from_secs(300)));
        assert!(clock.due(path, "one", five, at));
        assert!(clock.due(Path::new("other"), "two", five, at));
        assert!(clock.due(path, "two", SnapshotInterval::Hour, at));
        clock.committed(path.to_owned(), "two", None, false);
        assert!(clock.due(path, "two", five, at));
    }

    #[test]
    fn periodic_saves_preserve_bytes_and_manual_history() {
        let root = tempfile::tempdir().unwrap();
        let path = "Маяк.md";
        let file = root.path().join(path);
        fs::write(&file, "\u{feff}---\r\nkey: '07'\r\n---\r\n0\r\n").unwrap();
        let v = Vault::open(root.path()).unwrap();
        let old = v.workspace().unwrap();
        let mut next = old.clone();
        next.snapshot_interval = SnapshotInterval::FiveMinutes;
        v.save_workspace(&old, &next).unwrap();
        let note = v.read(path).unwrap();
        let text = |n| format!("---\nkey: '07'\n---\n{n}\n");
        let mut clock = SnapshotClock::default();
        let rev = v
            .save_periodic(path, &note.rev, &text(1), &mut clock)
            .unwrap();
        let rev = v.save_periodic(path, &rev, &text(2), &mut clock).unwrap();
        assert_eq!(v.history(path).unwrap().len(), 1);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "\u{feff}---\r\nkey: '07'\r\n---\r\n2\r\n"
        );
        assert!(
            v.save_periodic(path, &note.rev, "stale", &mut clock)
                .is_err()
        );
        let rev = v.save(path, &rev, &text(3)).unwrap();
        let rev = v.save_periodic(path, &rev, &text(4), &mut clock).unwrap();
        assert_eq!(v.history(path).unwrap().len(), 3);
        v.save_workspace(&next, &old).unwrap();
        v.save_periodic(path, &rev, &text(5), &mut clock).unwrap();
        assert_eq!(v.history(path).unwrap().len(), 4);
    }
}
