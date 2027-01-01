//! Discover possible interrupted operations by directory name only. Never
//! traverse a candidate or interpret its contents as a trusted revision.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StagingKind {
    Replace,
    Exchange,
    Trash,
    Copy,
}

impl StagingKind {
    pub fn from_path(relative: &str) -> Option<Self> {
        let leaf = relative.rsplit('/').next()?;
        for (prefix, kind) in [
            (".ck-replace-", Self::Replace),
            (".ck-exchange-", Self::Exchange),
            (".ck-trash-", Self::Trash),
            (".ck-copy-", Self::Copy),
        ] {
            let Some(tail) = leaf.strip_prefix(prefix) else {
                continue;
            };
            // Earlier trash and tree copy jobs used tempfile's six character suffix.
            return ((tail.len() == 16
                || (matches!(kind, Self::Copy | Self::Trash) && tail.len() == 6))
                && tail.bytes().all(|b| b.is_ascii_alphanumeric()))
            .then_some(kind);
        }
        None
    }
}

impl Vault {
    pub fn replacement_directory(&self, relative: &str) -> Result<PathBuf> {
        let (parent, leaf) = relative
            .rsplit_once('/')
            .map_or(("", relative), |(dir, name)| {
                (&relative[..=dir.len()], name)
            });
        if self.root.as_os_str().is_empty()
            || self.restricted_inputs
            || StagingKind::from_path(leaf).is_none()
            || (!parent.is_empty() && !self.folders.contains(parent))
        {
            return Err("Неизвестная временная папка".into());
        }
        let mut path = self.root.clone();
        for part in relative.split('/') {
            path.push(part);
            if !access::plain_directory(&path)? {
                return Err("Временная папка перемещена или недоступна".into());
            }
        }
        Ok(path)
    }

    pub fn replacement_directories(&self, cancel: impl Fn() -> bool) -> (Vec<String>, usize) {
        let mut found = Vec::new();
        let mut skipped = 0;
        if self.root.as_os_str().is_empty() || self.restricted_inputs {
            return (found, skipped);
        }
        for parent in std::iter::once("").chain(self.folders.iter().map(String::as_str)) {
            if cancel() {
                break;
            }
            let dir = self.root.join(parent);
            if !matches!(access::plain_directory(&dir), Ok(true)) {
                skipped += 1;
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                skipped += 1;
                continue;
            };
            for entry in entries {
                if cancel() {
                    return (found, skipped);
                }
                let Ok(entry) = entry else {
                    skipped += 1;
                    continue;
                };
                let name = entry.file_name();
                let Some(name) = name
                    .to_str()
                    .filter(|n| StagingKind::from_path(n).is_some())
                else {
                    continue;
                };
                let relative = format!("{parent}{name}");
                if self.replacement_directory(&relative).is_ok() {
                    found.push(relative);
                } else {
                    skipped += 1;
                }
            }
        }
        found.sort();
        (found, skipped)
    }
}
