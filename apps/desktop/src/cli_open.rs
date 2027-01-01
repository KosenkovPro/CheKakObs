//! Use the same entry point as shell launches, including Windows window routing.
use super::{Args, Path, Result, VaultReader, cli_files, json};
use std::io::{self, Write};
use std::process::{Command, Stdio};
use vault::launch::Request;

pub(super) fn print(a: &Args, text: &str, data: serde_json::Value) -> Result<()> {
    let mut out = io::stdout().lock();
    if a.format == "json" {
        writeln!(out, "{data}")
    } else {
        writeln!(out, "{text}")
    }
    .map_err(|e| e.to_string())
}

fn spawn_desktop(
    root: Option<&Path>,
    args: &[String],
    output: Stdio,
) -> Result<std::process::Child> {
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
    // Do not launch a renamed CLI/server in place of the desktop.
    let mut image = crate::updates::open_verification_file(&exe)
        .map_err(|e| format!("Не удалось открыть приложение — {e}"))?;
    #[cfg(target_os = "macos")]
    let original = image.metadata().map_err(|e| e.to_string())?;
    crate::updates::installation::check_image(&mut image, true).map_err(
        |_| "Ожидается графическое приложение CheKakObs из того же комплекта для этой системы",
    )?;
    #[cfg(target_os = "linux")]
    let mut command = {
        use std::os::{fd::AsRawFd, unix::process::CommandExt};
        // Resolve through the open descriptor even if an update replaces the path.
        let mut cmd = Command::new(format!("/proc/self/fd/{}", image.as_raw_fd()));
        cmd.arg0(&exe);
        cmd
    };
    #[cfg(not(target_os = "linux"))]
    let mut command = Command::new(&exe);
    command.current_dir(dir);
    if let Some(root) = root {
        command.arg("--vault").arg(root);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        // The bundle has to be launched by path. Reject a replacement
        // between reading the Mach-O and preparing its arguments.
        let current = exe.symlink_metadata().map_err(|e| e.to_string())?;
        if !current.is_file()
            || original.dev() != current.dev()
            || original.ino() != current.ino()
            || original.ctime() != current.ctime()
            || original.ctime_nsec() != current.ctime_nsec()
        {
            return Err("Приложение изменилось при запуске. Повторите команду".into());
        }
    }
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Не удалось запустить CheKakObs — {e}"))
}

pub(super) fn launch(root: Option<&Path>, args: &[String]) -> Result<u32> {
    Ok(spawn_desktop(root, args, Stdio::null())?.id())
}

pub(super) fn focused_root() -> Result<[u8; 32]> {
    let args = ["--active-document-stdio".into(), "--focused-vault".into()];
    let output = spawn_desktop(None, &args, Stdio::piped())?
        .wait_with_output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.len() > 256 {
        return Err("Не удалось однозначно определить активное хранилище. Укажите --vault или vault=<имя или ID>".into());
    }
    serde_json::from_slice(&output.stdout).map_err(|_| "Некорректный ответ окна".into())
}

pub(super) fn window_state(root: &Path, list: bool) -> Result<crate::workspace_snapshot::Reply> {
    let path = root.to_str().ok_or("Недоступен путь хранилища")?;
    let mut args = vec!["--active-document-stdio".into(), path.into()];
    if list {
        args.push("--tabs".into());
    }
    let result = spawn_desktop(None, &args, Stdio::piped())?
        .wait_with_output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() || result.stdout.len() > crate::workspace_snapshot::MAX_REPLY {
        if list {
            return Err("Не удалось получить вкладки окна".into());
        }
        return Err("Не удалось определить активную вкладку. Укажите file или path".into());
    }
    serde_json::from_slice(&result.stdout).map_err(|_| "Некорректный ответ окна".into())
}

pub(super) fn open_recent(root: &Path) -> Result<u32> {
    launch(Some(root), &[])
}

pub(super) fn choose_vault() -> Result<()> {
    launch(None, &[]).map(|_| ())
}

/// Validate navigation before writing. A launch failure after publication
/// must never look like a failed write that a script should retry.
pub(super) fn note_args(a: &Args, path: &str) -> Result<Vec<String>> {
    let pane = match (a.get("paneType"), a.has("newtab")) {
        (Some(_), true) => return Err("Выберите либо newtab, либо paneType".into()),
        (None, true) => Some("tab"),
        (other, false) => other,
    };
    let mut args = vec!["open".to_owned(), format!("path={path}")];
    if let Some(pane) = pane {
        args.push(format!("paneType={pane}"));
    }
    Request::cli(&args)?;
    Ok(args)
}

pub(super) fn after_write(a: &Args, path: &str) -> Result<Option<Vec<String>>> {
    (a.has("open") || a.has("newtab") || a.has("paneType"))
        .then(|| note_args(a, path))
        .transpose()
}

pub(super) fn written(root: &Path, a: &Args, path: &str, args: Option<Vec<String>>) -> String {
    let mut result = json!({"operation":a.cmd,"path":path,"written":true});
    let verb = if matches!(a.cmd.as_str(), "daily" | "unique" | "create") {
        "Создано"
    } else {
        "Записано"
    };
    let mut text = format!("{verb} · {path}");
    if let Some(args) = args {
        match launch(Some(root), &args) {
            Ok(pid) => {
                result["started"] = json!(true);
                result["launcherPid"] = json!(pid);
                text.push_str(
                    "
Запрос на открытие отправлен",
                );
            }
            Err(error) => {
                result["started"] = json!(false);
                result["openError"] = json!(error);
                text.push_str(&format!(
                    "
Запись завершена. Не удалось открыть заметку · {error}"
                ));
            }
        }
    }
    if a.format == "json" {
        result.to_string()
    } else {
        text
    }
}

pub(super) fn start(root: &Path, a: &Args, args: &[String], path: Option<&str>) -> Result<()> {
    let pid = launch(Some(root), args)?;
    print(
        a,
        path.unwrap_or("CheKakObs"),
        json!({
            "started":true, "launcherPid":pid, "command":a.cmd, "path":path
        }),
    )
}

pub(super) fn run(root: &Path, a: &Args, reader: &mut VaultReader) -> Result<()> {
    if a.cmd == "template:insert" {
        if ["heading", "spacing", "prepend", "confirm"]
            .iter()
            .any(|key| a.has(key))
        {
            return Err("Для вставки с параметрами записи укажите file или path".into());
        }
        let source = match (a.get("name"), a.get("template")) {
            (Some(name), None) => reader.resolve_template(name)?,
            (None, Some(source)) => source.to_owned(),
            _ => return Err("Укажите name или template=путь_шаблона.md".into()),
        };
        let target = a.get("path").ok_or("Откройте заметку")?;
        let args = vec![
            a.cmd.clone(),
            format!("template={source}"),
            format!("path={target}"),
        ];
        Request::cli(&args)?;
        let pid = launch(Some(root), &args)?;
        return print(
            a,
            "Подтвердите вставку в редакторе",
            json!({
                "started":true,"launcherPid":pid,"command":a.cmd,"path":target,
                "template":source,"reviewRequired":true,"written":false
            }),
        );
    }
    if a.cmd == "bookmark" {
        let mut args = vec![a.cmd.clone()];
        for key in ["file", "folder", "subpath", "search", "url", "title"] {
            if let Some(value) = a.get(key) {
                args.push(format!("{key}={value}"));
            }
        }
        let vault::launch::Action::Bookmark(request) = Request::cli(&args)?.action else {
            return Err("Неверная команда закладки".into());
        };
        request.check_input(reader)?;
        let pid = launch(Some(root), &args)?;
        return print(
            a,
            "CheKakObs",
            json!({
                "started":true, "launcherPid":pid, "command":"bookmark", "reviewRequired":true
            }),
        );
    }
    if matches!(a.cmd.as_str(), "publish:add" | "publish:remove") {
        let path = if a.has("changed") {
            None
        } else if a.cmd == "publish:remove" && !a.has("file") && a.has("path") {
            // An exact path can still be unpublished after local deletion.
            Some(a.get("path").unwrap().to_owned())
        } else {
            Some(a.note_path(reader)?)
        };
        let args = vec![
            a.cmd.clone(),
            path.as_ref()
                .map_or_else(|| "changed=true".to_owned(), |p| format!("path={p}")),
        ];
        Request::cli(&args)?;
        if a.cmd == "publish:remove"
            && let Some(path) = &path
            && !reader
                .published_site()?
                .is_some_and(|s| s.files().any(|p| p == path))
        {
            return Err("Заметка отсутствует в подтверждённой публикации".into());
        }
        let pid = launch(Some(root), &args)?;
        return print(
            a,
            path.as_deref().unwrap_or("CheKakObs"),
            json!({
                "started":true, "launcherPid":pid, "command":a.cmd, "path":path,
                "changed":a.has("changed"), "reviewRequired":true, "networkStarted":false
            }),
        );
    }
    if a.cmd == "sync:open" {
        let (kind, archive) = match (a.get("syncRoot"), a.get("syncUrl")) {
            (Some(dir), None) => ("syncRoot", dir),
            (None, Some(url)) => ("syncUrl", url),
            _ => return Err("Укажите один источник истории через syncRoot или syncUrl".into()),
        };
        if a.has("deleted") {
            if kind != "syncUrl" || a.has("file") || a.has("path") {
                return Err("Для списка удалённых заметок укажите только syncUrl и deleted".into());
            }
            let args = vec![
                a.cmd.clone(),
                format!("syncUrl={archive}"),
                "deleted=true".to_owned(),
            ];
            Request::cli(&args)?;
            return start(root, a, &args, None);
        }
        let path = match (a.get("file"), a.get("path")) {
            (None, Some(path)) => path.to_owned(),
            (Some(_), None) => a.note_path(reader)?,
            _ => return Err("Выберите file или path".into()),
        };
        let args = vec![
            a.cmd.clone(),
            format!("path={path}"),
            format!("{kind}={archive}"),
        ];
        Request::cli(&args)?;
        if kind == "syncRoot" {
            crate::sync_archive::SyncHistory::open(Path::new(archive), &path, None)?;
        }
        return start(root, a, &args, Some(&path));
    }
    if a.cmd == "history:open" {
        let path = if a.has("file") || a.has("path") {
            let mut history = vault::NoteHistory::open(root, reader)?;
            Some(super::cli_history::archive_path(a, reader, &mut history)?)
        } else {
            None
        };
        let mut args = vec![a.cmd.clone()];
        if let Some(path) = &path {
            args.push(format!("path={path}"));
        }
        Request::cli(&args)?;
        return start(root, a, &args, path.as_deref());
    }
    if a.cmd == "tab:open" {
        let mut args = vec![a.cmd.clone()];
        for key in ["file", "group", "view"] {
            if let Some(value) = a.get(key) {
                args.push(format!("{key}={value}"));
            }
        }
        let vault::launch::Action::Tab(tab) = Request::cli(&args)?.action else {
            return Err("Неверная команда вкладки".into());
        };
        if let Some(path) = &tab.file {
            let (kind, _) = reader.desktop_document(path, None, false)?;
            tab.check_kind(kind)?;
        }
        return start(root, a, &args, tab.file.as_deref());
    }
    if matches!(a.cmd.as_str(), "workspace:save" | "workspace:delete") {
        let mut args = vec![a.cmd.clone()];
        if let Some(name) = a.get("name") {
            args.push(format!("name={name}"));
        }
        Request::cli(&args)?;
        if let Some(name) = a.get("name") {
            let layouts = reader.local_layouts()?;
            if !layouts.named.contains_key(name) {
                if a.cmd == "workspace:delete" {
                    return Err("Рабочее пространство не найдено".into());
                }
                layouts.available_name(name, None)?;
            }
        }
        let pid = launch(Some(root), &args)?;
        return print(
            a,
            a.get("name").unwrap_or("CheKakObs"),
            json!({
                "started":true, "launcherPid":pid, "command":a.cmd, "name":a.get("name"),
                "reviewRequired":true
            }),
        );
    }
    if matches!(a.cmd.as_str(), "web" | "publish:open") {
        let url = if a.cmd == "publish:open" {
            let path = a.note_path(reader)?;
            let site = reader
                .published_site()?
                .ok_or("Нет подтверждённой публикации")?;
            vault::web::address(&site.page_url(&path)?)?
        } else {
            vault::web::address(a.get("url").ok_or("Укажите url")?)?
        };
        let mut args = vec!["web".to_owned(), format!("url={url}")];
        match (a.get("paneType"), a.has("newtab")) {
            (Some(_), true) => return Err("Выберите либо newtab, либо paneType".into()),
            (None, true) => args.push("paneType=tab".into()),
            (Some(pane), false) => args.push(format!("paneType={pane}")),
            _ => {}
        }
        Request::cli(&args)?;
        let pid = launch(Some(root), &args)?;
        return print(
            a,
            "CheKakObs",
            json!({
                "started":true, "launcherPid":pid, "command":a.cmd, "reviewRequired":true
            }),
        );
    }
    if matches!(
        a.cmd.as_str(),
        "command" | "workspace:open" | "workspace:load"
    ) {
        let id = if a.cmd != "command" {
            let name = a.get("name").ok_or("Укажите name рабочего пространства")?;
            let layouts = reader.local_layouts()?;
            if !layouts.named.contains_key(name) {
                return Err("Рабочее пространство не найдено".into());
            }
            crate::cli_commands::layout_command_id(&layouts, name)
        } else {
            let id = a.get("id").ok_or("Укажите id команды")?;
            crate::cli_commands::launch_id(id, reader)?
        };
        let review = crate::cli_commands::command_needs_review(&id);
        let args = ["command".to_owned(), format!("id={id}")];
        Request::cli(&args)?;
        let pid = launch(Some(root), &args)?;
        return print(
            a,
            &id,
            json!({"started":true, "launcherPid":pid, "command":a.cmd,
            "id":id, "reviewRequired":review}),
        );
    }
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
    if a.has("obsidian") && pane == Some("down") {
        return Err("Для paneType=down используйте ссылку CheKakObs без флага obsidian".into());
    }
    let path = match (a.get("file"), a.get("path")) {
        (None, None) if a.cmd == "random" => {
            reader.random_path(&cli_files::prefix(a.get("folder"))?)?
        }
        (None, None) if a.cmd == "open" && pane.is_none() && !a.has("fragment") => {
            return start(root, a, &["open".into()], None);
        }
        _ => cli_files::target(a, reader)?,
    };
    let args = note_args(a, &path)?;
    let (kind, mut uri) = reader.desktop_document(&path, a.get("fragment"), a.has("obsidian"))?;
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
