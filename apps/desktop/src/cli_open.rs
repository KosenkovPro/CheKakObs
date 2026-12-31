//! Use the same entry point as shell launches, including Windows window routing.
use super::{Args, Path, Result, VaultReader, cli_files, json};
use std::io::{self, Write};
use std::process::{Command, Stdio};
use vault::launch::Request;

fn print(a: &Args, text: &str, data: serde_json::Value) -> Result<()> {
    let mut out = io::stdout().lock();
    if a.format == "json" {
        writeln!(out, "{data}")
    } else {
        writeln!(out, "{text}")
    }
    .map_err(|e| e.to_string())
}

fn start(root: &Path, a: &Args, args: &[String], path: Option<&str>) -> Result<()> {
    // Never consult PATH, a file association, the vault, or a command shell.
    let exe = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("CheKakObs{}", std::env::consts::EXE_SUFFIX));
    let dir = exe.parent().ok_or("Недоступна папка приложения")?;
    let expected = dir
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(exe.file_name().ok_or("Нет имени приложения")?);
    if !exe.symlink_metadata().is_ok_and(|m| m.is_file())
        || !exe.canonicalize().is_ok_and(|p| p == expected)
    {
        return Err("Поместите ckobs и CheKakObs в одну папку из комплекта приложения".into());
    }
    // Keep the checked GUI executable pinned through CreateProcess. A copy
    // of ckobs accidentally renamed to CheKakObs must not launch recursively.
    #[cfg(windows)]
    let mut image = crate::updates::open_verification_file(&exe)
        .map_err(|e| format!("Не удалось открыть приложение — {e}"))?;
    #[cfg(windows)]
    crate::updates::installation::check_image(&mut image, true)
        .map_err(|_| "Ожидается графическое приложение CheKakObs для Windows x64")?;
    let child = Command::new(&exe)
        .current_dir(dir)
        .arg("--vault")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Не удалось запустить CheKakObs — {e}"))?;
    print(
        a,
        path.unwrap_or("CheKakObs"),
        json!({
            "started":true, "launcherPid":child.id(), "command":a.cmd, "path":path
        }),
    )
}

pub(super) fn run(root: &Path, a: &Args, reader: &mut VaultReader) -> Result<()> {
    if matches!(a.cmd.as_str(), "search:open" | "search:uri") {
        let term = a.get("query").ok_or("Укажите query=запрос")?;
        let uri = reader.desktop_search_uri(term, a.has("case"), a.has("obsidian"))?;
        Request::uri(&uri)?;
        if a.cmd == "search:uri" {
            return print(a, &uri, json!({"uri":uri}));
        }
        return start(root, a, &[uri], None);
    }
    let pane = match (a.get("paneType"), a.has("newtab")) {
        (Some(_), true) => return Err("Выберите либо newtab, либо paneType".into()),
        (None, true) => Some("tab"),
        (other, false) => other,
    };
    let path = match (a.get("file"), a.get("path")) {
        (None, None) if a.cmd == "random" => {
            reader.random_path(&cli_files::prefix(a.get("folder"))?)?
        }
        (None, None) if a.cmd == "open" && pane.is_none() && !a.has("fragment") => {
            return start(root, a, &["open".into()], None);
        }
        (Some(_), None) => a.note_path(reader)?,
        (None, Some(path)) => path.to_owned(),
        _ => return Err("Укажите один документ через file или path".into()),
    };
    let mut args = vec!["open".to_owned(), format!("path={path}")];
    if let Some(pane) = pane {
        args.push(format!("paneType={pane}"));
    }
    Request::cli(&args)?;
    let (kind, mut uri) = reader.desktop_document(&path, a.get("fragment"), a.has("obsidian"))?;
    if pane == Some("split") && !matches!(kind, "markdown" | "canvas" | "base" | "pdf") {
        return Err("Разделение доступно для Markdown, Canvas, Bases и PDF".into());
    }
    if a.cmd == "uri" || a.has("fragment") {
        if let Some(pane) = pane {
            uri.push_str("&paneType=");
            uri.push_str(pane);
        }
        Request::uri(&uri)?;
        if a.cmd == "open" {
            return start(root, a, &[uri], Some(&path));
        }
        return print(a, &uri, json!({"path":path,"kind":kind,"uri":uri}));
    }
    start(root, a, &args, Some(&path))
}
