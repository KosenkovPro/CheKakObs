//! Reviewed CLI moves share the desktop journal. A reader alone cannot commit one.
use super::*;
mod profile;
pub use profile::MoveProfile;
use profile::ProfilePlan;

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
    profile: ProfilePlan,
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
        Self::forward(root, reader, update, None, |vault| {
            vault.plan_rename(from, to)
        })
    }

    /// A file destination can also be the root or an indexed folder.
    /// Resolve it on the very snapshot used to build the reviewed plan.
    pub fn preview_move(
        root: &Path,
        reader: &VaultReader,
        from: &str,
        to: &str,
        update: bool,
    ) -> Result<Self> {
        if from.ends_with('/') {
            return Self::preview(root, reader, from, to, update);
        }
        let dest = to.strip_suffix('/').unwrap_or(to);
        if !safe_name(from) || (to != "/" && !safe_name(dest)) {
            return Err("Нужны относительные пути файла и назначения".into());
        }
        Self::forward(root, reader, update, None, |vault| {
            let folder = if to == "/" {
                String::new()
            } else {
                format!("{dest}/")
            };
            if to.ends_with('/') || vault.folders.contains(&folder) {
                vault.plan_move_files(&BTreeSet::from([from.to_owned()]), &folder)
            } else {
                vault.plan_rename(from, to)
            }
        })
    }

    /// Keep a single reviewed plan even when a selected directory subsumes
    /// another selected entry. An empty destination denotes the vault root.
    pub fn preview_batch(
        root: &Path,
        reader: &VaultReader,
        paths: Vec<String>,
        folder: &str,
        update: bool,
    ) -> Result<Self> {
        if paths.is_empty()
            || paths
                .iter()
                .any(|p| !safe_name(p.strip_suffix('/').unwrap_or(p)))
        {
            return Err("Нужен список относительных путей файлов и папок".into());
        }
        if !folder.is_empty() && !folder.strip_suffix('/').is_some_and(safe_name) {
            return Err("Папка назначения должна быть относительной и заканчиваться на /".into());
        }
        let count = paths.len();
        let selection = paths.into_iter().collect::<BTreeSet<_>>();
        if selection.len() != count {
            return Err("Путь указан несколько раз".into());
        }
        Self::forward(root, reader, update, Some(&selection), |vault| {
            let (plan, conflicts) = vault.review_move_files(&selection, folder);
            if conflicts.len() > 1 {
                return Err(conflicts
                    .iter()
                    .map(|c| {
                        format!(
                            "{} · {:?} → {:?}",
                            c.message(Default::default()),
                            c.from,
                            c.to
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            plan
        })
    }

    fn forward(
        root: &Path,
        reader: &VaultReader,
        update: bool,
        selection: Option<&BTreeSet<String>>,
        build: impl FnOnce(&Vault) -> Result<RenamePlan>,
    ) -> Result<Self> {
        let (owner, vault) = Self::open(root, reader)?;
        let head = vault.move_head()?;
        let plan = build(&vault)?;
        forward_drafts(&vault, &plan, update)?;
        let profile = ProfilePlan::new(&vault, &plan.moves());
        let mut h = if let Some(paths) = selection {
            let mut h = vault.revision_hasher("ckobs-move-batch-v1");
            serde_json::to_writer(&mut h, paths).map_err(err)?;
            h
        } else {
            vault.revision_hasher("ckobs-move-v2")
        };
        serde_json::to_writer(&mut h, &(update, &head, &plan, &profile)).map_err(err)?;
        let token = h.finalize().to_string();
        let replaces_undo = head.as_ref().is_some_and(|(_, active)| *active);
        owner.check()?;
        Ok(Self {
            owner,
            vault,
            profile,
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
        let profile = ProfilePlan::new(&vault, &plan.moves);
        let mut h = vault.revision_hasher("ckobs-move-undo-v2");
        serde_json::to_writer(&mut h, &(&plan.revision, &profile)).map_err(err)?;
        let token = h.finalize().to_string();
        owner.check()?;
        Ok(Self {
            owner,
            vault,
            profile,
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

    pub fn profile(&self) -> &MoveProfile {
        &self.profile.info
    }

    pub fn commit(self, confirm: &str) -> Result<Vec<String>> {
        if self.token != confirm {
            return Err("План изменился. Повторите предпросмотр".into());
        }
        let Self {
            owner,
            mut vault,
            review,
            profile,
            head,
            ..
        } = self;
        owner.check()?;
        let mut warnings = Vec::new();
        let save = |v: &Vault| {
            warnings = profile.save(v, &owner);
        };
        match review {
            MoveReview::Forward { plan, update, .. } => {
                let policy = if update {
                    LinkPolicy::Once
                } else {
                    LinkPolicy::Skip
                };
                vault
                    .apply_guarded_rename(
                        plan,
                        policy,
                        |v, p| {
                            if v.move_head()? != head {
                                return Err("Журнал перемещения изменился".into());
                            }
                            forward_drafts(v, p, update)?;
                            profile.check(v, &p.moves())?;
                            owner.check()
                        },
                        save,
                    )
                    .map_err(RenameFailure::into_message)?;
            }
            MoveReview::Undo(plan) => {
                vault.undo_moves_reviewed(
                    Some(&plan.revision),
                    |v, moves| {
                        drafts(v, moves, plan.files.iter().map(|f| f.path.as_str()))?;
                        profile.check(v, moves)?;
                        owner.check()
                    },
                    save,
                )?;
            }
        }
        Ok(warnings)
    }
}

/// Separate from a file move: changing this preference never edits a note.
pub struct LinkPreference {
    before: bool,
    after: bool,
    token: String,
    root: std::path::PathBuf,
}

impl LinkPreference {
    pub fn review(reader: &VaultReader, after: bool) -> crate::Result<Self> {
        let before = reader.saved_auto_links()?;
        let root = reader.root.clone();
        let token = reader
            .profile_owner()?
            .revision("settings/alwaysUpdateLinks", &[before as u8, after as u8]);
        Ok(Self {
            before,
            after,
            token,
            root,
        })
    }

    pub fn before(&self) -> bool {
        self.before
    }
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn apply(self, reader: &VaultReader, confirm: &str) -> crate::Result<()> {
        if self.root != reader.root || self.token != confirm || self.before == self.after {
            return Err("Повторите предпросмотр настройки ссылок".into());
        }
        reader
            .profile_owner()?
            .change_auto_links(self.before, self.after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_file_to_existing_directory_and_root() {
        let dir = tempfile::Builder::new()
            .prefix("CKReader-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Inbox")).unwrap();
        fs::write(root.join("Note.md"), "body").unwrap();
        let reader = VaultReader::open(root).unwrap();
        let preview = |from: &str, to: &str| FileMove::preview_move(root, &reader, from, to, true);
        let token = preview("Note.md", "Inbox").unwrap().token().to_owned();
        assert!(preview("Note.md", "Missing/").is_err());
        assert!(preview("Note.md", "../").is_err());
        preview("Note.md", "Inbox/")
            .unwrap()
            .commit(&token)
            .unwrap();
        let back = preview("Inbox/Note.md", "/").unwrap();
        let token = back.token().to_owned();
        back.commit(&token).unwrap();
        assert_eq!(fs::read_to_string(root.join("Note.md")).unwrap(), "body");
    }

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
    fn batch_review_binds_all_entries_and_restores_one_journal() {
        let dir = tempfile::Builder::new()
            .prefix("ckobs-batch-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Notes")).unwrap();
        fs::create_dir(root.join("Archive")).unwrap();
        fs::write(root.join("Notes/One.md"), "one").unwrap();
        fs::write(root.join("Two.md"), "two").unwrap();
        let raw = "\u{feff}---\r\nkey: '07'\r\n---\r\n[[Notes/One]]\r\n";
        fs::write(root.join("Index.md"), raw).unwrap();
        let reader = VaultReader::open(root).unwrap();
        let preview = |paths: &[&str]| {
            FileMove::preview_batch(
                root,
                &reader,
                paths.iter().map(|s| s.to_string()).collect(),
                "Archive/",
                true,
            )
        };
        for bad in [
            &[][..],
            &["Two.md", "Two.md"],
            &["../Two.md"],
            &[".obsidian/"],
        ] {
            assert!(preview(bad).is_err());
        }
        let paths = ["Notes/", "Notes/One.md", "Two.md"];
        let token = preview(&paths).unwrap().token().to_owned();
        // Selection changes invalidate confirmation even if the same roots move.
        assert!(
            preview(&["Notes/", "Two.md"])
                .unwrap()
                .commit(&token)
                .is_err()
        );
        assert!(root.join("Two.md").exists());
        preview(&["Two.md", "Notes/One.md", "Notes/"])
            .unwrap()
            .commit(&token)
            .unwrap();
        assert!(root.join("Archive/Two.md").exists());
        assert!(root.join("Archive/Notes/One.md").exists());
        assert_eq!(
            fs::read_to_string(root.join("Index.md")).unwrap(),
            raw.replace("Notes/One", "Archive/Notes/One")
        );
        let undo = FileMove::undo(root, &reader).unwrap();
        let back = undo.token().to_owned();
        undo.commit(&back).unwrap();
        assert_eq!(fs::read(root.join("Index.md")).unwrap(), raw.as_bytes());
        assert!(root.join("Two.md").exists());
        assert!(root.join("Notes/One.md").exists());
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
