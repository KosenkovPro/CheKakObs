//! Serialize cooperating writers across profiles. Keep the profile lock for
//! history and older clients. Never place a lock file in the user's vault.
use super::{Result, err};
use std::{fs::File, path::Path};

pub(super) type Claims = std::collections::BTreeMap<String, NoteLock>;
pub(super) fn take_claim(claims: &mut Claims, path: &str) -> Result<NoteLock> {
    claims
        .remove(path)
        .ok_or_else(|| "Нет блокировки заметки".into())
}

impl super::Vault {
    pub(super) fn claim_notes(
        &self,
        paths: std::collections::BTreeSet<&String>,
        claims: &mut Claims,
    ) -> Result<()> {
        for path in paths {
            let file = self.checked(path)?;
            if let Some(lock) = claims.get(path) {
                lock.verify(&file)?;
            } else {
                claims.insert(
                    path.clone(),
                    NoteLock::acquire(&file).map_err(|e| format!("{e} · {path}"))?,
                );
            }
        }
        Ok(())
    }
}

const BUSY: &str = "Файл сохраняется в другом окне";
const REPLACED: &str = "Конфликт · файл заменён другим процессом";

#[cfg(not(windows))]
pub(super) struct NoteLock(same_file::Handle);

#[cfg(not(windows))]
impl NoteLock {
    pub fn acquire(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(err)?;
        file.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => BUSY.into(),
            std::fs::TryLockError::Error(e) => err(e),
        })?;
        let guard = Self(same_file::Handle::from_file(file).map_err(err)?);
        guard.verify(path)?;
        Ok(guard)
    }
    pub fn verify(&self, path: &Path) -> Result<()> {
        if self.0 != same_file::Handle::from_path(path).map_err(err)? {
            return Err(REPLACED.into());
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(super) use windows::NoteLock;
#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
        System::Threading::CreateEventW,
    };

    // Windows may refuse atomic replacement while the original is open.
    // Keep an OS object alive, not a handle to the note. Object existence
    // is the claim; no waiting, signalling or thread affinity is needed.
    pub(crate) struct NoteLock {
        _claim: OwnedHandle,
        id: [u32; 3],
    }

    fn identity(path: &Path) -> Result<[u32; 3]> {
        let file = File::open(path).map_err(err)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: live file handle and writable output for the whole call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        Ok([
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ])
    }

    impl NoteLock {
        pub fn acquire(path: &Path) -> Result<Self> {
            let id = identity(path)?;
            let [volume, hi, lo] = id;
            let name: Vec<u16> = format!(r"Global\CheKakObs-Note-{volume:08x}-{hi:08x}{lo:08x}")
                .encode_utf16()
                .chain([0])
                .collect();
            // SAFETY: name is NUL terminated, null attributes request the
            // default ACL and a non-inheritable handle. Read last error now.
            let (handle, status) = unsafe {
                let h = CreateEventW(std::ptr::null(), 1, 0, name.as_ptr());
                (h, GetLastError())
            };
            if handle.is_null() {
                return Err(err(std::io::Error::from_raw_os_error(status as i32)));
            }
            // SAFETY: each successful call returns a new owned handle, even
            // when the named object exists. Drop closes it on every exit.
            let claim = unsafe { OwnedHandle::from_raw_handle(handle) };
            if status == ERROR_ALREADY_EXISTS {
                return Err(BUSY.into());
            }
            let guard = Self { _claim: claim, id };
            guard.verify(path)?;
            Ok(guard)
        }
        pub fn verify(&self, path: &Path) -> Result<()> {
            if identity(path)? != self.id {
                return Err(REPLACED.into());
            }
            Ok(())
        }
    }
}
