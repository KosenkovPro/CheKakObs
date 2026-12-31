//! A writable directory does not imply a writable note. Check the original
//! without truncating it, and reject replacements with different access rules.
use super::{Result, err};
use std::{fs, path::Path};
#[cfg(windows)]
mod publish;
pub(crate) mod stage;
#[cfg(windows)]
pub(super) use publish::replace;

#[cfg(windows)]
fn single_file(file: &fs::File) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Недоступный тип файла. Изменение отменено".into());
    }
    if !crate::reader::unique(file) {
        return Err(
            "Не подтверждена единственная жёсткая ссылка на файл. Изменение отменено".into(),
        );
    }
    Ok(())
}

// Keep a staging directory fixed while its children are changing. Opening
// the reparse point itself prevents a junction from redirecting the handle.
#[cfg(windows)]
pub(super) fn pin_directory(path: &Path, rename: bool) -> Result<fs::File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let handle = fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES | if rename { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(err)?;
    let metadata = handle.metadata().map_err(err)?;
    if !metadata.is_dir()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || path.canonicalize().map_err(err)? != path
    {
        return Err("Временная папка изменилась".into());
    }
    Ok(handle)
}

/// Keep every directory from the vault root to the destination parent
/// open while staging and publishing siblings, including clip attachments.
#[cfg(windows)]
pub(super) fn pin_parents(root: &Path, dest: &Path) -> Result<Vec<fs::File>> {
    let relative = dest
        .parent()
        .and_then(|p| p.strip_prefix(root).ok())
        .ok_or("Путь назначения вне хранилища")?;
    let mut guards = vec![pin_directory(root, false)?];
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err("Недопустимый путь назначения".into());
        };
        current.push(name);
        guards.push(pin_directory(&current, false)?);
    }
    Ok(guards)
}

/// Only a missing component returns false. Refuse existing
/// redirections even if their final canonical spelling happens to match.
pub(crate) fn plain_directory(path: &Path) -> Result<bool> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(err(e)),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err("Папка заметок содержит точку повторного анализа".into());
        }
    }
    if !meta.is_dir() || meta.is_symlink() || path.canonicalize().map_err(err)? != path {
        return Err("Недоступная папка заметки".into());
    }
    Ok(true)
}

/// Never adopt an in-progress truncate/write as an external editor revision.
/// Unlike recovery copies, ordinary notes may be read-only or carry an ADS.
pub(super) fn external_input(path: &Path) -> Result<fs::File> {
    #[cfg(not(windows))]
    return fs::File::open(path).map_err(err);
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        let file = fs::File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .map_err(|e| format!("Файл занят или недоступен для сравнения · {e}"))?;
        let meta = file.metadata().map_err(err)?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || path.canonicalize().map_err(err)? != path
        {
            return Err("Путь к файлу изменился".into());
        }
        Ok(file)
    }
}

pub(super) fn external_bytes(path: &Path) -> Result<Vec<u8>> {
    #[cfg(not(windows))]
    return fs::read(path).map_err(err);
    #[cfg(windows)]
    {
        use std::io::Read;
        let mut file = external_input(path)?;
        let meta = file.metadata().map_err(err)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(usize::try_from(meta.len()).map_err(err)?)
            .map_err(err)?;
        file.read_to_end(&mut bytes).map_err(err)?;
        if bytes.len() as u64 != meta.len() {
            return Err("Размер файла изменился во время чтения".into());
        }
        Ok(bytes)
    }
}

// Keep the verified recovery copy open through removal of the other version.
// Windows denies writers and renames, including other CheKakObs sessions.
// Do not require write permission merely to verify a read-only archive.
pub(super) fn pinned_copy(path: &Path) -> Result<fs::File> {
    let file = pin_reference(path)?;
    #[cfg(windows)]
    {
        single_file(&file)?;
        check_streams(&file)?;
    }
    Ok(file)
}

// A Canvas reference does not move or rewrite its target. Keep the same
// sharing policy without applying the stream restrictions for replacements.
pub(super) fn pin_reference(path: &Path) -> Result<fs::File> {
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path).map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err("Путь к файлу перенаправлен".into());
        }
    }
    if !meta.is_file() || path.canonicalize().map_err(err)? != path {
        return Err("Путь к копии изменился".into());
    }
    Ok(file)
}

// Read exactly the object inspected above. In particular, never reopen a
// profile path after checking its metadata and follow a substituted link.
pub(super) fn read_copy_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    read_pinned(path, limit).map(|(bytes, _)| bytes)
}

/// Keep the very handle used for verification alive while publishing a copy.
pub(super) fn read_pinned(path: &Path, limit: u64) -> Result<(Vec<u8>, fs::File)> {
    use std::io::Read;
    let file = pinned_copy(path)?;
    let len = file.metadata().map_err(err)?.len();
    if len > limit {
        return Err("Размер копии превышает допустимый".into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(usize::try_from(len).map_err(err)?)
        .map_err(err)?;
    (&file)
        .take(len.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 != len {
        return Err("Размер копии изменился".into());
    }
    Ok((bytes, file))
}

pub(super) fn writable(path: &Path) -> Result<fs::File> {
    if path.metadata().map_err(err)?.permissions().readonly() {
        return Err("Только чтение".into());
    }
    let mut options = fs::File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("Не удалось открыть заметку для записи · {e}"))?;
    #[cfg(windows)]
    {
        single_file(&file)?;
        check_streams(&file)?;
    }
    Ok(file)
}

// A cooperating NoteLock alone cannot detect another application's open writer.
// Block writes and renames during preflight and final verification. Trash
// uses its own DELETE-capable handle for the entire removal.
pub(super) fn final_input(path: &Path) -> Result<fs::File> {
    #[cfg(not(windows))]
    return writable(path);
    #[cfg(windows)]
    guarded_input(path, false)
}

#[cfg(windows)]
fn guarded_input(path: &Path, allow_rename: bool) -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    };
    let file = fs::File::options()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | if allow_rename { FILE_SHARE_DELETE } else { 0 })
        .open(path)
        .map_err(|e| format!("Файл занят или запись недоступна · {e}"))?;
    if file.metadata().map_err(err)?.permissions().readonly() {
        return Err("Только чтение".into());
    }
    single_file(&file)?;
    check_streams(&file)?;
    Ok(file)
}

pub(super) fn matches_bytes(mut input: &fs::File, expected: &[u8]) -> Result<bool> {
    use std::io::Read;
    if input.metadata().map_err(err)?.len() != expected.len() as u64 {
        return Ok(false);
    }
    let mut buffer = [0u8; 16384];
    for chunk in expected.chunks(buffer.len()) {
        let part = &mut buffer[..chunk.len()];
        input.read_exact(part).map_err(err)?;
        if part != chunk {
            return Ok(false);
        }
    }
    Ok(input.read(&mut buffer[..1]).map_err(err)? == 0)
}

// Backups and replacement files contain only the unnamed stream. Never
// silently discard named streams, including a downloaded file's Zone.Identifier.
// Inspect the handle, so a path change cannot redirect the stream query.
#[cfg(windows)]
pub(super) fn check_streams(file: &fs::File) -> Result<()> {
    use std::{io, mem, os::windows::io::AsRawHandle, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::ERROR_HANDLE_EOF,
        Storage::FileSystem::{
            FILE_STREAM_INFO, FileStreamInfo, GetFileInformationByHandleEx,
            GetVolumeInformationByHandleW,
        },
        System::SystemServices::FILE_NAMED_STREAMS,
    };

    let handle = file.as_raw_handle();
    // Only the first entry is needed. A second entry always rules out replacement.
    #[repr(align(8))]
    struct Buffer([u8; 1024]);
    let mut storage = Buffer([0; 1024]);
    // SAFETY: the live file handle and aligned, initialized output buffer remain
    // valid for the call. The API receives the buffer length in bytes.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStreamInfo,
            storage.0.as_mut_ptr().cast(),
            storage.0.len() as u32,
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_HANDLE_EOF as i32)
            && file.metadata().map_err(err)?.len() == 0
        {
            return Ok(());
        }
        // Some volumes do not implement FileStreamInfo at all. Only proceed
        // if the volume itself confirms that named streams are unsupported.
        let mut flags = 0;
        // SAFETY: all optional outputs are null with zero lengths. flags is writable.
        let queried = unsafe {
            GetVolumeInformationByHandleW(
                handle,
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &mut flags,
                null_mut(),
                0,
            )
        };
        if queried != 0 && flags & FILE_NAMED_STREAMS == 0 {
            return Ok(());
        }
        return Err(format!(
            "Не удалось проверить дополнительные потоки файла · {error}"
        ));
    }
    let bytes = &storage.0;
    let field = |at: usize| u32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap());
    let offset = mem::offset_of!(FILE_STREAM_INFO, StreamName);
    const DEFAULT: &[u8] = b":\0:\0$\0D\0A\0T\0A\0";
    if field(mem::offset_of!(FILE_STREAM_INFO, NextEntryOffset)) != 0
        || field(mem::offset_of!(FILE_STREAM_INFO, StreamNameLength)) as usize != DEFAULT.len()
        || &bytes[offset..offset + DEFAULT.len()] != DEFAULT
    {
        return Err("Файл содержит дополнительные потоки NTFS. Замена или удаление приведёт к потере данных".into());
    }
    Ok(())
}

// Keep the verified object protected against other opens for writing or
// removal until the caller has finished the disposition or rename.
#[cfg(windows)]
pub(super) fn draft_handle(path: &Path) -> Result<fs::File> {
    removal_handle(path, false)
}

#[cfg(windows)]
fn removal_handle(path: &Path, require_write: bool) -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE},
        Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
    };
    let file = fs::File::options()
        .read(true)
        .access_mode(GENERIC_READ | DELETE | if require_write { GENERIC_WRITE } else { 0 })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(err)?;
    single_file(&file)?;
    if file.metadata().map_err(err)?.permissions().readonly()
        || path.canonicalize().map_err(err)? != path
    {
        return Err("Путь изменился или файл доступен только для чтения. Удаление отменено".into());
    }
    check_streams(&file)?;
    Ok(file)
}

// A path-based deletion after verification can unlink another editor's checkpoint.
#[cfg(windows)]
pub(super) fn remove_verified(
    path: &Path,
    verify: impl FnOnce(&fs::File) -> Result<()>,
) -> Result<()> {
    let file = draft_handle(path)?;
    verify(&file)?;
    dispose(&file)
}

#[cfg(windows)]
pub(super) fn dispose(file: &fs::File) -> Result<()> {
    single_file(file)?;
    check_streams(file)?;
    mark_for_removal(file)
}

#[cfg(windows)]
pub(super) fn dispose_empty_directory(file: &fs::File) -> Result<()> {
    if !file.metadata().map_err(err)?.is_dir() {
        return Err("Изменилась временная папка".into());
    }
    // Windows refuses FileDispositionInfo for a non-empty directory.
    mark_for_removal(file)
}

#[cfg(windows)]
fn mark_for_removal(file: &fs::File) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the live handle was opened with DELETE access. The input
    // structure and its exact size match FileDispositionInfo.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
}

// Move only the verified object. Never replace a file at the destination.
// Never replace a file another writer may have placed there during cleanup.
#[cfg(windows)]
pub(super) fn rename_verified(file: &fs::File, destination: &Path) -> Result<()> {
    use std::mem::{offset_of, size_of};
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
    };
    let parent = destination.parent().ok_or("Нет папки назначения")?;
    if !destination.is_absolute() || parent.canonicalize().map_err(err)? != parent {
        return Err("Папка назначения изменилась".into());
    }
    let name = destination.as_os_str().encode_wide().collect::<Vec<_>>();
    if name.len() > 32767 || name.contains(&0) {
        return Err("Неверное имя файла".into());
    }
    // Zeroing the union keeps ReplaceIfExists false. RootDirectory is null
    // because the name is absolute. Reserve a trailing NUL outside the length.
    let bytes = name.len() * size_of::<u16>();
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    let mut buffer = vec![0u64; size.div_ceil(size_of::<u64>())];
    let base = buffer.as_mut_ptr().cast::<u8>();
    // SAFETY: the aligned zeroed storage covers the header, UTF-16 name and
    // terminator. All pointers refer to live storage for this synchronous call.
    let ok = unsafe {
        (*base.cast::<FILE_RENAME_INFO>()).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr().cast::<u8>(),
            base.add(offset_of!(FILE_RENAME_INFO, FileName)),
            bytes,
        );
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            base.cast(),
            size as u32,
        )
    };
    if ok == 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(windows)]
fn descriptor(file: &fs::File) -> std::io::Result<Vec<u32>> {
    use std::{io, os::windows::io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::ERROR_INSUFFICIENT_BUFFER,
        Security::{
            DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity,
            OWNER_SECURITY_INFORMATION,
        },
    };
    let flags = DACL_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION;
    let mut needed = 0;
    // SAFETY: the borrowed handle is live and a zero-length probe receives no data.
    let ok = unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            flags,
            std::ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    let error = io::Error::last_os_error();
    if ok != 0 || error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || needed == 0 {
        return Err(error);
    }
    let mut data = vec![0u32; (needed as usize).div_ceil(4)];
    let capacity = needed;
    // SAFETY: the aligned buffer owns at least capacity bytes. A concurrent
    // change requiring more space fails closed instead of yielding partial data.
    if unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            flags,
            data.as_mut_ptr().cast(),
            capacity,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    data.truncate((needed as usize).div_ceil(4));
    Ok(data)
}

#[cfg(windows)]
pub(super) fn compatible(original: &fs::File, replacement: &fs::File) -> Result<()> {
    let read =
        |file| descriptor(file).map_err(|e| format!("Не удалось проверить ACL заметки · {e}"));
    single_file(original)?;
    single_file(replacement)?;
    check_streams(replacement)?;
    if read(original)? != read(replacement)? {
        return Err("Замена изменит владельца, группу или ACL заметки. Исходник сохранён".into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn compatible(_: &fs::File, _: &fs::File) -> Result<()> {
    Ok(())
}

// Check every destination before the rename journal supersedes the last undo.
pub(super) fn preflight(source: &Path, destination: &Path) -> Result<()> {
    let original = final_input(source)?;
    let parent = destination.parent().ok_or("Недоступна папка назначения")?;
    let probe = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    compatible(&original, probe.as_file())
}

// Source and stage are on the same volume. A failed check must never
// overwrite a new file at the original name. Keep the stage on failed rollback.
pub(super) fn staged_remove(
    source: &Path,
    moved: &Path,
    claim: Option<&super::NoteLock>,
    verify: impl FnOnce(&fs::File) -> Result<()>,
) -> Result<()> {
    #[cfg(windows)]
    let _stage = pin_directory(moved.parent().ok_or("Нет временной папки")?, false)?;
    #[cfg(windows)]
    let input = removal_handle(source, claim.is_some())?;
    #[cfg(not(windows))]
    let _guard = claim.map(|_| final_input(source)).transpose()?;
    if let Some(lock) = claim {
        lock.verify(source)?;
    }
    #[cfg(windows)]
    rename_verified(&input, moved)?;
    #[cfg(not(windows))]
    fs::rename(source, moved).map_err(err)?;

    let outcome = (|| {
        if let Some(lock) = claim {
            lock.verify(moved)?;
        }
        if !moved.symlink_metadata().map_err(err)?.is_file()
            || moved.canonicalize().map_err(err)? != moved
        {
            return Err("Путь к перемещённому файлу изменился".into());
        }
        #[cfg(not(windows))]
        let input = fs::File::open(moved).map_err(err)?;
        verify(&input)?;
        #[cfg(windows)]
        return dispose(&input);
        #[cfg(not(windows))]
        fs::remove_file(moved).map_err(err)
    })();

    if let Err(reason) = outcome {
        #[cfg(windows)]
        let restored = rename_verified(&input, source).is_ok();
        #[cfg(not(windows))]
        let restored = moved.symlink_metadata().is_ok_and(|m| m.is_file())
            && fs::hard_link(moved, source).is_ok()
            && fs::remove_file(moved).is_ok();
        if restored {
            return Err(reason);
        }
        return Err(format!(
            "{reason}. Проверьте сохранённую версию в {}",
            moved.display()
        ));
    }
    Ok(())
}
