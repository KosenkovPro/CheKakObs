use super::*;
use std::collections::BTreeMap;

#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "reason")]
pub enum MoveBlock {
    Unsupported,
    InsideSource,
    InvalidName,
    AlreadyHere,
    Duplicate { other: String },
    Occupied,
    Unavailable { message: String },
}

#[derive(Serialize)]
pub struct MoveConflict {
    pub from: String,
    pub to: String,
    #[serde(flatten)]
    pub block: MoveBlock,
}

impl MoveConflict {
    pub fn message(&self, lang: UiLanguage) -> String {
        match &self.block {
            MoveBlock::Unsupported => lang.text("Перенос не поддерживается", "Move unsupported"),
            MoveBlock::InsideSource => lang.text(
                "Нельзя перенести папку внутрь себя",
                "Cannot move a folder into itself",
            ),
            MoveBlock::InvalidName => lang.text("Недопустимое имя", "Invalid name"),
            MoveBlock::AlreadyHere => lang.text("Уже в этой папке", "Already in this folder"),
            MoveBlock::Duplicate { other } => {
                return format!(
                    "{} · {other}",
                    lang.text("Совпадает с именем", "Same name as")
                );
            }
            MoveBlock::Occupied => lang.text("Имя занято", "Name already taken"),
            MoveBlock::Unavailable { message } => return message.clone(),
        }
        .into()
    }
}

impl Vault {
    // Collect path errors before taking any potentially expensive tree snapshots.
    // A nonempty conflict list always prevents construction of a plan.
    pub(super) fn move_targets(
        &self,
        files: &BTreeSet<String>,
        folder: &str,
        conflicts: &mut Vec<MoveConflict>,
    ) -> Result<BTreeMap<String, String>> {
        let mut batch = BTreeMap::new();
        let mut destinations = BTreeMap::new();
        for path in files {
            let supported = self.contains_note(path) || self.movable_entry(path);
            if supported
                && path
                    .match_indices('/')
                    .any(|(i, _)| files.contains(&path[..=i]) && i + 1 < path.len())
            {
                continue;
            }
            let source_name = path.trim_end_matches('/');
            let name = source_name.rsplit('/').next().unwrap_or_default();
            let dir = path.ends_with('/');
            let to_name = format!("{folder}{name}");
            let to = if dir {
                format!("{to_name}/")
            } else {
                to_name.clone()
            };
            let check = || -> Result<Option<MoveBlock>> {
                if !supported {
                    return Ok(Some(MoveBlock::Unsupported));
                }
                if name.is_empty() || to_name.contains(['#', '[', ']', '^', '%']) {
                    return Ok(Some(MoveBlock::InvalidName));
                }
                let source = self.entry_destination(source_name)?;
                let dest = self.entry_destination(&to_name)?;
                if dir
                    && (folder.starts_with(path)
                        || dest
                            .parent()
                            .is_some_and(|parent| parent.starts_with(&source)))
                {
                    return Ok(Some(MoveBlock::InsideSource));
                }
                if path == &to {
                    return Ok(Some(MoveBlock::AlreadyHere));
                }
                if let Some(other) = destinations.get(&to_name.to_lowercase()) {
                    return Ok(Some(MoveBlock::Duplicate {
                        other: String::clone(other),
                    }));
                }
                if tree::destination_taken(&source, &dest)? {
                    return Ok(Some(MoveBlock::Occupied));
                }
                Ok(None)
            };
            let block = check().unwrap_or_else(|message| Some(MoveBlock::Unavailable { message }));
            if let Some(block) = block {
                conflicts.push(MoveConflict {
                    from: path.clone(),
                    to,
                    block,
                });
            } else {
                destinations.insert(to_name.to_lowercase(), path.clone());
                batch.insert(path.clone(), to);
            }
        }
        if let Some(first) = conflicts.first() {
            return Err(format!(
                "{} · {} → {}",
                first.message(UiLanguage::default()),
                first.from,
                first.to
            ));
        }
        if batch.is_empty() {
            return Err("Выберите файлы или папки".into());
        }
        Ok(batch)
    }
}
