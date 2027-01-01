use super::*;
use std::{fs, path::PathBuf, time::SystemTime};

#[derive(Clone)]
pub struct BaseSnapshot {
    origin: String,
    target: String,
    file: PathBuf,
    hash: String,
    modified: SystemTime,
    bytes: u64,
}
impl BaseSnapshot {
    pub fn origin(&self) -> &str {
        &self.origin
    }
    pub fn id(&self) -> &str {
        &self.hash
    }
    pub fn label(&self) -> String {
        let date = jiff::Timestamp::try_from(self.modified)
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%d.%m.%Y %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| "Дата неизвестна".into());
        let mut label = format!("{date} · {} Б · {}", self.bytes, &self.hash[..10]);
        if self.origin != self.target {
            label.push_str(&format!(" · {}", self.origin));
        }
        label
    }
}
impl RenamePlan {
    pub fn restored_source(&self) -> Option<&str> {
        matches!(self.remap, Some(PositionChange::Restore(..))).then_some(self.original.as_str())
    }
}
fn inspect_definition(raw: &str) -> Result<(Value, super::super::Definition)> {
    if raw.len() > 1_048_576 || raw.contains('\0') {
        return Err("Недопустимый снимок базы".into());
    }
    let yaml = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let root: Value = parse(yaml)?;
    let definition: super::super::Definition = parse(yaml)?;
    if definition.views.is_empty()
        || definition.views.len() > 128
        || definition
            .views
            .iter()
            .any(|v| !v.is_object() || !v["type"].is_string())
    {
        return Err("Неподдерживаемая структура представлений базы".into());
    }
    Ok((root, definition))
}

impl Vault {
    pub(crate) fn archived_base_fields(&self, raw: &str) -> Result<String> {
        let (root, _) = inspect_definition(raw)?;
        Ok(fields(&root)
            .into_iter()
            .map(|name| format!("Bases · {name:?}\n"))
            .collect())
    }

    fn base_archive(&self, path: &str) -> Result<PathBuf> {
        if !self.is_base(path) || !self.snapshots_enabled() {
            return Err("История базы недоступна".into());
        }
        self.state_dir("base-history", &self.checked_entry(path)?)
    }
    pub fn base_history(
        &self,
        path: &str,
        rev: &str,
        cancel: impl Fn() -> bool,
    ) -> Result<Vec<BaseSnapshot>> {
        let dir = self.base_archive(path)?;
        if self.base_changed(path, rev) {
            return Err("База изменилась. Перечитайте файл".into());
        }
        let mut rows = Vec::new();
        for (origin, dir) in self.document_archives(path, "base-history", dir, &cancel)? {
            if !dir.try_exists().map_err(err)? {
                continue;
            }
            for e in fs::read_dir(dir).map_err(err)? {
                if cancel() {
                    return Err("Загрузка отменена".into());
                }
                let e = e.map_err(err)?;
                let file = e.path();
                if file.extension().is_none_or(|ext| ext != "base")
                    || !e.file_type().map_err(err)?.is_file()
                {
                    continue;
                }
                let Some((hash, _)) = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.split_once('-'))
                else {
                    continue;
                };
                if hash == rev || hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                    continue;
                }
                let meta = e.metadata().map_err(err)?;
                rows.push(BaseSnapshot {
                    origin: origin.clone(),
                    target: path.to_owned(),
                    hash: hash.into(),
                    file,
                    modified: meta.modified().map_err(err)?,
                    bytes: meta.len(),
                });
            }
        }
        rows.sort_unstable_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| b.file.cmp(&a.file))
        });
        Ok(rows)
    }
    pub(super) fn read_base_snapshot(&self, path: &str, s: &BaseSnapshot) -> Result<String> {
        if path != s.target {
            return Err("Снимок выбран для другой базы".into());
        }
        let dir =
            self.document_snapshot_dir(path, "base-history", self.base_archive(path)?, &s.origin)?;
        let meta = fs::symlink_metadata(&s.file).map_err(err)?;
        if s.file.parent() != Some(&dir)
            || !meta.is_file()
            || meta.len() != s.bytes
            || meta.len() > 1_048_576
            || s.file.canonicalize().map_err(err)? != s.file
        {
            return Err("Снимок базы недоступен или изменился".into());
        }
        let (bytes, _pin) = crate::access::read_pinned(&s.file, 1_048_576)?;
        let raw = String::from_utf8(bytes).map_err(err)?;
        if raw.len() as u64 != s.bytes || self.revision(&s.origin, raw.as_bytes()) != s.hash {
            return Err("Содержимое снимка не соответствует ревизии".into());
        }
        Ok(raw)
    }
    pub fn plan_base_restore(&self, path: &str, rev: &str, s: &BaseSnapshot) -> Result<RenamePlan> {
        let original = self.read_definition(path)?;
        if self.revision(path, original.as_bytes()) != rev || rev == s.hash {
            return Err("Проверьте текущую версию базы".into());
        }
        let replacement = self.read_base_snapshot(path, s)?;
        if replacement == original {
            return Err("Снимок совпадает с текущей версией базы".into());
        }
        let mut extra = vec![];
        let mut views = vec![];
        for (label, raw) in [("Сейчас", &original), ("В снимке", &replacement)] {
            let (root, definition) = inspect_definition(raw)?;
            views.push(definition.views);
            extra.extend(
                fields(&root)
                    .into_iter()
                    .map(|key| format!("{label} · {key}")),
            );
        }
        Ok(RenamePlan {
            remap: Some(PositionChange::Restore(
                s.clone(),
                RestoreViews::new(&views[0], &views[1]),
            )),
            path: path.into(),
            rev: rev.into(),
            original,
            replacement,
            old: format!("Сейчас · представлений {}", views[0].len()),
            new: format!("{} · представлений {}", s.label(), views[1].len()),
            extra,
        })
    }
}

use super::super::links::{RestoreLinks, RestoreTarget, ViewLinks};

pub(super) struct RestoreViews {
    pub(super) positions: Vec<usize>,
    affected: Vec<(Option<String>, &'static str)>,
}

impl RestoreViews {
    fn new(before: &[Value], after: &[Value]) -> Self {
        let mut positions = vec![0; before.len()];
        let mut affected = Vec::new();
        if before.first() != after.first() {
            affected.push((None, "defaultChanged"));
        }
        for (i, view) in before.iter().enumerate() {
            let Some(name) = view["name"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            // Existing duplicate names already fail resolution. Don't report a new break.
            if before.iter().filter(|v| v["name"] == name).count() != 1 {
                continue;
            }
            let mut matching = after.iter().enumerate().filter(|(_, v)| v["name"] == name);
            match (matching.next(), matching.next()) {
                (Some((index, _)), None) => positions[i] = index,
                (None, _) => affected.push((Some(name.to_owned()), "removed")),
                _ => affected.push((Some(name.to_owned()), "duplicate")),
            }
        }
        Self {
            positions,
            affected,
        }
    }
}
pub struct BaseLinkCheck {
    path: String,
    rev: String,
    affected: Vec<(Option<String>, &'static str)>,
}

impl RenamePlan {
    pub fn link_check(&self) -> Option<BaseLinkCheck> {
        let affected = match self.remap.as_ref()? {
            PositionChange::Restore(_, views) => views.affected.clone(),
            PositionChange::Rename => vec![(Some(self.old.clone()), "renamed")],
            PositionChange::Remove { name, index, .. } => {
                let mut targets = vec![(Some(name.clone()), "removed")];
                if *index == 0 {
                    targets.push((None, "defaultChanged"));
                }
                targets
            }
            PositionChange::Views { from, to } if *from == 0 || *to == 0 => {
                vec![(None, "defaultChanged")]
            }
            _ => return None,
        };
        Some(BaseLinkCheck {
            path: self.path.clone(),
            rev: self.rev.clone(),
            affected,
        })
    }
}

impl BaseLinkCheck {
    pub fn scan(&self, vault: &Vault, cancel: impl Fn() -> bool) -> Result<RestoreLinks> {
        let indices = self
            .affected
            .iter()
            .enumerate()
            .map(|(i, (name, _))| (name.as_deref(), i))
            .collect::<std::collections::HashMap<_, _>>();
        let mut reports = self
            .affected
            .iter()
            .map(|_| ViewLinks::default())
            .collect::<Vec<_>>();
        let skipped = if indices.is_empty() {
            0
        } else {
            vault.scan_base_sources(
                &self.path,
                indices.contains_key(&None),
                |fragment| indices.get(&fragment).copied(),
                &mut reports,
                &cancel,
            )?
        };
        if cancel() || vault.base_changed(&self.path, &self.rev) {
            return Err("Проверка отменена или база изменилась".into());
        }
        let targets = self
            .affected
            .iter()
            .zip(reports)
            .map(|((name, reason), links)| RestoreTarget {
                name: name.clone(),
                reason,
                links,
            })
            .collect();
        Ok(RestoreLinks { targets, skipped })
    }
}
