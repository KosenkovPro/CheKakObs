//! Use one profile base for settings, recovery discovery and retention checks.
//! Finding the base must not create anything when reading an unopened vault.
use super::*;

fn absolute(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn recovery_only_profile(old: &Path, modern: &Path) -> Result<bool> {
    // Additional legacy markers must never divert an existing native profile.
    for section in [
        "trash",
        "rename",
        "property-rename",
        "tag-rename",
        "base-range",
        "pair-operation",
        "pair-activity",
    ] {
        match old.join(section).symlink_metadata() {
            Ok(meta) if meta.is_dir() => {
                // A user folder named "trash" alone is not a profile marker.
                let mut recognized = false;
                for item in std::fs::read_dir(old.join(section)).map_err(err)? {
                    let item = item.map_err(err)?;
                    if item
                        .file_name()
                        .to_str()
                        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                        && item.file_type().map_err(err)?.is_dir()
                    {
                        recognized = true;
                        break;
                    }
                }
                if !recognized {
                    continue;
                }
                return match modern.join("CheKakObs").symlink_metadata() {
                    Ok(_) => Ok(false),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
                    Err(e) => Err(err(e)),
                };
            }
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(err(e)),
        }
    }
    Ok(false)
}

fn base() -> Result<PathBuf> {
    if let Some(dir) = absolute("LOCALAPPDATA") {
        return Ok(dir);
    }
    let home = absolute("HOME").ok_or("Нет абсолютного пути к папке профиля")?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        #[cfg(target_os = "linux")]
        let modern = absolute("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        #[cfg(target_os = "macos")]
        let modern = home.join("Library/Application Support");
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
                if recovery_only_profile(&old, &modern)? {
                    return Ok(home);
                }
            }
            Ok(_) => return Err("Папка старого профиля перенаправлена или занята файлом".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(err(e)),
        }
        return Ok(modern);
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

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn legacy_journal_never_displaces_a_native_profile() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("CheKakObs");
    let modern = dir.path().join("native");
    std::fs::create_dir_all(old.join("trash")).unwrap();
    assert!(!recovery_only_profile(&old, &modern).unwrap());
    std::fs::create_dir_all(old.join("base-range").join(hash(b"synthetic"))).unwrap();
    assert!(recovery_only_profile(&old, &modern).unwrap());
    assert!(!modern.exists());
    std::fs::create_dir_all(modern.join("CheKakObs")).unwrap();
    assert!(!recovery_only_profile(&old, &modern).unwrap());
}
