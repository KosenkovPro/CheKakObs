use super::*;
use std::path::PathBuf;
use vault::ThemeChange;

fn css_path(name: &str, path: Option<&str>) -> Result<PathBuf> {
    let path = match path {
        Some(file) => PathBuf::from(file),
        None if !name.contains(['/', '\\', ':']) && !name.starts_with('.') => {
            PathBuf::from(format!("{name}.css"))
        }
        _ => return Err("Укажите файл CSS через path".into()),
    };
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent.canonicalize().map_err(|e| e.to_string())?;
    if path
        .components()
        .chain(parent.components())
        .any(|part| part.as_os_str().eq_ignore_ascii_case(".obsidian"))
    {
        return Err("Выберите отдельную копию CSS вне .obsidian".into());
    }
    Ok(parent.join(path.file_name().ok_or("Укажите имя файла CSS")?))
}

pub(super) fn run(a: &Args, reader: &VaultReader, out: &mut Output<'_>) -> Result<()> {
    if matches!(a.cmd.as_str(), "theme" | "themes") {
        let saved = reader.saved_appearance()?;
        let themes = &saved.themes;
        if a.cmd == "themes" {
            for (name, version) in themes.entries() {
                let text = if a.has("versions") && !version.is_empty() {
                    format!("{name}\t{version}")
                } else {
                    name.into()
                };
                out.row(
                    &text,
                    || json!({"name":name, "version":version,"active":name == themes.active()}),
                )?;
            }
            return out.finish(themes.entries().len());
        }
        let name = a.get("name").unwrap_or(themes.active());
        let custom = name.is_empty() && !saved.theme_base().is_empty();
        let label = if custom {
            "Custom"
        } else if name.is_empty() {
            "Default"
        } else {
            name
        };
        let version = if name.is_empty() {
            ""
        } else {
            themes.version(name).ok_or("Тема не установлена")?
        };
        let info = if out.json {
            json!({"name":name, "label":label, "version":version, "active":name == themes.active(),
                "custom":custom, "scope":"application"})
            .to_string()
        } else if version.is_empty() {
            label.into()
        } else {
            format!("{label}\t{version}")
        };
        return out.write(&format!("{info}\n"));
    }

    let name = a.get("name").ok_or("Укажите название темы через name")?;
    let plan = match a.cmd.as_str() {
        "theme:set" => ThemeChange::select(reader, name)?,
        "theme:uninstall" => ThemeChange::remove(reader, name)?,
        "theme:install" => ThemeChange::install(
            reader,
            name,
            a.get("version").unwrap_or_default(),
            css_path(name, a.get("path"))?,
            a.has("enable"),
        )?,
        _ => return Err("Неизвестная команда темы".into()),
    };
    let catalog = plan.catalog_changes();
    let mut summary = String::new();
    if !out.json {
        for entry in &catalog {
            let action = match entry["action"].as_str() {
                Some("add") => "Добавить",
                Some("remove") => "Удалить",
                _ => "Заменить",
            };
            if entry["sourceBytes"].as_u64().unwrap_or_default() > 0 {
                summary.push_str(
                    "Исходный CSS темы с комментариями сохранится в локальном профиле.\n",
                );
            }
            let version = |key: &str| entry[key].as_str().filter(|v| !v.is_empty()).unwrap_or("—");
            summary.push_str(&format!(
                "{action} · {} · {} → {} · изменений стилей в теме: {}\n",
                entry["name"].as_str().unwrap_or_default(),
                version("beforeVersion"),
                version("afterVersion"),
                entry["changes"].as_array().map_or(0, Vec::len)
            ));
        }
    }
    let mut report = json!({"command":a.cmd, "scope":"application", "name":name,
        "catalogChanges":catalog, "active":plan.active(), "changed":plan.changed(), "changes":plan.changes(),
        "skippedRules":plan.skipped, "issues":plan.issues, "applied":false});
    let message = if let Some(token) = a.get("confirm") {
        plan.apply(reader, token)?;
        report["applied"] = json!(true);
        "Настройки темы сохранены для всех хранилищ".to_owned()
    } else {
        report["confirm"] = json!(plan.token());
        format!(
            "{} · {name} · все хранилища\n{summary}Изменений активных стилей: {}. Пропущено правил: {}. Замечаний: {}.\nconfirm={}",
            a.cmd,
            report["changes"].as_array().map_or(0, Vec::len),
            plan.skipped,
            plan.issues.len(),
            plan.token()
        )
    };
    if out.json {
        out.write(&report.to_string())?;
    } else {
        out.write(&message)?;
    }
    out.write("\n")
}
