//! Reviewed CLI moves share the desktop journal. A reader alone cannot commit one.
use super::*;

pub enum MoveReview {
    Forward {
        plan: RenamePlan,
        update: bool,
        replaces_undo: bool,
    },
    Undo(UndoPlan),
}

pub struct FileMove {
    owner: VaultReader,
    vault: Vault,
    review: MoveReview,
    head: Option<(String, bool)>,
    token: String,
}

fn drafts<'a>(
    vault: &Vault,
    moves: &'a [(String, String)],
    files: impl Iterator<Item = &'a str>,
) -> Result<()> {
    let list = vault.draft_listing(|| false)?;
    if list.skipped != 0 {
        return Err("Не удалось проверить все черновики".into());
    }
    // Older drafts live beside the snapshots, keyed by the exact original path.
    // Either end may already exist when recovering a partially moved directory.
    let mut paths = files.map(str::to_owned).collect::<BTreeSet<_>>();
    for (a, b) in moves {
        for (src, dst) in [(a, b), (b, a)] {
            paths.insert(src.clone());
            if src.ends_with('/') {
                for path in vault
                    .paths
                    .range(src.clone()..)
                    .take_while(|p| p.starts_with(src))
                {
                    paths.insert(path.clone());
                    paths.insert(format!("{dst}{}", &path[src.len()..]));
                }
            }
        }
    }
    for path in &paths {
        if path.to_ascii_lowercase().ends_with(".md") && vault.legacy_draft_exists(path)? {
            return Err(format!("Сначала разберите архивный черновик · {path:?}"));
        }
    }
    if list.entries.is_empty() {
        return Ok(());
    }
    let affected = paths
        .iter()
        .map(|p| crate::pair::path_key(p))
        .collect::<BTreeSet<_>>();
    for draft in list.entries {
        let path = crate::pair::path_key(&draft.path);
        if affected.contains(&path)
            || path
                .match_indices('/')
                .any(|(i, _)| affected.contains(&path[..=i]))
        {
            return Err(format!("Сначала разберите черновик · {:?}", draft.path));
        }
    }
    Ok(())
}

fn forward_drafts(v: &Vault, plan: &RenamePlan, update: bool) -> Result<()> {
    drafts(
        v,
        &plan.moves(),
        plan.files().filter(|_| update).map(|(path, _)| path),
    )
}

impl FileMove {
    fn open(root: &Path, reader: &VaultReader) -> Result<(VaultReader, Vault)> {
        let BodyEditor(owner) = BodyEditor::open(root, reader)?;
        let mut vault = Vault::open(&owner.root)?;
        vault.restricted_inputs = true;
        if !owner.matches_vault(&vault) {
            return Err("Корень изменился".into());
        }
        if vault.pending_composition()? {
            return Err("Сначала отмените прерванную компоновку".into());
        }
        Ok((owner, vault))
    }

    pub fn preview(
        root: &Path,
        reader: &VaultReader,
        from: &str,
        to: &str,
        update: bool,
    ) -> Result<Self> {
        if ![from, to]
            .into_iter()
            .all(|p| safe_name(p.strip_suffix('/').unwrap_or(p)))
            || (!from.ends_with('/') && to.ends_with('/'))
        {
            return Err("Нужны относительные пути с полным именем".into());
        }
        let (owner, vault) = Self::open(root, reader)?;
        let head = vault.move_head()?;
        let plan = vault.plan_rename(from, to)?;
        forward_drafts(&vault, &plan, update)?;
        let mut h = vault.revision_hasher("ckobs-move-v1");
        serde_json::to_writer(&mut h, &(update, &head, &plan)).map_err(err)?;
        let token = h.finalize().to_string();
        let replaces_undo = head.as_ref().is_some_and(|(_, active)| *active);
        owner.check()?;
        Ok(Self {
            owner,
            vault,
            review: MoveReview::Forward {
                plan,
                update,
                replaces_undo,
            },
            head,
            token,
        })
    }

    pub fn undo(root: &Path, reader: &VaultReader) -> Result<Self> {
        let (owner, vault) = Self::open(root, reader)?;
        let plan = vault.rename_undo_plan()?;
        if plan.state == UndoState::Undone {
            return Err("Перемещение уже отменено".into());
        }
        drafts(
            &vault,
            &plan.moves,
            plan.files.iter().map(|f| f.path.as_str()),
        )?;
        let token = vault
            .revision_hasher("ckobs-move-undo-v1")
            .update(plan.revision.as_bytes())
            .finalize()
            .to_string();
        owner.check()?;
        Ok(Self {
            owner,
            vault,
            review: MoveReview::Undo(plan),
            head: None,
            token,
        })
    }

    pub fn review(&self) -> &MoveReview {
        &self.review
    }
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn commit(self, confirm: &str) -> Result<()> {
        if self.token != confirm {
            return Err("План изменился. Повторите предпросмотр".into());
        }
        let Self {
            owner,
            mut vault,
            review,
            head,
            ..
        } = self;
        owner.check()?;
        match review {
            MoveReview::Forward { plan, update, .. } => {
                let policy = if update {
                    LinkPolicy::Once
                } else {
                    LinkPolicy::Skip
                };
                vault
                    .apply_guarded_rename(plan, policy, |v, p| {
                        if v.move_head()? != head {
                            return Err("Журнал перемещения изменился".into());
                        }
                        forward_drafts(v, p, update)?;
                        owner.check()
                    })
                    .map_err(RenameFailure::into_message)?;
            }
            MoveReview::Undo(plan) => {
                vault.undo_moves_reviewed(Some(&plan.revision), |v, moves| {
                    drafts(v, moves, plan.files.iter().map(|f| f.path.as_str()))?;
                    owner.check()
                })?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_binds_links_and_journal_and_undo_preserves_bytes() {
        let dir = tempfile::Builder::new()
            .prefix("ckobs-move-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        let raw = "\u{feff}---\r\nkey: '07'\r\n---\r\n[[Old]]\r\n";
        fs::write(root.join("Old.md"), "body").unwrap();
        fs::write(root.join("Index.md"), raw).unwrap();
        let reader = VaultReader::open(root).unwrap();
        let review = |update| FileMove::preview(root, &reader, "Old.md", "New.md", update).unwrap();
        let token = review(true).token().to_owned();
        assert!(review(false).commit(&token).is_err());
        assert!(!root.join("New.md").exists());
        fs::write(root.join("Index.md"), "[[Old]] extra").unwrap();
        assert!(review(true).commit(&token).is_err());
        fs::write(root.join("Index.md"), raw).unwrap();
        review(true).commit(&token).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("Index.md")).unwrap(),
            raw.replace("Old", "New")
        );
        let undo = FileMove::undo(root, &reader).unwrap();
        let back = undo.token().to_owned();
        assert!(undo.commit(&token).is_err());
        FileMove::undo(root, &reader)
            .unwrap()
            .commit(&back)
            .unwrap();
        assert_eq!(fs::read(root.join("Index.md")).unwrap(), raw.as_bytes());
        assert!(review(true).commit(&token).is_err());
        assert!(root.join("Old.md").exists());
    }

    #[test]
    fn draft_appearing_at_nested_destination_blocks_commit() {
        let dir = tempfile::Builder::new()
            .prefix("ckobs-move-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        fs::create_dir(root.join("A")).unwrap();
        fs::write(root.join("A/a.md"), "body").unwrap();
        let reader = VaultReader::open(root).unwrap();
        let action = FileMove::preview(root, &reader, "A/", "B/", true).unwrap();
        let token = action.token().to_owned();
        let v = &action.vault;
        let archive = v.recovery_dir("history", &v.root.join("B/a.md")).unwrap();
        fs::create_dir_all(&archive).unwrap();
        fs::write(archive.join("draft-1.md"), "keep").unwrap();
        assert!(action.commit(&token).is_err());
        assert!(root.join("A/a.md").exists());
        assert!(!root.join("B").exists());
    }
}
