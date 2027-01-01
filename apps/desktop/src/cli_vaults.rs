//! Local CLI only. URI handlers never use a saved name to choose a folder.
use super::{Output, Result, cli_open, io, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use vault::{Vault, VaultReader};

type Entry = (PathBuf, String);

fn entries(ids: bool) -> Result<Vec<Entry>> {
    let profile = Vault::default();
    if ids {
        profile.recent_vault_bindings()
    } else {
        Ok(profile
            .recent_vaults()?
            .into_iter()
            .map(|p| (p, String::new()))
            .collect())
    }
}

fn name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Нет имени хранилища".to_owned())
}

fn display(path: &Path) -> Result<String> {
    let raw = path.to_str().ok_or("Неподдерживаемая кодировка пути")?;
    #[cfg(windows)]
    {
        if let Some(tail) = raw.strip_prefix(r"\\?\UNC\") {
            return Ok(format!(r"\\{tail}"));
        }
        Ok(raw.strip_prefix(r"\\?\").unwrap_or(raw).to_owned())
    }
    #[cfg(not(windows))]
    Ok(raw.to_owned())
}

pub(super) fn resolve(target: &str) -> Result<PathBuf> {
    let saved = Vault::default().recent_vault_path(target)?;
    checked_root(&saved)
}

pub(super) fn current() -> Result<(PathBuf, bool)> {
    let dir = std::env::current_dir()
        .and_then(|p| p.canonicalize())
        .map_err(|e| e.to_string())?;
    let profile = Vault::default();
    if profile.recent_vaults()?.contains(&dir) {
        return Ok((checked_root(&dir)?, false));
    }
    let key = cli_open::focused_root()?;
    let saved = profile.recent_root_for_key(&key)?;
    Ok((checked_root(&saved)?, true))
}

fn checked_root(saved: &Path) -> Result<PathBuf> {
    let path = PathBuf::from(display(saved)?);
    // Keep the normal CLI restrictions on local roots and symbolic links.
    let reader = VaultReader::open(&path)?;
    if Path::new(&reader.local_root()?) != path {
        return Err("Папка хранилища изменилась. Выберите её заново".into());
    }
    Ok(path)
}

fn line(s: &str) -> Result<&str> {
    if s.chars().any(char::is_control) {
        return Err("Имя содержит управляющие символы. Используйте format=json".into());
    }
    Ok(s)
}

pub(super) fn run(open: bool, args: impl Iterator<Item = OsString>) -> Result<()> {
    let args = args
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "Неверная кодировка аргумента")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (cmd, values, flags) = if open {
        ("vault:open", "name", "")
    } else {
        ("vaults", "", "verbose ids total")
    };
    let a = super::Args::options(
        cmd.into(),
        args.into_iter(),
        values,
        flags,
        "text json",
        false,
    )?;
    let (verbose, ids, total) = (a.has("verbose"), a.has("ids"), a.has("total"));
    let mut stream = io::stdout().lock();
    let mut out = Output {
        stream: &mut stream,
        total,
        json: a.format == "json",
        first: true,
    };
    if open {
        let root = resolve(a.get("name").ok_or("Укажите name")?)?;
        let label = name(&root)?;
        if !out.json {
            line(label)?;
        }
        let pid = cli_open::open_recent(&root)?;
        if out.json {
            out.write(&json!({"started": true, "command":"vault:open", "launcherPid": pid, "name": label}).to_string())?;
        } else {
            out.write(label)?;
        }
        return out.write("\n");
    }
    let list = entries(ids && !total)?;
    write_list(&list, ids, verbose, &mut out)
}

fn write_list(list: &[Entry], ids: bool, verbose: bool, out: &mut Output<'_>) -> Result<()> {
    let total = out.total;
    if total {
        return out.finish(list.len());
    }
    for (path, id) in list {
        let label = name(path)?;
        let mut text = label.to_owned();
        if !out.json {
            line(label)?;
        }
        let location = verbose.then(|| display(path)).transpose()?;
        if ids {
            text.push('\t');
            text.push_str(id);
        }
        if let Some(path) = &location {
            if !out.json {
                line(path)?;
            }
            text.push('\t');
            text.push_str(path);
        }
        out.row(&text, || {
            if !ids && !verbose {
                return json!(label);
            }
            let mut item = json!({"name":label});
            if ids {
                item["id"] = json!((!id.is_empty()).then_some(id));
            }
            if verbose {
                item["path"] = json!(location);
            }
            item
        })?;
    }
    out.finish(list.len())
}
