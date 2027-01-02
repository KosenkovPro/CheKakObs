//! Evidence for the ordered prefix of link rewrites. The main journal may be
//! many MiB, so never serialize it again for every individual replacement.
use super::*;

const FILE: &str = "last-links.bin";
const HEADER: usize = 32;
const RECORD: usize = 24 + 32;
const DAMAGED: &str = "Повреждён журнал записи ссылок. Откат остановлен";
type Key = [u64; 3];

fn record(run: &str, position: usize, key: Key) -> [u8; RECORD] {
    let mut bytes = [0u8; RECORD];
    for (out, part) in bytes[..24].as_chunks_mut::<8>().0.iter_mut().zip(key) {
        out.copy_from_slice(&part.to_le_bytes());
    }
    let mut h = blake3::Hasher::new();
    h.update(run.as_bytes());
    h.update(&(position as u64).to_le_bytes());
    h.update(&bytes[..24]);
    bytes[24..].copy_from_slice(h.finalize().as_bytes());
    bytes
}

impl Change {
    pub(super) fn verify_publication(&self, claims: &Claims) -> Result<()> {
        if let Some(expected) = self.published {
            let claim = claims.get(&self.path).ok_or("Нет блокировки заметки")?;
            if claim.key()? != expected {
                return Err(format!("Заметка заменена другим процессом · {}", self.path));
            }
        }
        Ok(())
    }
}

impl Journal {
    fn link_count(&self) -> usize {
        self.plan
            .edits
            .iter()
            .filter(|e| self.plan.tree.is_some() || e.path != self.plan.from)
            .count()
    }

    fn keep_recorded(&mut self, keys: Vec<Key>) {
        self.link_run = None;
        let mut keys = keys.into_iter();
        let tree = self.plan.tree.is_some();
        let source = &self.plan.from;
        let previous = self.plan.edits.len();
        self.plan.edits.retain_mut(|edit| {
            // A standalone note is created with its self-links already fixed.
            if !tree && edit.path == *source {
                return true;
            }
            edit.published = keys.next();
            edit.published.is_some()
        });
        let skipped = previous - self.plan.edits.len();
        if skipped != 0 {
            self.plan.details.clear();
            self.plan.warnings.push(format!(
                "Запись ссылок не начиналась в {skipped} файлах. Они исключены из отката ссылок."
            ));
        }
    }
}

impl Vault {
    pub(super) fn publish_rename_links(&self, j: &mut Journal, claims: &mut Claims) -> Result<()> {
        let mut keys = Vec::with_capacity(j.link_count());
        let result = (|| -> Result<()> {
            if j.link_count() == 0 {
                return self.journal(j);
            }
            let dir = self.rename_dir()?;
            let run = format!("{:032x}", fastrand::u128(..));
            let failure = |e| storage_error("журнал обновления ссылок в профиле", e);
            let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(failure)?;
            write_data(&mut tmp, run.as_bytes()).map_err(failure)?;
            sync_data(tmp.as_file()).map_err(failure)?;
            let mut progress = tmp.persist(dir.join(FILE)).map_err(|e| failure(e.error))?;
            j.link_run = Some(run.clone());
            self.journal(j)?;
            let p = &j.plan;
            for edit in &p.edits {
                if p.tree.is_none() && edit.path == p.from {
                    continue;
                }
                let path = p.remap(&edit.path).unwrap_or_else(|| edit.path.clone());
                let rev = self.revision(&path, edit.before.as_bytes());
                let claim = claims.get_mut(&edit.path).ok_or("Нет блокировки заметки")?;
                self.write_document_guarded(
                    &path,
                    &rev,
                    Some(claim),
                    DocumentKind::Note,
                    |old| {
                        encode(
                            &normalized(&edit.after),
                            old.starts_with('\u{feff}'),
                            old.contains("\r\n"),
                        )
                    },
                    |file| {
                        self.require_clean_move_note(&path)?;
                        if path != edit.path {
                            self.require_clean_move_note(&edit.path)?;
                        }
                        let key = NoteLock::file_key(file)?;
                        write_data(&mut progress, &record(&run, keys.len(), key))
                            .map_err(failure)?;
                        sync_data(&progress).map_err(failure)?;
                        keys.push(key);
                        #[cfg(test)]
                        trash::interrupt("rename-link-ready");
                        Ok(())
                    },
                )?;
                if keys.last() != Some(&claim.key()?) {
                    return Err(format!(
                        "Изменился идентификатор сохранённой заметки · {path}"
                    ));
                }
                #[cfg(test)]
                trash::interrupt(if p.tree.is_some() {
                    "tree-links"
                } else {
                    "rename-link-written"
                });
            }
            Ok(())
        })();
        // The same prefix is used for automatic rollback and crash recovery.
        j.keep_recorded(keys);
        result
    }

    pub(super) fn recover_link_progress(
        &self,
        j: &mut Journal,
        revision: String,
    ) -> Result<String> {
        let Some(run) = j.link_run.as_deref() else {
            return Ok(revision);
        };
        if run.len() != HEADER || j.phase != Phase::Created {
            return Err(DAMAGED.into());
        }
        let limit = (HEADER + j.link_count() * RECORD) as u64;
        let bytes = access::read_copy_limited(&self.rename_dir()?.join(FILE), limit)?;
        let records = bytes.strip_prefix(run.as_bytes()).ok_or(DAMAGED)?;
        if records.len() % RECORD != 0 {
            return Err(DAMAGED.into());
        }
        let mut keys = Vec::with_capacity(records.len() / RECORD);
        for (i, chunk) in records.as_chunks::<RECORD>().0.iter().enumerate() {
            let mut key = [0u64; 3];
            for (part, field) in key.iter_mut().zip(chunk[..24].as_chunks::<8>().0) {
                *part = u64::from_le_bytes(*field);
            }
            if *chunk != record(run, i, key) {
                return Err(DAMAGED.into());
            }
            keys.push(key);
        }
        if let Some(last) = keys.len().checked_sub(1)
            && let Some(edit) = j
                .plan
                .edits
                .iter()
                .filter(|e| j.plan.tree.is_some() || e.path != j.plan.from)
                .nth(last)
        {
            let path = j
                .plan
                .remap(&edit.path)
                .unwrap_or_else(|| edit.path.clone());
            j.plan.warnings.push(format!(
                "Последняя попытка записи · {path}. Перед заменой могла произойти остановка. При отмене будут проверены версия и идентификатор файла."
            ));
        }
        j.keep_recorded(keys);
        let mut digest = self.revision_hasher("rename-links");
        digest.update(revision.as_bytes());
        digest.update(&bytes);
        Ok(digest.finalize().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_attempted_link_writes_are_candidates_for_rollback() {
        if let Some(root) = std::env::var_os("CK_LINK_PREFIX_CHILD") {
            let mut v = Vault::open(Path::new(&root)).unwrap();
            let plan = v.plan_rename("a.md", "b.md").unwrap();
            v.apply_rename(plan, LinkPolicy::Once).unwrap();
            panic!("fault injection missed");
        }
        for point in ["rename-link-ready", "rename-link-written"] {
            let folder = tempfile::tempdir().unwrap();
            let root = folder.path();
            fs::write(root.join("a.md"), "body").unwrap();
            let old = "\u{feff}[[a]]\r\n";
            let new = "\u{feff}[[b]]\r\n";
            for path in ["one.md", "two.md"] {
                fs::write(root.join(path), old).unwrap();
            }
            let status=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","rename::publication::tests::only_attempted_link_writes_are_candidates_for_rollback"])
                .env("CK_LINK_PREFIX_CHILD",root)
                .env("CK_TEST_INTERRUPT",point)
                .status().unwrap();
            assert_eq!(status.code(), Some(53));
            let mut v = Vault::open(root).unwrap();
            let review = v.rename_undo_plan().unwrap();
            assert_eq!(review.files.len(), 1);
            assert_eq!(review.files[0].path, "one.md");
            let expected = if point == "rename-link-ready" {
                old
            } else {
                new
            };
            assert_eq!(fs::read(root.join("one.md")).unwrap(), expected.as_bytes());
            let ledger = v.rename_dir().unwrap().join(FILE);
            let bytes = fs::read(&ledger).unwrap();
            let mut damaged = bytes.clone();
            damaged[HEADER] ^= 1;
            fs::write(&ledger, damaged).unwrap();
            assert!(v.undo_moves_checked(Some(&review.revision)).is_err());
            assert!(root.join("b.md").exists());
            assert_eq!(fs::read(root.join("one.md")).unwrap(), expected.as_bytes());
            fs::write(&ledger, &bytes).unwrap();
            // Another writer independently made exactly the proposed edit.
            fs::write(root.join("two.md"), new).unwrap();
            v.undo_moves_checked(Some(&review.revision)).unwrap();
            assert_eq!(fs::read(root.join("one.md")).unwrap(), old.as_bytes());
            assert_eq!(fs::read(root.join("two.md")).unwrap(), new.as_bytes());
            assert_eq!(fs::read(root.join("a.md")).unwrap(), b"body");
            assert!(!root.join("b.md").exists());
        }
    }

    #[test]
    fn identical_replacements_are_not_ours_to_remove_or_overwrite() {
        for file in ["b.md", "index.md"] {
            let folder = tempfile::tempdir().unwrap();
            let root = folder.path();
            fs::write(root.join("a.md"), "body").unwrap();
            fs::write(root.join("index.md"), "[[a]]").unwrap();
            let mut v = Vault::open(root).unwrap();
            let plan = v.plan_rename("a.md", "b.md").unwrap();
            v.apply_rename(plan, LinkPolicy::Once).unwrap();
            let path = root.join(file);
            let held = folder.path().join(".held");
            fs::rename(&path, &held).unwrap();
            fs::copy(&held, &path).unwrap();
            assert!(v.undo_moves().is_err());
            assert_eq!(fs::read(root.join("b.md")).unwrap(), b"body");
            assert_eq!(fs::read(root.join("index.md")).unwrap(), b"[[b]]");
            assert!(!root.join("a.md").exists());
        }
    }
}
