//! Rename only the reviewed keys. The recovery journal holds no note bodies.
use super::{Action, CatalogKey, change, fields};
use crate::{Claims, Result, Vault, preferences};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyRename {
    target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    setting: Option<TypeMove>,
    entries: Vec<Entry>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    path: String,
    original: String,
    row: usize,
    before: String,
    after: String,
}

type Setting = (String, super::Format);

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TypeMove {
    source: Setting,
    destination: Option<Setting>,
}

impl TypeMove {
    fn plan(workspace: &crate::Workspace, key: &str, target: &str) -> Result<Option<Self>> {
        let Some(source) = workspace.property_types.get(key).cloned() else {
            return Ok(None);
        };
        let destination = workspace
            .property_types
            .get(&target.to_lowercase())
            .cloned();
        if destination
            .as_ref()
            .is_some_and(|(_, kind)| *kind != source.1)
        {
            return Err("Для нового имени задан другой тип. Сначала согласуйте типы в панели «Все свойства»".into());
        }
        Ok(Some(Self {
            source,
            destination,
        }))
    }

    fn update(&self, workspace: &mut crate::Workspace, target: &str, undo: bool) -> Result<()> {
        let from = self.source.0.to_lowercase();
        let to = target.to_lowercase();
        let moved = (target.to_owned(), self.source.1);
        let map = &mut workspace.property_types;
        let original =
            map.get(&from) == Some(&self.source) && map.get(&to) == self.destination.as_ref();
        let applied = map.get(&to) == Some(&moved) && (from == to || !map.contains_key(&from));
        if undo && original {
            return Ok(());
        }
        if (undo && !applied) || (!undo && !original) {
            return Err("Настройка типа изменилась после просмотра".into());
        }
        if undo {
            map.remove(&to);
            if let Some(old) = &self.destination {
                map.insert(to, old.clone());
            }
            map.insert(from, self.source.clone());
        } else {
            map.remove(&from);
            map.insert(to, moved);
        }
        Ok(())
    }
}

impl PropertyRename {
    pub fn setting(&self) -> Option<(&str, super::Format)> {
        self.setting
            .as_ref()
            .map(|s| (s.source.0.as_str(), s.source.1))
    }

    pub fn update_types(&self, workspace: &mut crate::Workspace, undo: bool) -> Result<()> {
        if let Some(setting) = &self.setting {
            let from = setting.source.0.to_lowercase();
            if self.entries.is_empty()
                || self
                    .entries
                    .iter()
                    .any(|entry| entry.original.to_lowercase() != from)
                || setting.destination.as_ref().is_some_and(|(key, format)| {
                    key.to_lowercase() != self.target.to_lowercase() || *format != setting.source.1
                })
            {
                return Err("Настройка типа не соответствует ключам операции".into());
            }
            setting.update(workspace, &self.target, undo)?;
        } else if !undo
            && self
                .entries
                .first()
                .is_some_and(|e| workspace.property_type(&e.original).is_some())
        {
            return Err("После просмотра назначен тип свойства. Повторите просмотр".into());
        }
        Ok(())
    }

    fn persist_types(&self, vault: &Vault, undo: bool) -> Result<()> {
        if undo && self.setting.is_none() {
            return Ok(());
        }
        let current = vault.workspace()?;
        let mut next = current.clone();
        self.update_types(&mut next, undo)?;
        if next != current {
            vault.save_workspace(&current, &next)?;
        }
        Ok(())
    }

    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn files(&self) -> impl ExactSizeIterator<Item = (&str, &str, usize)> {
        self.entries
            .iter()
            .map(|e| (e.path.as_str(), e.original.as_str(), e.row))
    }
    pub fn contains(&self, path: &str) -> bool {
        self.entries
            .binary_search_by(|e| e.path.as_str().cmp(path))
            .is_ok()
    }
}

fn renamed(text: &str, from: &str, to: &str) -> Result<String> {
    let (span, token) = change(text, Action::Rename, from, to)?;
    if text.get(span.clone()) != Some(from) || token != to {
        return Err("Не удалось проверить границы ключа".into());
    }
    let mut next = text.to_string();
    next.replace_range(span, to);
    Ok(next)
}

impl Vault {
    pub(crate) fn property_journal(&self) -> Result<PathBuf> {
        self.state_dir("property-rename", &self.root)
    }
    pub fn pending_property_rename(&self) -> Result<Option<PropertyRename>> {
        preferences::read(&self.property_journal()?)
    }

    pub fn plan_property_rename(
        &self,
        key: &CatalogKey,
        target: &str,
        cancel: impl Fn() -> bool,
    ) -> Result<(PropertyRename, crate::bases::PropertyUsage)> {
        if self.pending_property_rename()?.is_some() {
            return Err("Сначала завершите восстановление свойств".into());
        }
        let workspace = self.workspace()?;
        let setting = TypeMove::plan(&workspace, &key.folded, target)?;
        let mut entries = Vec::new();
        for path in &key.files {
            if cancel() {
                return Err("Просмотр отменён".into());
            }
            let prepare = || -> Result<Option<Entry>> {
                let note = self.read(path)?;
                let data = fields(&note.text)?;
                let field = data
                    .iter()
                    .find(|f| f.key.to_lowercase() == key.folded)
                    .ok_or("Ключ не найден. Обновите список свойств")?;
                if field.key == target {
                    return Ok(None);
                }
                let next = renamed(&note.text, &field.key, target)?;
                if renamed(&next, target, &field.key)? != note.text {
                    return Err("Не удалось проверить обратное переименование".into());
                }
                Ok(Some(Entry {
                    path: path.to_string(),
                    original: field.key.clone(),
                    row: field.row,
                    before: note.rev.clone(),
                    after: self.revision(path, note.encoded(&next)?.as_bytes()),
                }))
            };
            if let Some(entry) = prepare().map_err(|e| format!("{path} · {e}"))? {
                entries.push(entry);
            }
        }
        if entries.is_empty() {
            return Err("Нет изменений".into());
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let names = entries
            .iter()
            .map(|e| e.original.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let names = names.into_iter().collect::<Vec<_>>();
        let mut usage = self.property_usage([&key.folded, &target.to_lowercase()], &cancel)?;
        self.review_property_queries(&mut usage, &workspace, &names, target, &cancel)?;
        Ok((
            PropertyRename {
                target: target.into(),
                setting,
                entries,
            },
            usage,
        ))
    }

    fn patch_key(
        &self,
        entry: &Entry,
        target: &str,
        undo: bool,
        claims: &mut Claims,
    ) -> Result<()> {
        let (from, to, expected, result) = if undo {
            (target, entry.original.as_str(), &entry.after, &entry.before)
        } else {
            (entry.original.as_str(), target, &entry.before, &entry.after)
        };
        let note = self.read(&entry.path)?;
        if undo && note.rev == *result {
            return Ok(());
        }
        if note.rev != *expected {
            return Err("Ревизия изменилась".into());
        }
        let text = renamed(&note.text, from, to)?;
        if self.revision(&entry.path, note.encoded(&text)?.as_bytes()) != *result {
            return Err("Изменение не совпадает с просмотром".into());
        }
        let claim = claims
            .get_mut(&entry.path)
            .ok_or("Нет блокировки заметки")?;
        self.save_claimed(&entry.path, expected, &text, claim)?;
        Ok(())
    }

    // Explicit recovery choice. Preserve the journal outside the vault.
    pub fn archive_property_rename(&self, plan: &PropertyRename) -> Result<()> {
        let dir = self.property_journal()?;
        let _guard = Vault::writer(&dir.join("operation"))?;
        let journal = Some(plan.clone());
        if self.pending_property_rename()?.as_ref() != Some(plan) {
            return Err("Состояние операции изменилось. Обновите список".into());
        }
        let bytes = serde_json::to_vec(plan).map_err(crate::err)?;
        let archive = dir.join("archive").join(crate::hash(&bytes));
        if preferences::read::<Option<PropertyRename>>(&archive)? != journal {
            preferences::store(&archive, &None, &journal)?;
        }
        preferences::store(&dir, &journal, &None)
    }

    pub fn apply_property_rename(&self, plan: &PropertyRename, undo: bool) -> Result<()> {
        let dir = self.property_journal()?;
        let _guard = Vault::writer(&dir.join("operation"))?;
        let journal = Some(plan.clone());
        if !undo && self.pending_base_range()? {
            return Err("Проверьте прерванную вставку в Bases".into());
        }
        if self.pending_property_rename()?.as_ref() != undo.then_some(plan) {
            return Err("Состояние операции изменилось. Обновите список".into());
        }
        let mut claims = Claims::new();
        if !undo {
            self.claim_notes(plan.entries.iter().map(|e| &e.path).collect(), &mut claims)?;
            for e in &plan.entries {
                if self.changed(&e.path, &e.before) {
                    return Err(format!(
                        "{} · ревизия изменилась. Повторите просмотр",
                        e.path
                    ));
                }
                crate::access::writable(&self.checked(&e.path)?)
                    .map_err(|err| format!("{} · {err}", e.path))?;
            }
            plan.update_types(&mut self.workspace()?, false)?;
            preferences::store(&dir, &None, &journal)?;
        }
        let mut done = 0;
        let mut failure = None;
        if !undo {
            for entry in &plan.entries {
                if let Err(err) = self.patch_key(entry, &plan.target, false, &mut claims) {
                    failure = Some(format!("{} · {err}", entry.path));
                    break;
                }
                done += 1;
            }
        } else {
            done = plan.entries.len();
        }
        if !undo && failure.is_none() {
            failure = plan.persist_types(self, false).err();
        }
        if undo || failure.is_some() {
            let mut problems = Vec::new();
            let mut unresolved = Vec::new();
            for entry in plan.entries[..done].iter().rev() {
                let restored = self
                    .claim_notes([&entry.path].into_iter().collect(), &mut claims)
                    .and_then(|_| self.patch_key(entry, &plan.target, true, &mut claims));
                if undo {
                    claims.remove(&entry.path);
                }
                if let Err(err) = restored {
                    problems.push(format!("{} · {err}", entry.path));
                    unresolved.push(entry.clone());
                }
            }
            if !problems.is_empty() {
                unresolved.reverse();
                let remaining = Some(PropertyRename {
                    target: plan.target.clone(),
                    setting: if undo { plan.setting.clone() } else { None },
                    entries: unresolved,
                });
                preferences::store(&dir, &journal, &remaining)?;
                return Err(format!(
                    "Не восстановлено файлов · {}. {}",
                    problems.len(),
                    problems[0]
                ));
            }
        }
        if undo {
            plan.persist_types(self, true)?;
        }
        preferences::store(&dir, &journal, &None).map_err(|e| format!("Журнал не закрыт · {e}"))?;
        if let Some(reason) = failure {
            return Err(format!("Изменения отменены · {reason}"));
        }
        Ok(())
    }
}
