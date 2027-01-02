#[cfg(windows)]
use crate::access::{self, err};
use crate::access::{Path, Result, fs};

#[derive(Clone, Copy)]
pub(crate) enum Purpose {
    Import,
    #[cfg(windows)]
    Export,
}

// Keep the same object from creation to verification, publication and
// possible rollback. Dropping the task cannot delete a replacement by name.
pub(crate) struct Stage {
    pub(crate) file: fs::File,
    pub(crate) keep: bool,
}

impl Drop for Stage {
    fn drop(&mut self) {
        #[cfg(windows)]
        if !self.keep {
            let _ = access::dispose(&self.file);
        }
    }
}

impl Stage {
    #[cfg(windows)]
    pub(crate) fn create(root: &Path, purpose: Purpose) -> Result<Self> {
        use std::{
            os::windows::fs::OpenOptionsExt,
            sync::atomic::{AtomicU64, Ordering},
        };
        use windows_sys::Win32::{
            Foundation::{GENERIC_READ, GENERIC_WRITE},
            Storage::FileSystem::{DELETE, FILE_SHARE_READ},
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let _dir = access::pin_directory(root, false)?;
        for _ in 0..1024 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let prefix = match purpose {
                Purpose::Import => "import",
                Purpose::Export => "export",
            };
            let name = format!(".ckobs-{prefix}-{}-{n}.part", std::process::id());
            match fs::File::options()
                .read(true)
                .write(true)
                .create_new(true)
                .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
                .share_mode(FILE_SHARE_READ)
                .open(root.join(name))
            {
                Ok(file) => return Ok(Self { file, keep: false }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(err(e)),
            }
        }
        Err("Нет свободного временного имени".into())
    }

    #[cfg(not(windows))]
    pub(crate) fn create(_: &Path, _: Purpose) -> Result<Self> {
        Err("Копирование внешних файлов доступно в Windows".into())
    }

    #[cfg(windows)]
    pub(crate) fn publish(&self, dest: &Path) -> Result<()> {
        access::check_streams(&self.file)?;
        access::rename_verified(&self.file, dest)
    }

    #[cfg(not(windows))]
    pub(crate) fn publish(&self, _: &Path) -> Result<()> {
        Err("Недоступная операция".into())
    }
}
