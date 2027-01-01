use super::*;
use std::collections::BTreeMap;

pub(super) type Hints = BTreeMap<String, String>;

// Hints are for discovery only. No path in this map is a source or destination
// for restoration. Retain names, never earlier journal contents or revisions.
const MAX_PATHS: usize = 4096;
const MAX_BYTES: usize = 512 * 1024;

impl Journal {
    fn history_paths(self, vault: &Vault) -> Hints {
        let mut result = Hints::new();
        let mut remaining = MAX_BYTES;
        let mut add = |before: String, after: String| {
            if result.len() >= MAX_PATHS {
                return false;
            }
            let bytes = before.len().saturating_add(after.len());
            if bytes <= remaining
                && before != after
                && !result.contains_key(&before)
                && vault.valid_history_pair(&before, &after)
            {
                remaining -= bytes;
                result.insert(before, after);
            }
            true
        };
        let p = self.plan;
        let completed = self.phase == Phase::Complete;
        if completed {
            if let Some(tree) = &p.tree {
                for (key, digest) in tree {
                    if digest.is_empty() {
                        continue;
                    }
                    let name = if p.batch.is_empty() {
                        format!("{}{key}", p.from)
                    } else {
                        key.clone()
                    };
                    if let Some(dest) = p.remap(&name)
                        && !add(name, dest)
                    {
                        break;
                    }
                }
            } else {
                add(p.from.clone(), p.to.clone());
            }
        }
        for (old, last) in self.prior_paths {
            // Only follow an actual file in the recorded snapshot, never an
            // unrelated historical name with the same directory prefix.
            let moved = completed
                && p.tree.as_ref().is_none_or(|tree| {
                    let key = if p.batch.is_empty() {
                        last.strip_prefix(&p.from)
                    } else {
                        Some(last.as_str())
                    };
                    key.and_then(|k| tree.get(k))
                        .is_some_and(|digest| !digest.is_empty())
                });
            let next = if moved {
                p.remap(&last).unwrap_or(last)
            } else {
                last
            };
            if !add(old, next) {
                break;
            }
        }
        result
    }
}

impl Vault {
    fn valid_history_pair(&self, before: &str, after: &str) -> bool {
        if self.paths.contains(after) {
            return !self.paths.contains(before)
                && self.validate_note_path(before).is_ok()
                && self.validate_note_path(after).is_ok();
        }
        let same_kind = (self.is_board(after) && !self.is_board(before))
            || (self.is_base(after) && !self.is_base(before))
            || (crate::pair::attachment_path(after)
                && self.local_media(after).is_some()
                && !self.assets.contains(before));
        same_kind
            && self.validate_entry_path(before).is_ok()
            && self.validate_entry_path(after).is_ok()
            && Path::new(before)
                .extension()
                .zip(Path::new(after).extension())
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    }

    pub(crate) fn history_path_hints(&self) -> Result<Hints> {
        let mut hints = self.all_history_hints()?;
        hints.retain(|old, path| {
            (self.paths.contains(path)
                || self.is_board(path)
                || self.is_base(path)
                || self.local_media(path).is_some())
                && self.former_path_free(old, path)
        });
        Ok(hints)
    }

    fn all_history_hints(&self) -> Result<Hints> {
        Ok(self
            .last_rename()?
            .map(|j| j.history_paths(self))
            .unwrap_or_default())
    }
    pub(super) fn previous_paths(&self) -> Result<Hints> {
        match self.last_rename()? {
            Some(j) if !matches!(j.phase, Phase::Complete | Phase::Undone) => {
                Err("Сначала отмените незавершённое переименование".into())
            }
            Some(j) => Ok(j.history_paths(self)),
            None => Ok(Hints::new()),
        }
    }
}

// Hints authorize discovery of profile directories only. Never open a former
// vault file for its contents or use its name as a restoration destination.
impl Vault {
    fn former_path_free(&self, old: &str, current: &str) -> bool {
        let mut path = self.root.clone();
        let mut parts = old.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            let meta = match path.symlink_metadata() {
                Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
                Ok(m) => m,
            };
            if meta.is_symlink() {
                return false;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return false;
                }
            }
            if parts.peek().is_none() {
                // A case-only rename can leave both spellings addressable.
                return meta.is_file() && self.same_entry_alias(old, current);
            }
            if !meta.is_dir() {
                return false;
            }
        }
        false
    }

    pub(crate) fn document_archives(
        &self,
        path: &str,
        section: &str,
        current: PathBuf,
        cancel: &impl Fn() -> bool,
    ) -> Result<Vec<(String, PathBuf)>> {
        let mut dirs = vec![(path.to_owned(), current)];
        // Damage to an optional journal must not hide current-path snapshots.
        for (old, target) in self.all_history_hints().unwrap_or_default() {
            if cancel() {
                return Err("Загрузка отменена".into());
            }
            if target == path && self.former_path_free(&old, path) {
                let dir = self.state_dir(section, &self.root.join(&old))?;
                dirs.push((old, dir));
            }
        }
        Ok(dirs)
    }

    pub(crate) fn document_snapshot_dir(
        &self,
        path: &str,
        section: &str,
        current: PathBuf,
        origin: &str,
    ) -> Result<PathBuf> {
        if path == origin {
            return Ok(current);
        }
        if self.all_history_hints()?.get(origin).map(String::as_str) != Some(path)
            || !self.former_path_free(origin, path)
        {
            return Err("Связь снимка с документом изменилась. Обновите историю".into());
        }
        self.state_dir(section, &self.root.join(origin))
    }
}
