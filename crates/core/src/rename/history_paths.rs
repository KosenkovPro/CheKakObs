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
                && !vault.paths.contains(&before)
                && vault.paths.contains(&after)
                && !result.contains_key(&before)
                && vault.validate_note_path(&before).is_ok()
                && vault.validate_note_path(&after).is_ok()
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
    pub(crate) fn history_path_hints(&self) -> Result<Hints> {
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
