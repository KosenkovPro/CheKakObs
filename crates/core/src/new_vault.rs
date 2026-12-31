//! Create a single new directory under the exact parent selected in the desktop UI.
use super::{Result, Vault, err};
mod starter;
use same_file::Handle;
use std::path::{Path, PathBuf};

pub struct VaultParent(VaultFolder);

pub struct VaultFolder {
    folder: PathBuf,
    identity: Handle,
}

impl VaultFolder {
    pub fn select(path: &Path) -> Result<Self> {
        let folder = Vault::canonical_vault_root(path)?;
        let identity = Handle::from_path(&folder).map_err(err)?;
        Ok(Self { folder, identity })
    }

    pub fn path(&self) -> &Path {
        &self.folder
    }

    pub fn check(&self) -> Result<()> {
        if Vault::canonical_vault_root(&self.folder)? != self.folder
            || Handle::from_path(&self.folder).map_err(err)? != self.identity
        {
            return Err("Папка изменилась. Выберите её заново".into());
        }
        Ok(())
    }

    /// Read placement without walking the directory tree. Reload layouts after indexing.
    pub fn saved_window(&self) -> Result<Option<crate::Placement>> {
        self.check()?;
        let metadata = Vault {
            root: self.folder.clone(),
            ..Vault::default()
        };
        metadata.saved_main_window()
    }

    pub fn open(&self, cancelled: impl Fn() -> bool) -> Result<Vault> {
        self.open_with_progress(cancelled, |_| ())
    }

    pub fn open_with_progress(
        &self,
        cancelled: impl Fn() -> bool,
        progress: impl Fn(usize),
    ) -> Result<Vault> {
        self.check()?;
        let visited = std::cell::Cell::new(0usize);
        let vault = Vault::open_interruptible(&self.folder, || {
            // The first checkpoint precedes the walk. The others correspond to entries.
            let n = visited.get();
            if n > 0 {
                progress(n);
            }
            visited.set(n + 1);
            if cancelled() {
                Err("Открытие отменено".into())
            } else {
                Ok(())
            }
        })?;
        self.check()?;
        if !vault.is_current_vault(&self.folder) {
            return Err("Путь изменился во время открытия".into());
        }
        Ok(vault)
    }
}

impl Vault {
    pub fn vault_parent(&self, path: &Path) -> Result<VaultParent> {
        if !path.is_absolute() {
            return Err("Выберите папку".into());
        }
        let folder = Self::canonical_vault_root(path)?;
        if !self.root.as_os_str().is_empty() && folder.starts_with(&self.root) {
            return Err("Выберите папку вне текущего хранилища".into());
        }
        let profile = crate::profile::root()?;
        if folder.starts_with(&profile) {
            return Err("Выберите папку вне профиля CheKakObs".into());
        }
        Ok(VaultParent(VaultFolder {
            identity: Handle::from_path(&folder).map_err(err)?,
            folder,
        }))
    }
}

impl VaultParent {
    pub fn folder(&self) -> &Path {
        self.0.path()
    }

    pub fn destination(&self, name: &str) -> Result<PathBuf> {
        if name.is_empty()
            || name.starts_with('.')
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
            || !windows_name(name)
        {
            return Err("Укажите допустимое имя одной папки без разделителей".into());
        }
        Ok(self.folder().join(name))
    }

    pub fn create(&self, name: &str) -> Result<VaultFolder> {
        self.create_with_examples(name, None)
    }

    pub(crate) fn check_parent(&self) -> Result<()> {
        self.0.check()
    }

    pub fn create_with_examples(
        &self,
        name: &str,
        examples: Option<crate::UiLanguage>,
    ) -> Result<VaultFolder> {
        let target = self.destination(name)?;
        #[cfg(windows)]
        let _parent = crate::access::pin_directory(self.folder(), false)?;
        self.0.check()?;
        let profile = crate::profile::root()?;
        if profile.starts_with(&target) || target.starts_with(&profile) {
            return Err("Выберите папку вне профиля CheKakObs".into());
        }
        if let Some(lang) = examples {
            if target.try_exists().map_err(err)? {
                return Err("Имя уже занято. Выберите другое имя".into());
            }
            let key = self.stage_starter(&target, &starter::documents(lang))?;
            self.0.check()?;
            let child = VaultFolder::select(&target)?;
            if child.path() != target || crate::NoteLock::file_key(child.identity.as_file())? != key
            {
                return Err("Папка изменилась после создания. Проверьте её перед открытием".into());
            }
            return Ok(child);
        }
        match std::fs::create_dir(&target) {
            Ok(()) => {
                self.0.check()?;
                let child = VaultFolder::select(&target)?;
                if child.path() != target {
                    return Err("Путь изменился после создания папки".into());
                }
                Ok(child)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Err("Имя уже занято. Выберите другое имя или откройте существующую папку".into())
            }
            Err(e) => Err(err(e)),
        }
    }
}

pub(crate) fn windows_name(s: &str) -> bool {
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    !device
        && s.trim() == s
        && !s.ends_with('.')
        && s.encode_utf16().count() <= 255
        && !s.contains(['<', '>', ':', '"', '|', '?', '*'])
}
