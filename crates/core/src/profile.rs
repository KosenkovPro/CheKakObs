//! Use one profile base for settings, recovery discovery and retention checks.
//! Finding the base must not create anything when reading an unopened vault.
use super::*;

fn absolute(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn base() -> Result<PathBuf> {
    if let Some(dir) = absolute("LOCALAPPDATA") {
        return Ok(dir);
    }
    let home = absolute("HOME").ok_or("Нет абсолютного пути к папке профиля")?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        // Keep history from earlier builds in place. Never merge two profiles.
        match home.join("CheKakObs").symlink_metadata() {
            Ok(meta) if meta.is_dir() => {
                let old = home.join("CheKakObs");
                for key in [
                    "appearance",
                    "workspace",
                    "history",
                    "history-paths",
                    "drafts",
                    "layouts",
                    "recordings",
                    "pairs",
                    "publish",
                    "base-history",
                    "canvas-history",
                ] {
                    if old.join(key).try_exists().map_err(err)? {
                        return Ok(home);
                    }
                }
            }
            Ok(_) => return Err("Папка старого профиля перенаправлена или занята файлом".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(err(e)),
        }
        #[cfg(target_os = "linux")]
        return Ok(absolute("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")));
        #[cfg(target_os = "macos")]
        return Ok(home.join("Library/Application Support"));
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    Ok(home)
}

pub(crate) fn root() -> Result<PathBuf> {
    let base = base()?;
    if base
        .components()
        .any(|c| c.as_os_str() == ".." || c.as_os_str().eq_ignore_ascii_case(".obsidian"))
    {
        return Err("Недопустимый путь профиля".into());
    }
    let mut existing = base.as_path();
    while !existing.try_exists().map_err(err)? {
        existing = existing.parent().ok_or("Папка профиля недоступна")?;
    }
    let parent = existing.canonicalize().map_err(err)?;
    if !parent.is_dir()
        || parent
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
    {
        return Err("Недопустимая папка профиля".into());
    }
    Ok(parent
        .join(base.strip_prefix(existing).map_err(err)?)
        .join("CheKakObs"))
}
