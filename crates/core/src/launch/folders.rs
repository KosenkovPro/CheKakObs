//! Folder creation belongs to the confirmed note operation. Never create
//! directories when parsing a link, opening a preview or cancelling a review.
use crate::{Result, Vault, access, err};
use std::fs;

impl Vault {
    pub(super) fn capture_folders(&self, path: &str) -> Result<Vec<String>> {
        self.validate_note_path(path)?;
        if path.len() > 4096 || !path.split('/').all(crate::new_vault::windows_name) {
            return Err("Недопустимый путь заметки".into());
        }
        let mut missing = Vec::new();
        for (i, _) in path.match_indices('/') {
            let relative = &path[..i];
            let full = self.root.join(relative);
            if missing.is_empty() && access::plain_directory(&full)? {
                continue;
            }
            if missing.len() >= 64 {
                return Err("Слишком много новых папок".into());
            }
            missing.push(relative.to_owned());
        }
        Ok(missing)
    }

    pub(super) fn create_capture_folders(
        &self,
        path: &str,
        reviewed: &[String],
    ) -> Result<Vec<fs::File>> {
        if self.capture_folders(path)? != reviewed {
            return Err("Список новых папок изменился. Повторите просмотр".into());
        }
        let mut held = Vec::new();
        if reviewed.is_empty() {
            return Ok(held);
        }
        if !self.note_reservation_free(path)? {
            return Err("Путь связан с черновиком".into());
        }
        let mut parent = self.root.clone();
        #[cfg(windows)]
        held.push(access::pin_directory(&parent, false)?);
        #[cfg(unix)]
        let mut fd = {
            if !access::plain_directory(&parent)? {
                return Err("Папка недоступна".into());
            }
            fs::File::open(&parent).map_err(err)?
        };
        for (i, _) in path.match_indices('/') {
            let relative = &path[..i];
            let name = relative.rsplit('/').next().ok_or("Недопустимая папка")?;
            let create = reviewed.iter().any(|s| s == relative);
            if parent.canonicalize().map_err(err)? != parent {
                return Err("Папка изменилась".into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let original = fd.metadata().map_err(err)?;
                let current = parent.symlink_metadata().map_err(err)?;
                if original.dev() != current.dev() || original.ino() != current.ino() {
                    return Err("Папка изменилась".into());
                }
                #[cfg(any(target_os = "linux", target_os = "macos", target_os = "android"))]
                {
                    use rustix::fs::{Mode, OFlags, mkdirat, openat};
                    if create {
                        mkdirat(&fd, name, Mode::from_raw_mode(0o755)).map_err(err)?;
                    }
                    fd = openat(
                        &fd,
                        name,
                        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                        Mode::empty(),
                    )
                    .map_err(err)?
                    .into();
                }
                #[cfg(not(any(
                    target_os = "linux",
                    target_os = "macos",
                    target_os = "android"
                )))]
                return Err("Создание папок недоступно".into());
            }
            parent.push(name);
            #[cfg(windows)]
            {
                if create {
                    fs::create_dir(&parent).map_err(err)?;
                }
                held.push(access::pin_directory(&parent, false)?);
            }
            if !access::plain_directory(&parent)? {
                return Err("Новая папка недоступна".into());
            }
        }
        #[cfg(unix)]
        held.push(fd);
        Ok(held)
    }
}
