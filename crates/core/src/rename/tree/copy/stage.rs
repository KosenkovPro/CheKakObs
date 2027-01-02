//! Never recursively remove a staging tree. Another writer can add a file
//! or replace one of our files even inside a randomly named directory.
use super::*;
use std::collections::BTreeMap;

struct Created {
    key: [u64; 3],
    hash: String,
}

impl Created {
    fn matches(&self, file: &fs::File) -> Result<bool> {
        if NoteLock::file_key(file)? != self.key {
            return Ok(false);
        }
        let mut h = blake3::Hasher::new();
        h.update_reader(file).map_err(err)?;
        Ok(h.finalize().to_hex().as_str() == self.hash)
    }
}

pub(super) struct CopyStage {
    path: PathBuf,
    #[cfg(windows)]
    root: fs::File,
    #[cfg(windows)]
    pins: Vec<fs::File>,
    files: BTreeMap<PathBuf, Created>,
    dirs: Vec<(PathBuf, [u64; 3])>,
    published: bool,
}

fn directory(path: &Path) -> Result<fs::File> {
    #[cfg(windows)]
    {
        access::pin_directory(path, false)
    }
    #[cfg(not(windows))]
    {
        if !access::plain_directory(path)? {
            return Err("Нет временной папки".into());
        }
        fs::File::open(path).map_err(err)
    }
}

impl CopyStage {
    pub(super) fn new(parent: &Path) -> Result<Self> {
        let path = tempfile::Builder::new()
            .prefix(".ck-copy-")
            .rand_bytes(16)
            .tempdir_in(parent)
            .map_err(err)?
            .keep();
        #[cfg(windows)]
        let root = access::pin_directory(&path, true)?;
        Ok(Self {
            path,
            #[cfg(windows)]
            root,
            #[cfg(windows)]
            pins: Vec::new(),
            files: BTreeMap::new(),
            dirs: Vec::new(),
            published: false,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn create_directory(&mut self, path: &Path) -> Result<()> {
        fs::create_dir(path).map_err(err)?;
        let handle = directory(path)?;
        let key = NoteLock::file_key(&handle)?;
        #[cfg(windows)]
        self.pins.push(handle);
        self.dirs.push((path.to_owned(), key));
        Ok(())
    }

    pub(super) fn copy(&mut self, path: &Path, input: &mut fs::File, hash: &str) -> Result<()> {
        self.write_new(path, hash, |out| {
            access::compatible(input, out)?;
            #[cfg(unix)]
            let before = access::change_stamp(input)?;
            std::io::copy(&mut *input, &mut *out).map_err(err)?;
            #[cfg(unix)]
            {
                out.set_permissions(input.metadata().map_err(err)?.permissions())
                    .map_err(err)?;
                access::compatible_mode(input, out)?;
                if before != access::change_stamp(input)? {
                    return Err("Права или данные источника изменились".into());
                }
            }
            Ok(())
        })
    }

    fn write_new(
        &mut self,
        path: &Path,
        hash: &str,
        write: impl FnOnce(&mut fs::File) -> Result<()>,
    ) -> Result<()> {
        let mut options = fs::File::options();
        options.create_new(true).write(true).read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::{
                Foundation::{GENERIC_READ, GENERIC_WRITE},
                Storage::FileSystem::DELETE,
            };
            options
                .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
                .share_mode(0);
        }
        let mut out = options.open(path).map_err(err)?;
        let key = NoteLock::file_key(&out)?;
        let result = write(&mut out).and_then(|_| out.sync_all().map_err(err));
        #[cfg(windows)]
        if result.is_err() {
            // Only our exclusive creation handle may discard partial output.
            let _ = access::dispose(&out);
        }
        result?;
        self.files.insert(
            path.to_owned(),
            Created {
                key,
                hash: hash.to_owned(),
            },
        );
        Ok(())
    }

    pub(super) fn matches(&mut self, path: &Path, hash: &str) -> Result<bool> {
        let created = self.files.get(path).ok_or("Неизвестный файл копии")?;
        if created.hash != hash {
            return Ok(false);
        }
        let handle = access::pinned_copy(path)?;
        let same = created.matches(&handle)?;
        #[cfg(windows)]
        self.pins.push(handle);
        Ok(same)
    }

    pub(super) fn publish(mut self, dest: &Path) -> Result<()> {
        for (dir, key) in &self.dirs {
            if NoteLock::file_key(&directory(dir)?)? != *key {
                return Err("Изменена папка копии".into());
            }
        }
        #[cfg(windows)]
        {
            // Windows directory renames require closed child handles.
            self.pins.clear();
            access::rename_verified(&self.root, dest)?;
        }
        #[cfg(not(windows))]
        transfer(&self.path, dest)?;
        self.published = true;
        Ok(())
    }
}

impl crate::VaultParent {
    // Only the built-in starter documents reach this method. Publish all files
    // under one new directory name, never populate an existing vault.
    pub(crate) fn stage_starter(
        &self,
        target: &Path,
        files: &[(String, String)],
    ) -> Result<[u64; 3]> {
        use std::io::Write;
        if target.parent() != Some(self.folder()) {
            return Err("Проверьте папку хранилища".into());
        }
        let mut stage = CopyStage::new(self.folder())?;
        #[cfg(windows)]
        let key = NoteLock::file_key(&stage.root)?;
        #[cfg(not(windows))]
        let key = NoteLock::file_key(&directory(stage.path())?)?;
        for (name, text) in files {
            if name.starts_with('.')
                || name.contains(['/', '\\'])
                || !crate::new_vault::windows_name(name)
            {
                return Err("Проверьте имя учебного файла".into());
            }
            let path = stage.path().join(name);
            let digest = crate::hash(text.as_bytes());
            stage.write_new(&path, &digest, |out| {
                out.write_all(text.as_bytes()).map_err(err)
            })?;
            if !stage.matches(&path, &digest)? {
                return Err("Учебный файл изменился".into());
            }
        }
        let count = fs::read_dir(stage.path())
            .map_err(err)?
            .try_fold(0usize, |n, entry| {
                let path = entry.map_err(err)?.path();
                if stage.files.contains_key(&path) {
                    Ok(n + 1)
                } else {
                    Err("В учебной папке появился посторонний файл".to_string())
                }
            })?;
        if count != files.len() {
            return Err("Состав учебной папки изменился".into());
        }
        self.check_parent()?;
        stage.publish(target)?;
        Ok(key)
    }
}

impl Drop for CopyStage {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        #[cfg(windows)]
        self.pins.clear();
        for (path, created) in &self.files {
            #[cfg(windows)]
            let _ = access::remove_verified(path, |file| {
                if created.matches(file)? {
                    Ok(())
                } else {
                    Err("Файл копии изменился".into())
                }
            });
            #[cfg(not(windows))]
            if access::pinned_copy(path).and_then(|f| created.matches(&f)) == Ok(true) {
                let _ = fs::remove_file(path);
            }
        }
        for (dir, key) in self.dirs.iter().rev() {
            #[cfg(windows)]
            if let Ok(handle) = access::pin_directory(dir, true)
                && NoteLock::file_key(&handle) == Ok(*key)
            {
                let _ = access::dispose_empty_directory(&handle);
            }
            #[cfg(not(windows))]
            if directory(dir).and_then(|f| NoteLock::file_key(&f)) == Ok(*key) {
                let _ = fs::remove_dir(dir);
            }
        }
        #[cfg(windows)]
        let _ = access::dispose_empty_directory(&self.root);
        #[cfg(not(windows))]
        let _ = fs::remove_dir(&self.path);
    }
}
