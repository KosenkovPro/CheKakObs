//! Optional local activity log. Recovery uses the separate pair journal.
use super::*;

const BATCHES: usize = 30;
const DETAILS: usize = 50;

#[derive(Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    at: i64,
    pub planned: usize,
    pub done: usize,
    pub bytes: u64,
    outcome: Outcome,
    pub entries: Vec<Entry>,
    pub interrupted_path: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
enum Outcome {
    Applied,
    Stopped,
    FailedBeforeWrite,
    Failed,
}
#[derive(Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    action: Action,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
enum Action {
    Copy(bool),
    Trash(bool),
    ArchiveAttachment(bool),
    KeepBoth(bool),
    Merge,
}

fn display_path(path: &str) -> String {
    let end = path.floor_char_boundary(512);
    let mut name: String = path[..end]
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                '�'
            } else {
                c
            }
        })
        .collect();
    if end < path.len() {
        name.push('…');
    }
    name
}

impl Batch {
    pub fn time(&self) -> String {
        jiff::Timestamp::from_millisecond(self.at)
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%d.%m.%Y %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| "Дата неизвестна".into())
    }
    pub fn outcome(&self) -> &'static str {
        match self.outcome {
            Outcome::Applied => "Завершено",
            Outcome::Stopped => "Остановлено",
            Outcome::FailedBeforeWrite => "Ошибка до записи",
            Outcome::Failed => "Ошибка · проверьте папки",
        }
    }
}

pub struct History {
    key: PathBuf,
    roots: [PathBuf; 2],
    reversed: bool,
    pub batches: Vec<Batch>,
}
impl History {
    fn directory(&self, local: &Vault) -> Result<PathBuf> {
        let dir = local.state_dir("pair-activity", &self.key)?;
        if local.root != self.roots[0] || dir.starts_with(&self.roots[1]) {
            return Err("Папка истории недоступна".into());
        }
        Ok(dir)
    }
    pub fn clear(&mut self, local: &Vault) -> Result<()> {
        preferences::store(&self.directory(local)?, &self.batches, &Vec::new())?;
        self.batches.clear();
        Ok(())
    }
    pub fn label(&self, entry: &Entry) -> &'static str {
        match entry.action {
            Action::Merge => "Объединено в обеих папках",
            Action::Copy(src) if src == self.reversed => "Местная → вторая",
            Action::Copy(_) => "Вторая → местная",
            Action::ArchiveAttachment(dest) if dest == self.reversed => {
                "Вложение удалено в местной · копия в истории"
            }
            Action::ArchiveAttachment(_) => "Вложение удалено во второй · копия в истории",
            Action::Trash(dest) if dest == self.reversed => "В местную корзину",
            Action::Trash(_) => "В корзину второй папки",
            Action::KeepBoth(src) if src == self.reversed => "Обе · местная основная",
            Action::KeepBoth(_) => "Обе · вторая основная",
        }
    }
}

impl Pair {
    pub fn activity(&self, local: &Vault) -> Result<History> {
        let mut history = History {
            key: PathBuf::from(self.dir.file_name().ok_or("Нет идентификатора пары")?),
            roots: self.roots.clone(),
            reversed: self.reversed,
            batches: Vec::new(),
        };
        let dir = history.directory(local)?;
        history.batches = preferences::read(&dir)?;
        Ok(history)
    }
    // Return the two results separately: an activity log failure must never
    // cause a successful file operation to be repeated.
    pub fn apply_recorded(
        &self,
        local: &Vault,
        progress: &Progress,
    ) -> (Result<usize>, Result<History>) {
        let mut done = 0;
        let result = self.execute(progress, |n| {
            done = n;
            Ok(())
        });
        let status = progress.status();
        let log = (|| {
            let mut history = self.activity(local)?;
            let dir = history.directory(local)?;
            let planned = self.rows.iter().filter(|r| r.selected()).count();
            let outcome = if result.is_ok() {
                Outcome::Applied
            } else if status.stopped {
                Outcome::Stopped
            } else if status.committed {
                Outcome::Failed
            } else {
                Outcome::FailedBeforeWrite
            };
            let mut batch = Batch {
                at: jiff::Timestamp::now().as_millisecond(),
                planned,
                done,
                bytes: 0,
                outcome,
                entries: Vec::new(),
                interrupted_path: (result.is_err() && status.phase == Phase::Writing)
                    .then(|| display_path(&status.path)),
            };
            for (i, row) in self
                .rows
                .iter()
                .filter(|r| r.selected())
                .take(done)
                .enumerate()
            {
                batch.bytes = batch.bytes.saturating_add(row.transfer_bytes());
                if i + DETAILS < done {
                    continue;
                }
                let src = (row.source() == Some(1)) ^ self.reversed;
                let action = if row.merged().is_some() {
                    Action::Merge
                } else if row.kept().is_some() {
                    Action::KeepBoth(src)
                } else if row.deleting() && row.attachment() {
                    Action::ArchiveAttachment(!src)
                } else if row.deleting() {
                    Action::Trash(!src)
                } else {
                    Action::Copy(src)
                };
                batch.entries.push(Entry {
                    path: display_path(row.path()),
                    action,
                });
            }
            let mut next = vec![batch];
            next.extend(history.batches.iter().take(BATCHES - 1).cloned());
            preferences::store(&dir, &history.batches, &next)?;
            history.batches = next;
            Ok(history)
        })();
        (result, log)
    }
}
