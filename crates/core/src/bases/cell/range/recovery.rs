type RecoveryInfo<'a> = (&'a str, bool, &'a [(String, String, Option<String>)]);

use super::*;
use crate::preferences;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Undo {
    pub(super) key: String,
    pub(super) start: usize,
    pub(super) length: usize,
    pub(super) old: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    before: String,
    after: String,
    undo: Vec<Undo>,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    created: std::time::SystemTime,
    base: String,
    revision: String,
    entries: Vec<Entry>,
}

pub(super) struct Recovery {
    journal: Journal,
    keep: bool,
    states: Vec<(String, String, Option<String>)>,
}

impl Vault {
    fn range_dir(&self) -> Result<PathBuf> {
        self.state_dir("base-range", &self.root)
    }
    fn range_journal(&self) -> Result<Option<Journal>> {
        let record: Option<Journal> = preferences::read(&self.range_dir()?)?;
        if let Some(j) = &record {
            let mut paths = BTreeSet::new();
            if j.entries.is_empty()
                || j.entries.len() > 128
                || j.entries.iter().any(|e| {
                    e.before.len() != 64
                        || e.after.len() != 64
                        || e.before == e.after
                        || !paths.insert(&e.path)
                        || e.undo.is_empty()
                        || e.undo.len() > 64
                })
            {
                return Err("Повреждён журнал правок диапазона Bases".into());
            }
        }
        Ok(record)
    }
    pub fn pending_base_range(&self) -> Result<bool> {
        Ok(self.range_journal()?.is_some())
    }

    pub fn plan_range_recovery(&self, keep: bool) -> Result<RangePlan> {
        let journal = self
            .range_journal()?
            .ok_or("Нет прерванной правки диапазона")?;
        let mut rows = Vec::new();
        let mut states = Vec::new();
        let mut size = 0;
        for entry in &journal.entries {
            let path = &entry.path;
            let Ok(note) = self.read(path) else {
                states.push((path.clone(), "unavailable".into(), None));
                continue;
            };
            let status = if note.rev == entry.before {
                "original"
            } else if note.rev == entry.after {
                match crate::pair::has_draft(self, path) {
                    Ok(false) => "applied",
                    Ok(true) => "draft",
                    Err(_) => "unavailable",
                }
            } else {
                "conflict"
            };
            states.push((path.clone(), status.into(), Some(note.rev.clone())));
            if keep || status != "applied" {
                continue;
            }
            rows.push(entry.reverse(self, note, &mut size)?);
        }
        Ok(RangePlan {
            paste_area: None,
            definition: None,
            owners: Default::default(),
            mode: RangeMode::Values,
            base: journal.base.clone(),
            revision: journal.revision.clone(),
            keys: Vec::new(),
            unchanged: Vec::new(),
            rows,
            recovery: Some(Recovery {
                journal,
                keep,
                states,
            }),
        })
    }
}

impl RangePlan {
    pub fn recovery_info(&self) -> Option<RecoveryInfo<'_>> {
        self.recovery
            .as_ref()
            .map(|r| (self.base.as_str(), r.keep, r.states.as_slice()))
    }
    fn journal(&self) -> Journal {
        Journal {
            created: std::time::SystemTime::now(),
            base: self.base.clone(),
            revision: self.revision.clone(),
            entries: self
                .rows
                .iter()
                .map(|r| Entry {
                    path: r.path.clone(),
                    before: r.rev.clone(),
                    after: r.next_rev.clone(),
                    undo: r.undo.clone(),
                })
                .collect(),
        }
    }
    pub(super) fn write_intent(&self, v: &Vault) -> Result<Journal> {
        let record = self.journal();
        preferences::store(&v.range_dir()?, &None, &Some(record.clone()))?;
        Ok(record)
    }
    pub(super) fn clear_intent(v: &Vault, journal: Journal) -> Result<()> {
        preferences::store(&v.range_dir()?, &Some(journal), &None)
            .map_err(|e| format!("Проверьте журнал восстановления диапазона · {e}"))
    }

    // An interrupted rollback can be retried. Revisions identify which
    // replacements reached disk, even if the process died just after rename.
    pub(super) fn recover(&self, v: &Vault, plan: &Recovery) -> Result<RangeOutcome> {
        if v.range_journal()?.as_ref() != Some(&plan.journal) {
            return Err("Журнал изменился. Откройте просмотр заново".into());
        }
        let mut claims = Claims::new();
        v.claim_notes(self.rows.iter().map(|r| &r.path).collect(), &mut claims)?;
        for (path, _, rev) in &plan.states {
            if v.read(path).ok().map(|n| n.rev) != *rev {
                return Err(format!("После просмотра файл изменился · {path}"));
            }
        }
        if plan.keep {
            let dir = v.range_dir()?.join("archive").join(crate::hash(
                &serde_json::to_vec(&plan.journal).map_err(crate::err)?,
            ));
            let expected = Some(plan.journal.clone());
            if preferences::read::<Option<Journal>>(&dir)? != expected {
                preferences::store(&dir, &None, &expected)?;
            }
        } else {
            for r in &self.rows {
                if crate::pair::has_draft(v, &r.path)? {
                    return Err(format!("Проверьте черновик · {}", r.path));
                }
                crate::access::writable(&v.checked(&r.path)?)?;
            }
            for r in self.rows.iter().rev() {
                let lock = claims.get_mut(&r.path).ok_or("Нет блокировки заметки")?;
                v.save_journaled(&r.path, &r.rev, &r.next, lock, &mut false)?;
            }
        }
        let mut outcome = RangeOutcome {
            changed: self.rows.len(),
            archived: plan.keep,
            ..Default::default()
        };
        if !plan.keep {
            outcome.unresolved = plan
                .states
                .iter()
                .filter(|(_, status, _)| !matches!(status.as_str(), "original" | "applied"))
                .map(|(path, _, _)| path.clone())
                .collect();
        }
        if outcome.unresolved.is_empty() {
            Self::clear_intent(v, plan.journal.clone())?;
        }
        Ok(outcome)
    }
}

impl Entry {
    fn reverse(&self, vault: &Vault, note: Note, size: &mut usize) -> Result<RowPatch> {
        let path = &self.path;
        if note.rev != self.after || note.path != *path {
            return Err(format!("Заметка изменилась после правки · {path}"));
        }
        let mut next = note.text.clone();
        let mut review = Vec::new();
        let mut inverse = Vec::new();
        for edit in self.undo.iter().rev() {
            let end = edit
                .start
                .checked_add(edit.length)
                .ok_or("Некорректная длина правки")?;
            let before = next
                .get(edit.start..end)
                .ok_or("Некорректная позиция правки")?;
            if end > next.len() - properties::body(&next).len() {
                return Err(format!("Правка выходит за границы YAML · {path}"));
            }
            review.push(serde_json::json!({"key":edit.key,"before":before,"after":edit.old}));
            inverse.push(Undo {
                key: edit.key.clone(),
                start: edit.start,
                old: before.to_owned(),
                length: edit.old.len(),
            });
            next.replace_range(edit.start..end, &edit.old);
        }
        if properties::body(&next) != properties::body(&note.text)
            || vault.revision(path, note.encoded(&next)?.as_bytes()) != self.before
        {
            return Err(format!("Не удалось подтвердить исходную версию · {path}"));
        }

        *size += note.text.len() + next.len();
        if *size > 32 * 1024 * 1024 {
            return Err("Превышен размер пакета восстановления".into());
        }
        Ok(RowPatch {
            path: path.clone(),
            rev: self.after.clone(),
            next_rev: self.before.clone(),
            original: note.text,
            next,
            review,
            undo: inverse,
        })
    }
}

/// Session history keeps only inverse YAML fragments. Replaying a step
/// reconstructs the exact target revision before offering it for review.
pub struct RangeHistory {
    definition: Option<String>,
    journal: Journal,
    keys: Vec<(String, Option<Format>)>,
}

impl RangePlan {
    pub fn history(&self) -> Option<RangeHistory> {
        if self.recovery.is_some() {
            return None;
        }
        let mut journal = self.journal();
        if let Some(row) = self.rows.iter().find(|row| row.path == self.base) {
            journal.revision.clone_from(&row.next_rev);
        }
        Some(RangeHistory {
            definition: self.definition.clone(),
            journal,
            keys: self.keys.clone(),
        })
    }
}

impl CellDraft {
    pub fn cell_history(
        &self,
        vault: &Vault,
        workspace: &Workspace,
        span: std::ops::Range<usize>,
        value: &str,
    ) -> Result<RangeHistory> {
        let mut next = self.note.text.clone();
        let old = next
            .get(span.clone())
            .ok_or("Проверьте границы свойства")?
            .to_owned();
        next.replace_range(span.clone(), value);
        let after = vault.revision(&self.note.path, self.note.encoded(&next)?.as_bytes());
        let entry = Entry {
            path: self.note.path.clone(),
            before: self.note.rev.clone(),
            after,
            undo: vec![Undo {
                key: self.key.clone(),
                start: span.start,
                length: value.len(),
                old,
            }],
        };
        Ok(RangeHistory {
            definition: None,
            journal: Journal {
                created: std::time::SystemTime::now(),
                base: self.base.clone(),
                revision: self.revision.clone(),
                entries: vec![entry],
            },
            keys: vec![(self.key.clone(), workspace.property_type(&self.key))],
        })
    }
}

impl RangeHistory {
    pub fn matches(&self, path: &str, doc: &Document) -> bool {
        self.base() == path
            && match &self.definition {
                Some(id) => doc.origin.is_none() && *id == doc.revision,
                None => doc.origin.is_some(),
            }
    }
    pub fn same_source(&self, other: &Self) -> bool {
        self.base() == other.base() && self.definition == other.definition
    }
    pub fn base(&self) -> &str {
        &self.journal.base
    }
    pub fn bytes(&self) -> usize {
        self.journal.base.len()
            + self.keys.iter().map(|(k, _)| k.len() + 64).sum::<usize>()
            + self
                .journal
                .entries
                .iter()
                .map(|e| {
                    e.path.len()
                        + 256
                        + e.undo
                            .iter()
                            .map(|u| u.key.len() + u.old.len() + 96)
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
    pub fn plan(&self, vault: &Vault, base: &str, doc: &Document) -> Result<RangePlan> {
        if !self.matches(base, doc)
            || vault.range_revision(base, doc)? != self.journal.revision
            || vault.range_source_changed(base, &self.journal.revision)
            || vault.pending_base_range()?
        {
            return Err("Проверьте версию базы и журнал восстановления".into());
        }
        let mut size = 0;
        let mut rows = Vec::new();
        for entry in &self.journal.entries {
            rows.push(entry.reverse(vault, vault.read(&entry.path)?, &mut size)?);
        }
        Ok(RangePlan {
            paste_area: None,
            definition: self.definition.clone(),
            owners: Default::default(),
            mode: RangeMode::Values,
            base: base.to_owned(),
            revision: self.journal.revision.clone(),
            keys: self.keys.clone(),
            unchanged: Vec::new(),
            rows,
            recovery: None,
        })
    }
}
