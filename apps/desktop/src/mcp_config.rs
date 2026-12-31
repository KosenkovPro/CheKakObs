//! Shared by the settings window and ckobs. Neither starts the server.
use std::path::Path;

pub fn for_folder(root: &Path) -> vault::Result<String> {
    sibling(root, false)
}

pub fn for_window(root: &Path) -> vault::Result<String> {
    sibling(root, true)
}

fn sibling(root: &Path, desktop: bool) -> vault::Result<String> {
    let name = if desktop {
        "CheKakObs"
    } else {
        "chekakobs-mcp"
    };
    let exe = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    config(&exe, root, desktop)
}

fn local_path(path: &Path) -> vault::Result<&str> {
    let s = path.to_str().ok_or("Путь не представим в UTF-8")?;
    #[cfg(windows)]
    if let Some(local) = s.strip_prefix(r"\\?\") {
        if local.as_bytes().get(1) != Some(&b':') || !Path::new(local).is_absolute() {
            return Err("Укажите локальный путь с буквой диска".into());
        }
        // Check the spelling used by the client, including Windows path normalization.
        if Path::new(local).canonicalize().map_err(|e| e.to_string())?
            != path.canonicalize().map_err(|e| e.to_string())?
        {
            return Err("После преобразования путь указывает на другой объект".into());
        }
        return Ok(local);
    }
    Ok(s)
}

fn config(exe: &Path, root: &Path, desktop: bool) -> vault::Result<String> {
    let meta = exe
        .symlink_metadata()
        .map_err(|_| format!("Не найден файл {}", exe.display()))?;
    if !exe.is_absolute() || !meta.is_file() || meta.is_symlink() {
        return Err("Нужен обычный исполняемый файл рядом с программой".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err("Нет разрешения на запуск выбранной программы".into());
        }
    }
    let root = local_path(root)?;
    vault::VaultReader::open(Path::new(root))?;
    let command = local_path(exe)?;
    let servers = if desktop {
        serde_json::json!({"chekakobs-window": {
            "command": command, "args": ["--mcp-stdio", "--vault", root]
        }})
    } else {
        serde_json::json!({"chekakobs": {"command": command, "args": ["--vault", root]}})
    };
    serde_json::to_string_pretty(&serde_json::json!({"mcpServers": servers}))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod mcp_tests {
    use super::config as mcp_config;
    #[test]
    fn config_scopes_mcp_to_selected_directory() {
        let lab = tempfile::Builder::new()
            .prefix("CKObs-config-")
            .tempdir()
            .unwrap();
        let dir = lab.path().join("Мои заметки");
        std::fs::create_dir(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let config: serde_json::Value =
            serde_json::from_str(&mcp_config(&exe, &dir, false).unwrap()).unwrap();
        let entry = &config["mcpServers"]["chekakobs"];
        assert_eq!(entry["args"], serde_json::json!(["--vault", dir]));
        assert!(std::path::Path::new(entry["command"].as_str().unwrap()).is_file());
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
        assert!(mcp_config(&lab.path().join("missing"), lab.path(), false).is_err());
    }
}
