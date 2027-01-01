//! Opaque binary transfers. Removal requires an explicit choice on a known
//! path and a verified recovery copy. Structured Canvas/Bases are excluded.
use super::*;
use std::io::{self, Read};
use tempfile::NamedTempFile;
mod explorer;
pub use explorer::AttachmentPlan;

pub fn supported(path: &str) -> bool {
    category(path).is_some()
}

pub(super) fn category(path: &str) -> Option<MediaKind> {
    Some(
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "svg" | "avif" | "bmp" => MediaKind::Image,
            "pdf" => MediaKind::Pdf,
            "mp3" | "ogg" | "opus" | "wav" | "m4a" | "flac" => MediaKind::Audio,
            "mp4" | "webm" | "3gp" | "ogv" | "mov" | "mkv" => MediaKind::Video,
            _ => return None,
        },
    )
}

fn inspect_file(path: &Path) -> Result<Stamp> {
    if !path.symlink_metadata().map_err(err)?.is_file() || path.canonicalize().map_err(err)? != path
    {
        return Err("Недоступное вложение".into());
    }
    inspect_handle(&fs::File::open(path).map_err(err)?)
}

fn inspect_handle(file: &fs::File) -> Result<Stamp> {
    let before = file.metadata().map_err(err)?;
    let mut hasher = blake3::Hasher::new();
    hasher
        .update_reader(file.take(before.len().saturating_add(1)))
        .map_err(err)?;
    let after = file.metadata().map_err(err)?;
    if before.len() != hasher.count()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err("Вложение изменилось при чтении".into());
    }
    let digest = hasher.finalize().to_hex().to_string();
    Ok(Stamp {
        rev: digest.clone(),
        digest,
        length: usize::try_from(before.len()).map_err(err)?,
    })
}

// Markdown revisions include the path. Compare the raw bytes across names.
pub(super) fn hold_copy(v: &Vault, path: &str, digest: &str, length: usize) -> Result<fs::File> {
    if supported(path) {
        v.validate_note_path(&format!("{path}/check.md"))?;
    } else {
        v.validate_note_path(path)?;
    }
    let file = access::pinned_copy(&v.canonical_file(path)?)?;
    if file.metadata().map_err(err)?.len() != length as u64
        || inspect_handle(&file)?.digest != digest
        || has_draft(v, path)?
    {
        return Err(format!("Проверьте новую копию · {path}"));
    }
    Ok(file)
}

pub(super) fn stamp(v: &Vault, path: &str) -> Result<Option<Stamp>> {
    v.validate_note_path(&format!("{path}/check.md"))?;
    if !supported(path) {
        return Err("Недоступный формат вложения".into());
    }
    if !v.assets.contains(path) {
        ensure_missing(v, path)?;
        return Ok(None);
    }
    inspect_file(&v.canonical_file(path)?).map(Some)
}
fn verify(v: &Vault, path: &str, expected: Option<&Stamp>) -> Result<()> {
    if stamp(v, path)?.as_ref() != expected {
        return Err(format!("Вложение изменилось после просмотра · {path}"));
    }
    Ok(())
}
fn stage(source: &Path, expected: &Stamp, dir: &Path) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir).map_err(err)?;
    let mut input = fs::File::open(source)
        .map_err(err)?
        .take((expected.length as u64).saturating_add(1));
    if io::copy(&mut input, file.as_file_mut()).map_err(err)? != expected.length as u64 {
        return Err("Размер вложения изменился".into());
    }
    sync_file(file.as_file())?;
    if &inspect_file(file.path())? != expected {
        return Err("Копия вложения отличается от оригинала".into());
    }
    Ok(file)
}

fn backup(v: &Vault, path: &str, file: &Path, expected: &Stamp) -> Result<(PathBuf, fs::File)> {
    save_version(v, path, file, expected, |dir| stage(file, expected, dir))
}

pub(super) fn archive_remote(
    v: &Vault,
    path: &str,
    bytes: &[u8],
    digest: &str,
) -> Result<fs::File> {
    v.validate_note_path(&format!("{path}/check.md"))?;
    let expected = Stamp {
        digest: digest.to_owned(),
        rev: digest.to_owned(),
        length: bytes.len(),
    };
    let (_, archive) = save_version(v, path, &v.root.join(path), &expected, |dir| {
        let mut tmp = NamedTempFile::new_in(dir).map_err(err)?;
        write_bytes(&mut tmp, bytes)?;
        sync_file(tmp.as_file())?;
        if inspect_file(tmp.path())? != expected {
            return Err("Копия вложения отличается от оригинала".into());
        }
        Ok(tmp)
    })?;
    check_index(v, path)?;
    Ok(archive)
}

fn save_version(
    v: &Vault,
    path: &str,
    file: &Path,
    expected: &Stamp,
    prepare: impl FnOnce(&Path) -> Result<NamedTempFile>,
) -> Result<(PathBuf, fs::File)> {
    let dir = v.recovery_dir("pair-attachments", file)?;
    let _guard = Vault::writer(&dir)?;
    if dir != v.recovery_dir("pair-attachments", file)? {
        return Err("Папка истории изменилась".into());
    }
    let target = dir.join(format!("{}.bin", expected.digest));
    if !target.try_exists().map_err(err)? {
        prepare(&dir)?
            .persist_noclobber(&target)
            .map_err(|e| err(e.error))?;
    }
    let archive = access::pinned_copy(&target)?;
    if inspect_handle(&archive)? != *expected {
        return Err(format!("Повреждена предыдущая версия · {path}"));
    }
    v.index_history_path(path)?;
    Ok((target, archive))
}

fn archive_removal(trees: &mut [Vault; 2], row: &Row, from: usize, scope: &Scope) -> Result<()> {
    let path = &row.path;
    let to = 1 - from;
    if !row.known
        || !row.manual()
        || !row.deleting()
        || row.kept().is_some()
        || row.source() != Some(from)
        || row.copies[from].is_some()
    {
        return Err("Удаление вложения требует явного выбора".into());
    }
    let old = row.copies[to].as_ref().ok_or("Нет вложения")?;
    verify(&trees[from], path, None)?;
    retire(
        &trees[to],
        path,
        old,
        || {
            let copies = Pair::hold_move_destination(row, trees)?;
            verify(&trees[from], path, None)?;
            Ok(copies)
        },
        || row.confirm_removal(&trees[to], &trees[from], scope),
    )?;
    trees[to].assets.remove(path);
    verify(&trees[from], path, None)
}

fn check_index(v: &Vault, path: &str) -> Result<fs::File> {
    let index = v
        .recovery_dir("history-paths", &v.root)?
        .join(format!("{}.path", hash(path.as_bytes())));
    let (bytes, guard) = access::read_pinned(&index, path.len() as u64)?;
    if bytes != path.as_bytes() {
        return Err("Проверьте указатель на резервную копию вложения".into());
    }
    Ok(guard)
}

pub(super) fn retire<T>(
    v: &Vault,
    path: &str,
    old: &Stamp,
    before_move: impl FnOnce() -> Result<T>,
    peer_missing: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let file = v.canonical_file(path)?;
    let lock = NoteLock::acquire(&file)?;
    let prepared = PreparedRemoval::archive(v, path, old, lock)?;
    prepared.verify(v, path, old)?;
    let _copies = before_move()?;
    prepared.finish(v, path, old, peer_missing)
}

// Batch operations retain both the binary archive and its recovery index
// across the entire preparation phase, just like a single-file removal.
pub(crate) struct PreparedRemoval {
    lock: NoteLock,
    saved: PathBuf,
    _archive: fs::File,
    _index: fs::File,
}

impl PreparedRemoval {
    fn archive(v: &Vault, path: &str, old: &Stamp, lock: NoteLock) -> Result<Self> {
        let file = v.canonical_file(path)?;
        lock.verify(&file)?;
        access::preflight(&file, &file)?;
        verify(v, path, Some(old))?;
        let (saved, archive) = backup(v, path, &file, old)?;
        let index = check_index(v, path)?;
        Ok(Self {
            lock,
            saved,
            _archive: archive,
            _index: index,
        })
    }

    fn verify(&self, v: &Vault, path: &str, old: &Stamp) -> Result<()> {
        self.lock.verify(&v.canonical_file(path)?)?;
        verify(v, path, Some(old))
    }

    fn finish(
        self,
        v: &Vault,
        path: &str,
        old: &Stamp,
        peer_missing: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let file = v.canonical_file(path)?;
        self.lock.verify(&file)?;
        let stage = tempfile::Builder::new()
            .prefix(".ck-trash-")
            .rand_bytes(16)
            .tempdir_in(file.parent().ok_or("Нет папки вложения")?)
            .map_err(err)?
            .keep();
        let moved = stage.join(file.file_name().ok_or("Нет имени вложения")?);
        let result = access::staged_remove(&file, &moved, Some(&self.lock), |input| {
            if self.lock.verify_file(input).is_err()
                || inspect_handle(input).as_ref().ok() != Some(old)
                || inspect_file(&self.saved).as_ref().ok() != Some(old)
                || check_index(v, path).is_err()
                || peer_missing().is_err()
                || ensure_missing(v, path).is_err()
            {
                return Err(format!("Удаление отменено · проверьте версии {path}"));
            }
            Ok(())
        });
        let _ = fs::remove_dir(&stage);
        result
    }
}

pub(super) fn install(
    v: &mut Vault,
    path: &str,
    source: &Path,
    incoming: &Stamp,
    old: Option<&Stamp>,
) -> Result<()> {
    verify(v, path, old)?;
    for (n, _) in path.match_indices('/') {
        if !v.folders.contains(&path[..=n]) {
            v.create_folder(&path[..n])?
        }
    }
    let target = v.entry_destination(path)?;
    let dir = target.parent().ok_or("Нет папки назначения")?;
    let tmp = stage(source, incoming, dir)?;
    if let Some(prior) = old {
        let lock = NoteLock::acquire(&target)?;
        let original = access::final_input(&target)?;
        access::compatible(&original, tmp.as_file())?;
        let permissions = original.metadata().map_err(err)?.permissions();
        drop(original);
        verify(v, path, Some(prior))?;
        let _archive = backup(v, path, &target, prior)?;
        tmp.as_file().set_permissions(permissions).map_err(err)?;
        sync_file(tmp.as_file())?;
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        access::replace(
            &target,
            tmp,
            &lock,
            |f| inspect_handle(f).map(|s| &s == prior),
            |f| inspect_handle(f).map(|s| &s == incoming),
        )?;
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        {
            let input = access::final_input(&target)?;
            verify(v, path, Some(prior))?;
            access::compatible_mode(&input, tmp.as_file())?;
            lock.verify(&target)?;
            drop(input);
            tmp.persist(&target).map_err(|e| err(e.error))?;
        }
    } else {
        if v.entry_destination(path)? != target {
            return Err("Папка назначения изменилась".into());
        }
        tmp.persist_noclobber(&target).map_err(|e| err(e.error))?;
        v.assets.insert(path.to_owned());
    }
    Ok(())
}

pub(super) fn apply(trees: &mut [Vault; 2], row: &Row, from: usize, scope: &Scope) -> Result<()> {
    let to = 1 - from;
    let path = &row.path;
    let Some(incoming) = row.copies[from].as_ref() else {
        return archive_removal(trees, row, from, scope);
    };
    let old = row.copies[to].as_ref();
    let source = trees[from].canonical_file(path)?;
    let claim = NoteLock::acquire(&source)?;
    verify(&trees[from], path, Some(incoming))?;
    verify(&trees[to], path, old)?;
    let _kept = if let Some(name) = row.kept() {
        let other = trees[to].canonical_file(path)?;
        let prior = old.ok_or("Нет второй версии")?;
        for v in trees.iter_mut() {
            install(v, name, &other, prior, None)?;
        }
        Some(Pair::hold_copies(trees, name, prior)?)
    } else {
        None
    };
    claim.verify(&source)?;
    install(&mut trees[to], path, &source, incoming, old)?;
    claim.verify(&source)?;
    verify(&trees[from], path, Some(incoming))
}

#[derive(Clone)]
pub(crate) struct Saved {
    pub path: String,
    pub modified: std::time::SystemTime,
    file: PathBuf,
    digest: String,
    size: u64,
}
impl Saved {
    fn checked(&self, v: &Vault) -> Result<(Stamp, fs::File)> {
        let dir = v.recovery_dir("pair-attachments", &v.root.join(&self.path))?;
        if self.file.parent() != Some(&dir) {
            return Err("Другое хранилище".into());
        }
        let guard = access::pinned_copy(&self.file)?;
        let entry = inspect_handle(&guard)?;
        if entry.digest != self.digest || entry.length as u64 != self.size {
            return Err("Версия вложения изменилась".into());
        }
        Ok((entry, guard))
    }
    pub fn preview(&self, v: &Vault) -> Result<(String, String)> {
        let (stamp, _) = self.checked(v)?;
        Ok((
            stamp.digest.clone(),
            format!("Вложение · {} Б\nBLAKE3\n{}", stamp.length, stamp.digest),
        ))
    }
    pub(crate) fn original_available(&self, v: &Vault) -> bool {
        v.entry_destination(&self.path).is_ok() && ensure_missing(v, &self.path).is_ok()
    }
    pub(crate) fn restore_original(&self, v: &mut Vault) -> Result<String> {
        if !self.original_available(v) {
            return Err("Исходный путь занят или недоступен".into());
        }
        self.restore_as(v, &self.path)
    }

    pub(crate) fn validate_copy(&self, v: &Vault, path: &str) -> Result<()> {
        v.validate_entry_path(path)?;
        if path.len() > 4096
            || !path.split('/').all(crate::new_vault::windows_name)
            || !supported(path)
            || !path
                .rsplit_once('.')
                .zip(self.path.rsplit_once('.'))
                .is_some_and(|((_, a), (_, b))| a.eq_ignore_ascii_case(b))
        {
            return Err("Укажите допустимое имя с исходным расширением вложения".into());
        }
        if v.assets.contains(path) {
            return Err("Имя вложения уже занято".into());
        }
        Ok(())
    }

    pub(crate) fn restore_as(&self, v: &mut Vault, path: &str) -> Result<String> {
        self.validate_copy(v, path)?;
        let (incoming, _archive) = self.checked(v)?;
        self.publish(v, path, &incoming)
    }

    // Recovery may use an existing directory outside the cached folder list.
    // Never let sync's implicit folder creation change a reviewed destination.
    fn publish(&self, v: &mut Vault, path: &str, incoming: &Stamp) -> Result<String> {
        self.validate_copy(v, path)?;
        publish_new(v, path, &self.file, incoming, |_| Ok(()))
    }
    pub fn restore(&self, v: &mut Vault, dest: &str) -> Result<String> {
        let (incoming, _archive) = self.checked(v)?;
        let (stem, ext) = dest.rsplit_once('.').ok_or("Нет расширения")?;
        for i in 1..=10000 {
            let path = format!("{stem} — копия {i}.{ext}");
            if v.entry_destination(&path)?.try_exists().map_err(err)? {
                continue;
            }
            return self.publish(v, &path, &incoming);
        }
        Err("Нет свободного имени для вложения".into())
    }
}

// Both recovery and Explorer copies publish into existing pinned directories.
// Check for conflicts after staging the potentially large attachment.
fn publish_new(
    v: &mut Vault,
    path: &str,
    source: &Path,
    incoming: &Stamp,
    check: impl FnOnce(&Vault) -> Result<()>,
) -> Result<String> {
    #[cfg(windows)]
    let _parents = access::pin_parents(&v.root, &v.root.join(path))?;
    #[cfg(not(windows))]
    for (i, _) in path.match_indices('/') {
        let folder = v.root.join(&path[..i]);
        if !access::plain_directory(&folder)? {
            return Err("Папка назначения недоступна".into());
        }
    }
    let target = v.entry_destination(path)?;
    ensure_missing(v, path)?;
    let tmp = stage(
        source,
        incoming,
        target.parent().ok_or("Нет папки назначения")?,
    )?;
    if v.entry_destination(path)? != target {
        return Err("Папка назначения изменилась".into());
    }
    ensure_missing(v, path)?;
    check(v)?;
    tmp.persist_noclobber(&target).map_err(|e| err(e.error))?;
    v.assets.insert(path.to_owned());
    v.index_folders(path);
    verify(v, path, Some(incoming))?;
    Ok(path.to_owned())
}

pub(crate) fn saved_versions(
    v: &Vault,
    path: &str,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<Saved>> {
    v.validate_note_path(&format!("{path}/check.md"))?;
    let dir = v.recovery_dir("pair-attachments", &v.root.join(path))?;
    let mut list = Vec::new();
    if !dir.try_exists().map_err(err)? {
        return Ok(list);
    }
    for entry in fs::read_dir(dir).map_err(err)? {
        if cancelled() {
            return Err("Поиск отменён".into());
        }
        let entry = entry.map_err(err)?;
        let file = entry.path();
        let Some(digest) = file
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|name| name.strip_suffix(".bin"))
        else {
            continue;
        };
        if digest.len() != 64
            || !digest.bytes().all(|b| b.is_ascii_hexdigit())
            || !entry.file_type().map_err(err)?.is_file()
        {
            continue;
        }
        let meta = entry.metadata().map_err(err)?;
        list.push(Saved {
            path: path.to_owned(),
            digest: digest.into(),
            file,
            size: meta.len(),
            modified: meta.modified().map_err(err)?,
        });
    }
    list.sort_by_key(|s| std::cmp::Reverse(s.modified));
    Ok(list)
}
