//! Preserve the displaced object until both sides of a save are verified.
use super::*;
use crate::{NOTE, NoteLock, storage_error};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::os::unix::fs::PermissionsExt;

struct Stage(std::path::PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        // Never recursively clean up a potentially irreplaceable version.
        let _ = fs::remove_dir(&self.0);
    }
}

pub(crate) fn replace(
    path: &Path,
    tmp: tempfile::NamedTempFile,
    original: &NoteLock,
    check_old: impl Fn(&fs::File) -> Result<bool>,
    check_new: impl Fn(&fs::File) -> Result<bool>,
) -> Result<NoteLock> {
    let dir = path.parent().ok_or("Недоступна папка назначения")?;
    let leaf = path.file_name().ok_or("Нет имени файла")?;
    let next = NoteLock::acquire(tmp.path())?;
    next.verify_file(tmp.as_file())?;
    let stage = Stage(
        tempfile::Builder::new()
            .prefix(".ck-exchange-")
            .rand_bytes(16)
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(dir)
            .map_err(|e| storage_error(NOTE, e))?
            .keep(),
    );
    let backup = stage.0.join(leaf);
    let input = final_input(path)?;
    original.verify_file(&input)?;
    if !check_old(&input)? {
        return Err("Конфликт · файл изменился перед сохранением".into());
    }
    compatible_mode(&input, tmp.as_file())?;
    unique_input(tmp.path(), tmp.as_file())?;
    // Disarm NamedTempFile before exchanging names. From this point on the
    // staged name can refer to an external writer's only surviving version.
    let prepared = tmp
        .persist_noclobber(&backup)
        .map_err(|e| storage_error(NOTE, e.error))?;
    let publish = || -> Result<()> {
        unique_input(&backup, &prepared)?;
        next.verify_file(&prepared)?;
        unique_input(path, &input)?;
        renameat_with(CWD, backup.as_path(), CWD, path, RenameFlags::EXCHANGE)
            .map_err(|e| storage_error(NOTE, e.into()))?;
        let saved = pinned_copy(&backup)?;
        let published = final_input(path)?;
        original.verify_file(&saved)?;
        next.verify_file(&published)?;
        let before = change_stamp(&saved)?;
        let after = change_stamp(&published)?;
        if !check_new(&published)? || !check_old(&saved)? {
            return Err("Одна из версий изменилась во время сохранения".into());
        }
        compatible_mode(&saved, &published)?;
        unique_input(path, &published)?;
        unique_input(&backup, &saved)?;
        if after != change_stamp(&published)? || before != change_stamp(&saved)? {
            return Err("Файлы изменились во время сверки".into());
        }
        fs::remove_file(&backup).map_err(err)
    };
    publish().map_err(|reason| {
        format!(
            "Конфликт · {reason}. Проверьте обе версии файла · {} · {}",
            path.display(),
            backup.display()
        )
    })?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Write};

    #[test]
    fn late_external_edit_survives_exchange_without_history() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap();
        let path = dir.join("A.md");
        fs::write(&path, "original").unwrap();
        let lock = NoteLock::acquire(&path).unwrap();
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).unwrap();
        tmp.write_all(b"local").unwrap();
        tmp.as_file()
            .set_permissions(path.metadata().unwrap().permissions())
            .unwrap();
        let first = Cell::new(true);
        let result = replace(
            &path,
            tmp,
            &lock,
            |f| {
                let same = matches_bytes(f, b"original")?;
                if first.replace(false) {
                    fs::write(&path, "external").unwrap();
                }
                Ok(same)
            },
            |f| matches_bytes(f, b"local"),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"local");
        let stage = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with(".ck-exchange-"))
            .unwrap();
        assert_eq!(fs::read(stage.path().join("A.md")).unwrap(), b"external");
    }
}
