//! Opaque binary transfers. Never interpret attachments as Markdown or
//! propagate their absence as deletion. Structured Canvas/Bases are excluded.
use super::*;
use std::io::{self, Read};
use tempfile::NamedTempFile;

pub fn supported(path: &str) -> bool {
    category(path).is_some()
}

pub(super) fn category(path: &str) -> Option<MediaKind> {
    Some(
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "svg" | "avif" | "bmp" => MediaKind::Image,
            "pdf" => MediaKind::Pdf,
            "mp3" | "ogg" | "wav" | "m4a" | "flac" => MediaKind::Audio,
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
    let file = fs::File::open(path).map_err(err)?;
    let before = file.metadata().map_err(err)?;
    let mut hasher = blake3::Hasher::new();
    hasher
        .update_reader((&file).take(before.len().saturating_add(1)))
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

fn backup(v: &Vault, path: &str, file: &Path, expected: &Stamp) -> Result<()> {
    let dir = v.recovery_dir("pair-attachments", file)?;
    let _guard = Vault::writer(&dir)?;
    if dir != v.recovery_dir("pair-attachments", file)? {
        return Err("Папка истории изменилась".into());
    }
    let target = dir.join(format!("{}.bin", expected.digest));
    if !target.try_exists().map_err(err)? {
        stage(file, expected, &dir)?
            .persist_noclobber(&target)
            .map_err(|e| err(e.error))?;
    }
    if inspect_file(&target)? != *expected {
        return Err(format!("Повреждена предыдущая версия · {path}"));
    }
    v.index_history_path(path)?;
    Ok(())
}

fn install(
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
        let original = access::writable(&target)?;
        access::compatible(&original, tmp.as_file())?;
        let permissions = original.metadata().map_err(err)?.permissions();
        drop(original);
        verify(v, path, Some(prior))?;
        backup(v, path, &target, prior)?;
        tmp.as_file().set_permissions(permissions).map_err(err)?;
        sync_file(tmp.as_file())?;
        verify(v, path, Some(prior))?;
        access::compatible(&access::writable(&target)?, tmp.as_file())?;
        lock.verify(&target)?;
        tmp.persist(&target).map_err(|e| err(e.error))?;
    } else {
        if v.entry_destination(path)? != target {
            return Err("Папка назначения изменилась".into());
        }
        tmp.persist_noclobber(&target).map_err(|e| err(e.error))?;
        v.assets.insert(path.to_owned());
    }
    Ok(())
}

pub(super) fn apply(trees: &mut [Vault; 2], row: &Row, from: usize) -> Result<()> {
    let to = 1 - from;
    let path = &row.path;
    let incoming = row.copies[from]
        .as_ref()
        .ok_or("Удаление вложения не поддерживается")?;
    let old = row.copies[to].as_ref();
    let source = trees[from].canonical_file(path)?;
    let claim = NoteLock::acquire(&source)?;
    verify(&trees[from], path, Some(incoming))?;
    verify(&trees[to], path, old)?;
    if let Some(name) = row.kept() {
        let other = trees[to].canonical_file(path)?;
        let prior = old.ok_or("Нет второй версии")?;
        for v in trees.iter_mut() {
            install(v, name, &other, prior, None)?;
            verify(v, name, Some(prior))?;
        }
    }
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
    fn checked(&self, v: &Vault) -> Result<Stamp> {
        let dir = v.recovery_dir("pair-attachments", &v.root.join(&self.path))?;
        if self.file.parent() != Some(&dir) {
            return Err("Другое хранилище".into());
        }
        let entry = inspect_file(&self.file)?;
        if entry.digest != self.digest || entry.length as u64 != self.size {
            return Err("Версия вложения изменилась".into());
        }
        Ok(entry)
    }
    pub fn preview(&self, v: &Vault) -> Result<(String, String)> {
        let stamp = self.checked(v)?;
        Ok((
            stamp.digest.clone(),
            format!("Вложение · {} Б\nBLAKE3\n{}", stamp.length, stamp.digest),
        ))
    }
    pub fn restore(&self, v: &mut Vault, dest: &str) -> Result<String> {
        let incoming = self.checked(v)?;
        let (stem, ext) = dest.rsplit_once('.').ok_or("Нет расширения")?;
        for i in 1..=10000 {
            let path = format!("{stem} — копия {i}.{ext}");
            if v.entry_destination(&path)?.try_exists().map_err(err)? {
                continue;
            }
            install(v, &path, &self.file, &incoming, None)?;
            verify(v, &path, Some(&incoming))?;
            return Ok(path);
        }
        Err("Нет свободного имени для вложения".into())
    }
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
