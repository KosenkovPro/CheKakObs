use super::*;
use std::{collections::BTreeMap, io::Seek};
mod portable;

const PREFIX: &str = "CheKakObs-";
type Files = BTreeMap<String, String>;

#[derive(Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    slot: String,
    root_key: [u64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<[u64; 3]>,
    files: Files,
}

pub(super) struct Folder {
    root: PathBuf,
    path: String,
    key: [u64; 3],
    pub(super) files: Files,
    pub(super) identities: BTreeMap<String, ([u64; 3], usize)>,
}

fn directory(path: &Path) -> Result<fs::File> {
    if !access::plain_directory(path)? {
        return Err("Папка недоступна".into());
    }
    #[cfg(windows)]
    {
        access::pin_directory(path, false)
    }
    #[cfg(not(windows))]
    {
        fs::File::open(path).map_err(err)
    }
}

fn identity(path: &Path) -> Result<[u64; 3]> {
    NoteLock::file_key(&directory(path)?)
}

fn move_folder(v: &Vault, from: &Path, to: &Path, key: [u64; 3]) -> Result<()> {
    #[cfg(windows)]
    let _src = access::pin_parents(&v.root, from)?;
    #[cfg(windows)]
    let _dst = access::pin_parents(&v.root, to)?;
    if !from.starts_with(&v.root)
        || !to.starts_with(&v.root)
        || !access::plain_directory(to.parent().ok_or("Нет папки")?)?
        || identity(from)? != key
    {
        return Err("Папка изменилась".into());
    }
    #[cfg(windows)]
    {
        let handle = access::pin_directory(from, true)?;
        if NoteLock::file_key(&handle)? != key {
            return Err("Папка заменена".into());
        }
        access::rename_verified(&handle, to)
    }
    #[cfg(not(windows))]
    {
        crate::rename::transfer_folder(from, to)
    }
}

impl Folder {
    pub(super) fn review(v: &Vault, path: &str, cancel: &dyn Fn() -> bool) -> Result<Self> {
        let name = path.strip_suffix('/').ok_or("Выберите папку")?;
        if !v.folders.contains(path) {
            return Err("Папка недоступна".into());
        }
        let root = v.entry_destination(name)?;
        let key = identity(&root)?;
        v.check_folder_reservations(name, cancel)?;
        let mut identities = BTreeMap::new();
        let files = v.snapshot_with(
            path,
            |p| {
                let f = access::pinned_copy(p)?;
                let tail = crate::file_paths::disk_relative(p.strip_prefix(&root).map_err(err)?)
                    .ok_or("Имя файла")?;
                identities.insert(
                    tail,
                    (
                        NoteLock::file_key(&f)?,
                        usize::try_from(f.metadata().map_err(err)?.len()).map_err(err)?,
                    ),
                );
                Ok(f)
            },
            cancel,
        )?;
        for (tail, hash) in &files {
            if hash.is_empty() {
                identities.insert(
                    tail.clone(),
                    (
                        if tail.is_empty() {
                            key
                        } else {
                            identity(&root.join(tail.trim_end_matches('/')))?
                        },
                        0,
                    ),
                );
            }
        }
        if identities.len() != files.len() || identity(&root)? != key {
            return Err("Изменился состав папки".into());
        }
        Ok(Self {
            root,
            path: path.into(),
            key,
            files,
            identities,
        })
    }

    pub(super) fn commit(&self, v: &mut Vault) -> Result<usize> {
        let _writer = Vault::writer(&v.bin()?)?;
        let _rename = Vault::writer(&v.rename_dir()?)?;
        if v.pending_rename()? {
            return Err("Завершите переименование".into());
        }
        let current = Self::review(v, &self.path, &|| false)?;
        if current.root != self.root
            || current.key != self.key
            || current.files != self.files
            || current.identities != self.identities
        {
            return Err("Состав или содержимое папки изменились".into());
        }
        let mut locks = Vec::new();
        for (tail, digest) in &self.files {
            if digest.is_empty() {
                continue;
            }
            let lock = NoteLock::acquire(&self.root.join(tail))?;
            if lock.key()? != self.identities[tail].0 {
                return Err("Файл заменён".into());
            }
            locks.push(lock);
        }
        let bin = v.root.join(".trash");
        if !access::plain_directory(&bin)? {
            fs::create_dir(&bin).map_err(err)?;
        }
        let _bin = directory(&bin)?;
        let slot = tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(16)
            .tempdir_in(&bin)
            .map_err(err)?
            .keep();
        let manifest = Manifest {
            slot: slot
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Нет имени корзины")?
                .into(),
            root_key: self.key,
            origin: Some(identity(&v.root)?),
            files: self.files.clone(),
        };
        let target = manifest.payload(v, &self.path)?;
        let _slot = directory(&slot)?;
        let _record = manifest.publish(&slot, &self.path)?;
        v.check_folder_reservations(&self.path, &|| false)?;
        move_folder(v, &self.root, &target, self.key)?;
        if let Err(e) = manifest.verify(v, &self.path, &target) {
            if move_folder(v, &target, &self.root, self.key).is_err() {
                return Err(format!(
                    "Проверьте папку в корзине · {} · {e}",
                    target.display()
                ));
            }
            return Err(format!("Папка возвращена на место · {e}"));
        }
        v.refresh_move()
            .map_err(|e| format!("Папка в корзине. Обновите список · {e}"))?;
        Ok(self.files.len())
    }
}

impl Manifest {
    fn payload(&self, v: &Vault, path: &str) -> Result<PathBuf> {
        let stem = path.strip_suffix('/').ok_or("Недопустимый путь папки")?;
        v.validate_entry_path(stem)?;
        let id = self.slot.strip_prefix(PREFIX).ok_or("Имя корзины")?;
        if id.len() != 16 || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err("Имя корзины".into());
        }
        let bin = v.root.join(".trash");
        let slot = bin.join(&self.slot);
        if !access::plain_directory(&bin)? || !access::plain_directory(&slot)? {
            return Err("Корзина недоступна".into());
        }
        Ok(slot.join(stem.rsplit('/').next().ok_or("Имя папки")?))
    }

    fn verify(&self, v: &Vault, path: &str, root: &Path) -> Result<()> {
        if self.payload(v, path)? != root || identity(root)? != self.root_key {
            return Err("Папка в корзине заменена".into());
        }
        self.verify_tree(v, path, root)
    }

    fn verify_tree(&self, v: &Vault, path: &str, root: &Path) -> Result<()> {
        let mut remaining = self.files.clone();
        for e in walkdir::WalkDir::new(root).follow_root_links(false) {
            let e = e.map_err(err)?;
            let p = e.path();
            let relative = p
                .strip_prefix(root)
                .map_err(err)?
                .to_str()
                .ok_or("Недопустимый путь")?;
            #[cfg(unix)]
            if relative.contains('\\') {
                return Err("Недопустимый путь".into());
            }
            let mut tail = relative.replace('\\', "/");
            if !tail.is_empty() {
                v.validate_entry_path(&format!("{path}{tail}"))?;
                if e.file_type().is_dir() {
                    tail.push('/');
                }
            }
            let expected = remaining.remove(&tail).ok_or("Новые файлы в папке")?;
            if e.path_is_symlink() || p.canonicalize().map_err(err)? != p {
                return Err("Изменился путь".into());
            }
            if expected.is_empty() {
                if !access::plain_directory(p)? {
                    return Err("Папка недоступна".into());
                }
            } else {
                if !e.file_type().is_file() {
                    return Err("Изменился тип файла".into());
                }
                let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default();
                let canvas = ext.eq_ignore_ascii_case("canvas");
                let digest = if canvas || ext.eq_ignore_ascii_case("base") {
                    let limit = if canvas { 8 << 20 } else { 1 << 20 };
                    let (data, _held) = access::read_pinned(p, limit)?;
                    let text = std::str::from_utf8(&data).map_err(err)?;
                    if canvas {
                        v.check_canvas_move(&format!("{path}{tail}"), text)?;
                    } else {
                        crate::bases::check_inline_source(
                            text.strip_prefix('\u{feff}').unwrap_or(text),
                        )?;
                    }
                    hash(&data)
                } else {
                    if !ext.eq_ignore_ascii_case("md") && !crate::pair::attachment_path(&tail) {
                        return Err(format!("Неподдерживаемый файл в корзине · {tail}"));
                    }
                    let mut h = blake3::Hasher::new();
                    h.update_reader(access::pinned_copy(p)?).map_err(err)?;
                    h.finalize().to_string()
                };
                if digest != expected {
                    return Err(format!("Файл изменился · {tail}"));
                }
            }
        }
        if !remaining.is_empty() || identity(root)? != self.root_key {
            return Err("Состав папки изменился".into());
        }
        Ok(())
    }
}

impl Vault {
    pub(super) fn folder_record_key(&self, path: &str, raw: &str) -> Result<[u64; 3]> {
        let m: Manifest = serde_json::from_str(raw).map_err(err)?;
        let key = identity(&m.payload(self, path)?)?;
        // Cloning a vault gives the vault and all its children new identities.
        // On the originating volume keep requiring the actual moved directory.
        if key != m.root_key && (m.origin.is_none() || m.origin == Some(identity(&self.root)?)) {
            return Err("Исходная папка заменена".into());
        }
        Ok(key)
    }

    fn reviewed_folder(&self, item: &Deleted, raw: &str) -> Result<Manifest> {
        let mut m: Manifest = serde_json::from_str(raw).map_err(err)?;
        let current = self.folder_record_key(&item.path, raw)?;
        if Some(current) != item.folder_key {
            return Err("Папка в корзине заменена. Обновите список".into());
        }
        m.root_key = current;
        Ok(m)
    }

    pub(crate) fn folder_preview(&self, item: &Deleted) -> Result<(String, String, bool, String)> {
        let (raw, _pin) = self.pinned_deleted_bytes(item)?;
        let m = self.reviewed_folder(item, &raw)?;
        let source = m.payload(self, &item.path)?;
        m.verify(self, &item.path, &source)?;
        let stem = item.path.trim_end_matches('/');
        let original = self.entry_destination(stem);
        let free = original
            .as_ref()
            .is_ok_and(|p| !p.try_exists().unwrap_or(true))
            && self.check_restored_folder(stem, &m.files).is_ok();
        let dest = if original.is_ok() {
            item.path.clone()
        } else {
            format!("{}/", stem.rsplit('/').next().ok_or("Имя папки")?)
        };
        let text = m
            .files
            .keys()
            .map(|tail| format!("{}{tail}", item.path))
            .collect::<Vec<_>>()
            .join("\n");
        Ok((dest, text, free, item.rev.clone()))
    }

    pub(crate) fn folder_copy_preview(
        &self,
        item: &Deleted,
        to: Option<&str>,
    ) -> Result<(String, Option<String>)> {
        let (_, text, _, rev) = self.folder_preview(item)?;
        let Some(to) = to else {
            return Ok((text, None));
        };
        let name = to.strip_suffix('/').unwrap_or(to);
        let dest = self.entry_destination(name)?;
        if dest.try_exists().map_err(err)? || dest.symlink_metadata().is_ok() {
            return Err("Путь папки занят".into());
        }
        let (raw, _pin) = self.pinned_deleted_bytes(item)?;
        let manifest = self.reviewed_folder(item, &raw)?;
        self.check_restored_folder(name, &manifest.files)?;
        let mut h = self.revision_hasher(&item.path);
        h.update(b"ckobs-folder-copy-v1\0");
        h.update(
            &serde_json::to_vec(&(
                rev,
                item.key,
                item.folder_key,
                to,
                identity(&self.root)?,
                identity(dest.parent().ok_or("Нет папки")?)?,
            ))
            .map_err(err)?,
        );
        Ok((text, Some(h.finalize().to_string())))
    }

    pub(crate) fn copy_folder_record(
        &mut self,
        item: &Deleted,
        exact: Option<&str>,
    ) -> Result<(String, Option<Note>)> {
        let _guard = Self::writer(&self.bin()?)?;
        let (r, source) = self.pinned_record(&item.source)?;
        item.verify_source(&source)?;
        if item.rev != r.rev || item.path != r.path {
            return Err("Папка изменилась".into());
        }
        self.restore_folder_record(item, r, source, true, exact, true)
            .map(|p| p.0)
    }

    pub(super) fn restore_folder_record(
        &mut self,
        item: &Deleted,
        r: Record,
        mut source: fs::File,
        force_copy: bool,
        exact: Option<&str>,
        keep: bool,
    ) -> Result<((String, Option<Note>), bool)> {
        let _rename = Self::writer(&self.rename_dir()?)?;
        if self.pending_rename()? {
            return Err("Завершите переименование".into());
        }
        let m = self.reviewed_folder(item, &r.raw)?;
        let from = m.payload(self, &item.path)?;
        m.verify(self, &item.path, &from)?;
        let stem = item.path.trim_end_matches('/');
        let base = if self.entry_destination(stem).is_ok() {
            stem
        } else {
            stem.rsplit('/').next().ok_or("Имя папки")?
        };
        let available = |name: &str| -> Result<bool> {
            let path = self.entry_destination(name)?;
            Ok(!path.try_exists().map_err(err)?
                && path.symlink_metadata().is_err()
                && self.check_restored_folder(name, &m.files).is_ok())
        };
        let name = if let Some(value) = exact {
            let name = value.strip_suffix('/').unwrap_or(value);
            if !available(name)? {
                return Err("Путь папки занят".into());
            }
            name.to_owned()
        } else if !force_copy && available(base)? {
            base.to_owned()
        } else {
            let mut choice = None;
            for n in 1..=10000 {
                let name = format!("{base} ({n})");
                if available(&name)? {
                    choice = Some(name);
                    break;
                }
            }
            choice.ok_or("Нет свободного имени папки")?
        };
        let dest = self.entry_destination(&name)?;
        for tail in m.files.keys().filter(|s| !s.is_empty()) {
            self.validate_entry_path(&format!("{name}/{}", tail.trim_end_matches('/')))?;
        }
        let payload = serde_json::to_vec(&r).map_err(err)?;
        source.rewind().map_err(err)?;
        if !access::matches_bytes(&source, &payload)? {
            return Err("Запись изменилась".into());
        }
        let mut removed = false;
        if keep {
            let vault_key = identity(&self.root)?;
            self.copy_trashed_folder(&from, &name, &m.files, || {
                if identity(&self.root)? != vault_key {
                    return Err("Хранилище заменено".into());
                }
                let (raw, _pin) = self.pinned_deleted_bytes(item)?;
                self.reviewed_folder(item, &raw)?
                    .verify(self, &item.path, &from)
            })?;
        } else {
            self.check_restored_folder(&name, &m.files)?;
            move_folder(self, &from, &dest, m.root_key)?;
            if let Err(e) = m.verify_tree(self, &format!("{name}/"), &dest) {
                if move_folder(self, &dest, &from, m.root_key).is_err() {
                    return Err(format!("Проверьте папку «{name}» и корзину · {e}"));
                }
                return Err(format!(
                    "Содержимое изменилось. Папка возвращена в корзину · {e}"
                ));
            }
            drop(source);
            let verify = |f: &fs::File| -> Result<()> {
                item.verify_source(f)?;
                if identity(&dest)? != m.root_key || !access::matches_bytes(f, &payload)? {
                    return Err("Папка или запись изменились".into());
                }
                Ok(())
            };
            #[cfg(windows)]
            {
                removed = access::remove_verified(&item.source, verify).is_ok();
            }
            #[cfg(not(windows))]
            {
                removed = (|| -> Result<()> {
                    let parent = item.source.parent().ok_or("Нет папки записи")?;
                    let tmp = tempfile::Builder::new()
                        .prefix("folder-")
                        .rand_bytes(16)
                        .suffix(".json")
                        .tempfile_in(parent)
                        .map_err(err)?;
                    let stage = tmp.path().to_owned();
                    tmp.close().map_err(err)?;
                    access::staged_remove(&item.source, &stage, None, verify)
                })()
                .is_ok();
            }
            // Never recurse into an archive slot, even if a foreign file appeared.
            if let Some(slot) = from.parent() {
                let _ = fs::remove_dir(slot);
            }
        }
        self.refresh_move()
            .map_err(|e| format!("Папка восстановлена · {name}. Обновите список · {e}"))?;
        Ok(((format!("{name}/"), None), removed))
    }
}
