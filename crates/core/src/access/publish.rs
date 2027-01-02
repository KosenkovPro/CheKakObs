//! Windows publication with a recoverable displaced file, even when history is disabled.
use super::*;
use crate::{NOTE, NoteLock, storage_error};
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut name = path.as_os_str().encode_wide().collect::<Vec<_>>();
    if !path.is_absolute() || name.len() >= 32767 || name.contains(&0) {
        return Err("Недопустимый путь для сохранения".into());
    }
    name.push(0);
    Ok(name)
}

// Never remove a nonempty stage on error or unwind. The backup has the
// exact original file name so that a user can identify it after a crash.
struct Stage(std::path::PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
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
    let stage = Stage(
        tempfile::Builder::new()
            .prefix(".ck-replace-")
            .rand_bytes(16)
            .tempdir_in(dir)
            .map_err(|e| storage_error(NOTE, e))?
            .keep(),
    );
    let _pinned = pin_directory(&stage.0, false)?;
    let backup = stage.0.join(leaf);
    // Keep a disarmed replacement discoverable even if the application stops
    // inside ReplaceFileW. Never pass an arbitrary scratch path as the source.
    let prepared = stage.0.join(".prepared");
    let dst = wide(path)?;
    let src = wide(&prepared)?;
    let bak = wide(&backup)?;
    let next = NoteLock::acquire(tmp.path())?;
    next.verify_file(tmp.as_file())?;
    // Deny writes until the OS has selected the displaced object. Sharing
    // DELETE is necessary for ReplaceFileW; verify both identities afterwards.
    let input = guarded_input(path, true)?;
    original.verify_file(&input)?;
    if !check_old(&input)? {
        return Err("Конфликт · файл изменился перед сохранением".into());
    }
    compatible(&input, tmp.as_file())?;
    if backup.try_exists().map_err(err)? || path.canonicalize().map_err(err)? != path {
        return Err("Изменился путь сохранения".into());
    }
    original.verify(path)?;
    next.verify(tmp.path())?;
    // Windows requires exclusive access to the replacement. Disarm deletion
    // by path before closing it. A failure may already have moved the original.
    let (file, scratch) = tmp.keep().map_err(|e| storage_error(NOTE, e.error))?;
    drop(file);
    let stage_input = || -> Result<()> {
        let handle = draft_handle(&scratch)?;
        next.verify_file(&handle)?;
        compatible(&input, &handle)?;
        if !check_new(&handle)? {
            return Err("Подготовленная версия изменилась".into());
        }
        rename_verified(&handle, &prepared)
    };
    stage_input().map_err(|e| format!("{e}. Проверьте временный файл · {}", scratch.display()))?;
    // The displaced file is still protected from writes, but it can have
    // moved during a long media checksum. Recheck both names before replacing.
    let revalidate = || -> Result<()> {
        original.verify(path)?;
        next.verify(&prepared)?;
        if backup.try_exists().map_err(err)? {
            return Err("Имя резервной копии занято".into());
        }
        Ok(())
    };
    revalidate().map_err(|e| {
        format!(
            "Конфликт · {e}. Подготовленный файл · {}",
            prepared.display()
        )
    })?;
    // SAFETY: all three buffers are NUL-terminated absolute paths kept alive
    // through this synchronous call. No ACL or stream merge errors are ignored.
    let ok = unsafe {
        ReplaceFileW(
            dst.as_ptr(),
            src.as_ptr(),
            bak.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    let error = if ok == 0 {
        Some(std::io::Error::last_os_error())
    } else {
        None
    };
    drop(input);
    if let Some(error) = error {
        let reason = storage_error(NOTE, error);
        if backup.try_exists().unwrap_or(true) {
            // A partial OS operation can leave the public name missing. Never
            // replace a new occupant, even during rollback.
            if !path.try_exists().unwrap_or(true)
                && let Ok(saved) = draft_handle(&backup)
                && original.verify_file(&saved).is_ok()
                && matches!(check_old(&saved), Ok(true))
                && rename_verified(&saved, path).is_ok()
            {
                return Err(format!(
                    "{reason}. Исходник возвращён. Подготовленный файл · {}",
                    prepared.display()
                ));
            }
            return Err(format!(
                "Конфликт · {reason}. Проверьте обе версии · {} · {}",
                backup.display(),
                prepared.display()
            ));
        }
        // Only discard the unchanged scratch file when the original is intact.
        if let Ok(current) = final_input(path)
            && original.verify_file(&current).is_ok()
            && matches!(check_old(&current), Ok(true))
            && remove_verified(&prepared, |f| {
                next.verify_file(f)?;
                if check_new(f)? {
                    Ok(())
                } else {
                    Err("Изменился временный файл".into())
                }
            })
            .is_ok()
        {
            return Err(reason);
        }
        return Err(format!(
            "{reason}. Проверьте подготовленный файл · {}",
            prepared.display()
        ));
    }
    let confirm = || -> Result<()> {
        let published = final_input(path)?;
        next.verify_file(&published)?;
        if !check_new(&published)? {
            return Err("Записанные данные изменились".into());
        }
        remove_verified(&backup, |saved| {
            original.verify_file(saved)?;
            compare_security(saved, &published, true)?;
            if !check_old(saved)? {
                return Err("Внешняя версия отличается".into());
            }
            Ok(())
        })
    };
    confirm().map_err(|e| {
        format!(
            "Конфликт · {e}. Проверьте файл и резервную копию · {}",
            backup.display()
        )
    })?;
    Ok(next)
}
