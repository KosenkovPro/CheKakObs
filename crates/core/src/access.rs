//! A writable directory does not imply a writable note. Check the original
//! without truncating it, and reject replacements with different access rules.
use super::{Result, err};
use std::{fs, path::Path};

pub(super) fn writable(path: &Path) -> Result<fs::File> {
    if path.metadata().map_err(err)?.permissions().readonly() {
        return Err("Только чтение".into());
    }
    fs::File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("Не удалось открыть заметку для записи · {e}"))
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
    let original = writable(source)?;
    let parent = destination.parent().ok_or("Недоступна папка назначения")?;
    let probe = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    compatible(&original, probe.as_file())
}
