use super::*;

struct Entry {
    path: String,
    revision: String,
    key: [u64; 3],
    bytes: usize,
    attachment: Option<crate::pair::AttachmentPlan>,
}

/// A reviewed list of exact file revisions. No bodies or open handles are
/// retained while the user is deciding whether to proceed.
pub struct TreeTrashPlan {
    rows: Vec<Entry>,
    folder: Option<super::folder::Folder>,
    revision: String,
}

impl TreeTrashPlan {
    pub fn review(
        v: &Vault,
        paths: &BTreeSet<String>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        if paths.len() == 1
            && let Some(path) = paths.first().filter(|s| s.ends_with('/'))
        {
            let folder = super::folder::Folder::review(v, path, &cancelled)?;
            let mut rows = Vec::with_capacity(folder.files.len());
            let mut digest = blake3::Hasher::new();
            for (tail, rev) in &folder.files {
                let (key, bytes) = folder.identities[tail];
                let path = format!("{path}{tail}");
                digest.update(path.as_bytes());
                digest.update(&[0]);
                digest.update(rev.as_bytes());
                for n in key {
                    digest.update(&n.to_le_bytes());
                }
                rows.push(Entry {
                    path,
                    revision: rev.clone(),
                    key,
                    bytes,
                    attachment: None,
                });
            }
            return Ok(Self {
                rows,
                folder: Some(folder),
                revision: digest.finalize().to_string(),
            });
        }
        if paths.len() < 2 {
            return Err("Выберите несколько файлов".into());
        }
        Self::review_files(v, paths, cancelled)
    }

    pub fn review_closed_note(v: &Vault, path: &str, cancelled: impl Fn() -> bool) -> Result<Self> {
        if !v.contains_note(path) {
            return Err("Выберите заметку".into());
        }
        Self::review_files(v, &[path.to_owned()].into(), cancelled)
    }

    fn review_files(
        v: &Vault,
        paths: &BTreeSet<String>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        let drafts = crate::pair::drafts(v)?;
        let mut rows = Vec::with_capacity(paths.len());
        let mut digest = blake3::Hasher::new();
        for path in paths {
            if cancelled() {
                return Err("Отменено".into());
            }
            if path.chars().any(char::is_control) || drafts.contains(&hash(path.as_bytes())) {
                return Err(format!("Проверьте имя и черновики · {path}"));
            }
            digest.update(path.as_bytes());
            digest.update(&[0]);
            if !v.contains_note(path) {
                let plan = crate::pair::AttachmentPlan::review(
                    v,
                    path,
                    false,
                    UiLanguage::Ru,
                    &cancelled,
                )?;
                let key = plan.key();
                digest.update(plan.revision().as_bytes());
                for n in key {
                    digest.update(&n.to_le_bytes());
                }
                rows.push(Entry {
                    path: path.clone(),
                    revision: plan.revision().into(),
                    key,
                    bytes: plan.bytes(),
                    attachment: Some(plan),
                });
                continue;
            }
            let p = v.checked(path)?;
            let lock = NoteLock::acquire(&p)?;
            let (data, source) = access::read_pinned(
                &p,
                if v.restricted_inputs {
                    crate::reader::LIMIT
                } else {
                    u64::MAX
                },
            )?;
            lock.verify_file(&source)?;
            let key = NoteLock::file_key(&source)?;
            let revision = v.revision(path, &data);
            let raw = std::str::from_utf8(&data).map_err(err)?;
            Vault::decode_note(path, raw, revision.clone())?;
            if source.metadata().map_err(err)?.permissions().readonly() || v.destination(path)? != p
            {
                return Err(format!("Нельзя переместить · {path}"));
            }
            drop(source);
            digest.update(revision.as_bytes());
            for n in key {
                digest.update(&n.to_le_bytes());
            }
            rows.push(Entry {
                path: path.clone(),
                revision,
                key,
                bytes: data.len(),
                attachment: None,
            });
        }
        Ok(Self {
            folder: None,
            rows,
            revision: digest.finalize().to_hex().to_string(),
        })
    }

    pub fn is_folder(&self) -> bool {
        self.folder.is_some()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.rows
            .binary_search_by(|row| row.path.as_str().cmp(path))
            .is_ok()
    }

    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn entries(&self) -> impl ExactSizeIterator<Item = (&str, &str, usize, bool)> {
        self.rows.iter().map(|r| {
            (
                r.path.as_str(),
                r.revision.as_str(),
                r.bytes,
                r.attachment.is_some(),
            )
        })
    }

    pub fn commit(&self, v: &mut Vault) -> Result<usize> {
        if let Some(folder) = &self.folder {
            return folder.commit(v);
        }
        let mut claims = crate::note_lock::Claims::new();
        let mut media = std::collections::BTreeMap::new();
        // One lock order across notes and media, independent of tree sorting.
        for r in &self.rows {
            let lock = if let Some(plan) = &r.attachment {
                plan.claim_removal(v)?
            } else {
                NoteLock::acquire(&v.checked(&r.path)?)?
            };
            claims.insert(r.path.clone(), lock);
        }
        let mut writers = Vec::with_capacity(self.rows.len());
        let drafts = crate::pair::drafts(v)?;
        // Reject stale selections before adding anything to the trash.
        for r in &self.rows {
            let path = &r.path;
            if r.attachment.is_some() {
                if drafts.contains(&hash(path.as_bytes())) {
                    return Err(format!("Проверьте черновики · {path}"));
                }
                continue;
            }
            if claims[path].key()? != r.key
                || drafts.contains(&hash(path.as_bytes()))
                || v.changed(path, &r.revision)
                || v.checked(path)?
                    .metadata()
                    .map_err(err)?
                    .permissions()
                    .readonly()
            {
                return Err(format!("Проверьте изменения и черновики · {path}"));
            }
            writers.push(Vault::writer(&v.history_dir(path)?)?);
        }
        // Keep the entire batch pinned until all detaches have finished.
        let mut pinned = Vec::with_capacity(self.rows.len());
        for r in &self.rows {
            if let Some(plan) = &r.attachment {
                let lock = crate::note_lock::take_claim(&mut claims, &r.path)?;
                media.insert(r.path.as_str(), plan.archive_removal(v, lock)?);
                continue;
            }
            let (raw, key) = v.trash_source(&r.path, &r.revision, &claims[&r.path])?;
            if key != r.key {
                return Err(format!("Файл заменён · {}", r.path));
            }
            pinned.push(v.write_bin_record(&r.path, &r.revision, raw)?);
        }
        let drafts = crate::pair::drafts(v)?;
        for r in &self.rows {
            if drafts.contains(&hash(r.path.as_bytes())) {
                return Err(format!("Проверьте черновики · {}", r.path));
            }
            if let Some(plan) = &r.attachment {
                plan.verify_removal(v, &media[r.path.as_str()])?;
                continue;
            }
            if v.changed(&r.path, &r.revision) {
                return Err(format!("Заметка изменилась · {}", r.path));
            }
            claims[&r.path].verify(&v.checked(&r.path)?)?;
        }
        for (i, r) in self.rows.iter().enumerate() {
            let mut detach = || -> Result<()> {
                if let Some(plan) = &r.attachment {
                    if crate::pair::has_draft(v, &r.path)? {
                        return Err("Появился черновик".into());
                    }
                    let prepared = media
                        .remove(r.path.as_str())
                        .ok_or("Нет резервной копии вложения")?;
                    return plan.finish_removal(v, prepared);
                }
                let lock = crate::note_lock::take_claim(&mut claims, &r.path)?;
                v.detach_guarded(&r.path, &r.revision, lock, |v| {
                    if crate::pair::has_draft(v, &r.path)? {
                        return Err("Появился черновик".into());
                    }
                    Ok(())
                })
            };
            detach().map_err(|e| {
                format!(
                    "Перенесено {i} из {}. Проверьте {}, корзину и восстановление файлов · {e}",
                    self.rows.len(),
                    r.path
                )
            })?;
        }
        Ok(self.rows.len())
    }
}
