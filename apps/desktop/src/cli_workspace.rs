use super::{Args, Output, Result, VaultReader, json};
use crate::workspace_snapshot::{Reply, Tab, tabs};

fn saved_document(reader: &VaultReader) -> Result<(String, Option<usize>)> {
    let layouts = reader.local_layouts()?;
    let missing = "В сохранённой раскладке нет активного документа. Укажите file или path";
    let data = layouts.last.as_ref().ok_or(missing)?;
    let area = format!("group-{}", data.active_group());
    let mut selected = tabs(data)
        .into_iter()
        .filter(|t| t.area == area && t.details["selected"] == true);
    let tab = selected.next().ok_or(missing)?;
    if selected.next().is_some()
        || !matches!(
            tab.kind.as_str(),
            "markdown" | "mirror" | "canvas" | "bases" | "pdf" | "file"
        )
    {
        return Err(missing.into());
    }
    let path = tab.path.ok_or(missing)?;
    let view = data
        .bases
        .iter()
        .find(|b| b.path == path && b.active)
        .and_then(|b| b.view.checked_add(1));
    Ok((path, view))
}

pub(super) fn resolve_active(
    a: &mut Args,
    reader: &VaultReader,
    root: &std::path::Path,
    live: bool,
) -> Result<()> {
    if a.cmd == "create"
        && let Some(name) = a.get("name")
    {
        if a.has("path") || name.contains(['/', '\\']) || name.trim() != name {
            return Err("Укажите либо name без пути, либо path".into());
        }
        let folder = reader.saved_workspace()?.new_note_folder;
        let origin = if folder == "./" {
            match super::cli_open::window_state(root, false)? {
                Reply::Selected { path, .. } => Some(path),
                Reply::Closed if !live => None,
                _ => return Err("Укажите path или выберите документ в нужной папке".into()),
            }
        } else {
            None
        };
        let path = vault::Vault::note_destination(name, &folder, origin.as_deref())?;
        a.params.insert("path".into(), path);
        return Ok(());
    }
    if a.cmd == "publish:add" && a.has("changed") {
        if a.has("file") || a.has("path") {
            return Err("Выберите changed либо одну заметку".into());
        }
        return Ok(());
    }
    let write = matches!(
        a.cmd.as_str(),
        "move"
            | "rename"
            | "delete"
            | "append"
            | "prepend"
            | "property:set"
            | "property:remove"
            | "property:move"
            | "property:move-field"
            | "property:append"
            | "property:rename"
            | "property:convert"
    ) || (a.cmd == "task"
        && ["toggle", "done", "todo", "status", "confirm"]
            .iter()
            .any(|k| a.has(k)));
    let default = write
        || a.cmd == "task"
        || matches!(
            a.cmd.as_str(),
            "file"
                | "publish:open"
                | "publish:add"
                | "publish:remove"
                | "read"
                | "outline"
                | "links"
                | "backlinks"
                | "wordcount"
                | "property:read"
                | "history"
                | "history:read"
                | "template:insert"
                | "sync:open"
                | "sync:history"
                | "sync:read"
                | "sync:restore"
                | "diff"
                | "base:views"
                | "base:query"
                | "base:create"
        );
    let explicit =
        matches!(a.cmd.as_str(), "tags" | "aliases" | "properties" | "tasks") && a.has("active");
    if explicit && (a.has("path") || a.has("file") || a.has("canvas")) {
        return Err("Выберите active, daily, file, path или canvas".into());
    }
    if (!default && !explicit)
        || a.has("path")
        || a.has("file")
        || (a.cmd == "task" && a.has("ref"))
        || (a.cmd == "sync:open" && a.has("deleted"))
    {
        return Ok(());
    }
    let (path, view) = match super::cli_open::window_state(root, false)? {
        Reply::Closed if a.cmd == "template:insert" => {
            return Err("Для вставки у курсора откройте редактор или укажите file либо path для записи в файл".into());
        }
        Reply::Closed if write => {
            return Err("Нет активного окна. Укажите file или path для записи".into());
        }
        Reply::Closed if live => {
            return Err("Активное окно закрыто. Укажите --vault и документ".into());
        }
        Reply::Closed => saved_document(reader)?,
        Reply::Selected { path, view } => (path, view),
        Reply::Unavailable | Reply::Tabs { .. } => {
            return Err("Нет активного документа в выбранном окне. Укажите file или path".into());
        }
    };
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let valid = match a.cmd.as_str() {
        "file" | "move" | "rename" => true,
        "read" | "history" | "history:read" | "diff" => {
            matches!(ext.as_str(), "md" | "base" | "canvas")
        }
        "base:views" | "base:query" | "base:create" => ext == "base",
        "tags" => matches!(ext.as_str(), "md" | "canvas"),
        _ => ext == "md",
    };
    if !valid {
        return Err("Активная вкладка не подходит для команды. Укажите file или path".into());
    }
    if matches!(a.cmd.as_str(), "base:query" | "base:create")
        && !a.has("view")
        && !a.has("index")
        && let Some(view) = view
    {
        a.params.insert("index".into(), view.to_string());
    }
    a.params.insert("path".into(), path);
    Ok(())
}

pub(super) fn run(
    root: &std::path::Path,
    a: &Args,
    r: &VaultReader,
    out: &mut Output<'_>,
) -> Result<()> {
    if matches!(a.cmd.as_str(), "tabs" | "workspace") && !a.has("name") {
        match super::cli_open::window_state(root, true)? {
            Reply::Tabs { area, rows } => return print_tabs(a, out, &rows, Some(area)),
            Reply::Closed => {}
            _ => return Err("Не удалось получить текущую раскладку окна".into()),
        }
    }
    let layouts = r.local_layouts()?;
    if matches!(a.cmd.as_str(), "workspaces" | "recents") {
        let names: Vec<_> = if a.cmd == "workspaces" {
            layouts.named.keys().collect()
        } else {
            layouts.recent.iter().collect()
        };
        for name in &names {
            if a.has("ids") {
                let id = crate::cli_commands::layout_command_id(&layouts, name);
                out.row(&format!("{id}\t{name}"), || json!({"id":id,"name":name}))?;
            } else {
                out.row(name, || json!(name))?;
            }
        }
        return out.finish(names.len());
    }
    let source = match a.get("name") {
        Some(name) => Some(
            layouts
                .named
                .get(name)
                .ok_or("Рабочее пространство не найдено")?,
        ),
        None => layouts.last.as_ref(),
    };
    let rows = source.map(tabs).unwrap_or_default();
    let active_area = source.map(|data| format!("group-{}", data.active_group()));
    print_tabs(a, out, &rows, active_area)
}

fn print_tabs(
    a: &Args,
    out: &mut Output<'_>,
    rows: &[Tab],
    active_area: Option<String>,
) -> Result<()> {
    let tree = a.cmd == "workspace";
    let mut last = "";
    let mut printed_area = "";
    let mut count = 0;
    let mut position = 0;
    for (index, t) in rows.iter().enumerate() {
        let new_area = last != t.area;
        position = if new_area { 1usize } else { position + 1 };
        last = &t.area;
        let active = active_area.as_ref() == Some(&t.area) && t.details["selected"] == true;
        if a.get("area").is_some_and(|key| key != t.area)
            || a.get("type").is_some_and(|kind| kind != t.kind)
            || a.has("active") && !active
            || a.has("selected") && t.details["selected"] != true
            || a.has("pinned") && t.details["pinned"] != true
        {
            continue;
        }
        count += 1;
        if out.total {
            continue;
        }
        let id = index + 1;
        let mut line = String::new();
        if tree {
            if printed_area != t.area {
                printed_area = &t.area;
                line.push_str(&format!("{}\n", t.area));
            }
            line.push_str("  ");
        } else {
            line.push_str(&format!("{}\t", t.area));
        }
        if a.has("ids") {
            line.push_str(&format!("{id}\t"));
        }
        line.push_str(&t.kind);
        if let Some(path) = &t.path {
            line.push('\t');
            line.push_str(path);
        }
        out.row(&line, || {
            let mut item = t.details.clone();
            item["area"] = json!(t.area);
            item["position"] = json!(position);
            item["active"] = json!(active);
            item["type"] = json!(t.kind);
            item["path"] = json!(t.path);
            if a.has("ids") {
                item["id"] = json!(id);
            }
            item
        })?;
    }
    out.finish(count)
}

pub(super) fn snippets(a: &Args, r: &VaultReader, out: &mut Output<'_>) -> Result<()> {
    if matches!(a.cmd.as_str(), "snippets" | "snippets:enabled") {
        let settings = r.saved_appearance()?;
        let mut count = 0;
        if let Some(set) = settings.css_snippets.as_ref() {
            for (index, (name, enabled, bytes)) in set.rows().enumerate() {
                if enabled || a.cmd == "snippets" {
                    out.row(
                        name,
                        || json!({"name":name,"index":index,"enabled":enabled,"bytes":bytes}),
                    )?;
                    count += 1;
                }
            }
        }
        return out.finish(count);
    }
    let name = a.get("name").ok_or("Укажите имя CSS-фрагмента")?;
    use vault::SnippetChange;
    let (action, plan) = match a.cmd.as_str() {
        "snippet:enable" => ("Включить", SnippetChange::review(r, name, true)?),
        "snippet:disable" => ("Отключить", SnippetChange::review(r, name, false)?),
        "snippet:earlier" => (
            "Переместить выше",
            SnippetChange::move_review(r, name, true)?,
        ),
        "snippet:later" => (
            "Переместить ниже",
            SnippetChange::move_review(r, name, false)?,
        ),
        _ => return Err("Неизвестная команда CSS".into()),
    };
    let (from, to, enabled) = plan.positions();
    let changes = plan.changes();
    let mut report = json!({"name":name,"enabled":enabled,"scope":"application","applied":false,
        "command":a.cmd,"fromIndex":from,"toIndex":to,"changes":changes});
    let message = if let Some(token) = a.get("confirm") {
        plan.apply(r, token)?;
        report["applied"] = json!(true);
        format!(
            "Сохранено в общем профиле. Окна с тем же набором CSS обновятся автоматически. Фрагмент {name}"
        )
    } else {
        report["confirm"] = json!(plan.token());
        let position = if from == to {
            String::new()
        } else {
            format!(" · {} → {}", from + 1, to + 1)
        };
        let mut lines = vec![format!("{action} «{name}»{position} для всех хранилищ.")];
        if changes.is_empty() {
            lines.push("Цвета и стили не изменятся.".into());
        }
        for item in &changes {
            let mode = if item["mode"] == "light" {
                "Светлая"
            } else {
                "Тёмная"
            };
            lines.push(format!(
                "{mode} · {}  {} → {}",
                item["variable"].as_str().unwrap_or_default(),
                item["before"].as_str().unwrap_or("по умолчанию"),
                item["after"].as_str().unwrap_or("по умолчанию")
            ));
        }
        lines.push(format!(
            "Для записи повторите команду с confirm={}",
            plan.token()
        ));
        lines.join("\n")
    };
    let text = if out.json {
        report.to_string()
    } else {
        message
    };
    out.write(&format!("{text}\n"))
}
