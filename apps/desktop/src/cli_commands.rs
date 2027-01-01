//! Offline inventory only. No UI dispatch, extension execution or vault scan.
use super::{Args, Output, Result, VaultReader, json};
use vault::Workspace;

macro_rules! bind_actions {
    ($($tokens:tt)*) => {};
}
include!("command_catalog.rs");
include!("command_aliases.rs");

pub(super) fn launch_id(id: &str, reader: &VaultReader) -> Result<String> {
    if let Some(cmd) = builtin(id) {
        return Ok(cmd.id.to_owned());
    }
    if id.starts_with("layout:") || id.starts_with("workspace:") {
        let layouts = reader.local_layouts()?;
        if layouts
            .named
            .keys()
            .any(|name| layout_command_id(&layouts, name) == id)
        {
            return Ok(id.to_owned());
        }
    }
    Err("Неизвестный ID встроенной команды или раскладки".into())
}

pub(super) fn run(a: &Args, reader: &VaultReader, out: &mut Output<'_>) -> Result<()> {
    let single = a.cmd == "hotkey";
    let id = if single {
        let wanted = a.get("id").ok_or("Укажите id команды")?;
        Some(builtin(wanted).map_or(wanted, |cmd| cmd.id))
    } else {
        None
    };
    let prefix = a.get("filter").unwrap_or_default();
    let query = a.get("query").unwrap_or_default().to_lowercase();
    let language = reader.saved_appearance()?.language;
    let settings = reader.saved_workspace()?;
    let layouts = reader.local_layouts()?;
    let collisions = conflicts(&settings, &layouts);
    let chord = a.get("chord").map(lookup_chord);
    let category = if a.has("unassigned") {
        "unassigned"
    } else if a.has("conflicts") {
        "conflicts"
    } else if a.cmd == "hotkeys" && !a.has("all") && !a.has("custom") {
        "assigned"
    } else {
        "all"
    };
    if a.has("unassigned") && (a.has("conflicts") || a.has("chord")) {
        return Err("Для unassigned нельзя указать conflicts или chord".into());
    }
    let mut count = 0;
    for (binding, title, keys, custom) in shortcut_rows(&layouts, &settings, language) {
        let (kind, command, defaults) = match &binding {
            Binding::Command(c) => ("command", c.id.to_owned(), c.defaults),
            Binding::Layout(name) => ("layout", layout_command_id(&layouts, name), &[][..]),
            Binding::Package(key) => ("extension", key.clone(), &[][..]),
        };
        if id.is_some_and(|wanted| wanted != command)
            || (!command.starts_with(prefix)
                && !import_ids(&command).iter().any(|id| id.starts_with(prefix)))
            || (a.has("custom") && !custom)
            || !shortcut_in_scope(
                false,
                category,
                chord.as_deref(),
                &keys,
                custom,
                &collisions,
            )
        {
            continue;
        }
        let display = display_keys(&keys);
        if !query.is_empty()
            && !display.to_lowercase().contains(&query)
            && !matches_localized_chord(&keys, &query)
            && !command.to_lowercase().contains(&query)
            && !matches_source(&command, &query, false)
            && !title.to_lowercase().contains(&query)
            && !keys.iter().any(|key| key.to_lowercase().contains(&query))
            && !matches!(&binding, Binding::Command(c) if c.title.to_lowercase().contains(&query)
                || c.english.to_lowercase().contains(&query))
        {
            continue;
        }
        // Keep one physical row per result even for externally supplied labels.
        let field = |s: &str| s.replace(char::is_control, " ");
        let chords = if a.has("native") {
            field(&display)
        } else {
            field(&keys.join(" | "))
        };
        let text = if a.has("verbose") {
            format!(
                "{}\t{}\t{}\t{}",
                field(&command),
                field(&title),
                chords,
                if custom { "custom" } else { "default" }
            )
        } else if a.cmd == "commands" {
            field(&command)
        } else if single {
            chords
        } else {
            format!("{}\t{chords}", field(&command))
        };
        let launchable = kind != "extension";
        out.row(&text, || {
            let conflict_keys = keys.iter().copied().filter(|key| collisions.contains(key)).collect::<Vec<_>>();
            json!({"importIds":import_ids(&command),"conflictKeys":conflict_keys,"cliSupported":launchable, "reviewRequired":launchable.then(|| command_needs_review(&command)), "id":command,"kind":kind,"title":title,"keys":keys,
            "defaults":defaults,"custom":custom,"display":display})
        })?;
        count += 1;
    }
    if single && count == 0 {
        return Err("Команда не найдена".into());
    }
    out.finish(count)
}

pub(super) fn plugins(a: &Args, reader: &VaultReader, out: &mut Output<'_>) -> Result<()> {
    let kind = a.get("type");
    if !matches!(kind, None | Some("core" | "community")) {
        return Err("Укажите type=core или type=community".into());
    }
    let wanted = if a.cmd == "plugin" {
        Some(a.get("id").ok_or("Укажите id модуля или пакета")?)
    } else {
        None
    };
    let prefs = reader.saved_workspace()?;
    let mut rows = Vec::new();
    if kind != Some("community") {
        for (setting, import, enabled) in prefs.module_switches() {
            let id = import.unwrap_or(setting);
            if wanted.is_some_and(|v| v != id && v != setting) {
                continue;
            }
            rows.push((
                id,
                "core",
                enabled,
                env!("CARGO_PKG_VERSION"),
                json!({
                    "id": id, "type":"core", "setting":setting, "enabled":enabled,
                    "version":env!("CARGO_PKG_VERSION"), "importId": import
                }),
            ));
        }
    }
    if kind != Some("core") {
        for installed in &prefs.extensions {
            let p = &installed.package;
            if wanted.is_some_and(|v| v != p.id) {
                continue;
            }
            rows.push((
                p.id.as_str(),
                "community",
                installed.enabled,
                p.version.as_str(),
                json!({
                    "id":p.id, "type":"community", "enabled":installed.enabled, "name":p.name,
                    "version":p.version, "author":p.author, "api":p.api, "declarative":true,
                    "commands":p.commands.iter().map(|cmd| {
                        let owner = cmd.action.required_module();
                        let active = owner.is_none_or(|m| m.current(&prefs));
                        let key = cmd.binding_id(&p.id);
                        json!({
                            "id":cmd.id, "name":cmd.name, "bindingId":key,
                            "module":owner.map(|m| m.setting()), "moduleEnabled":active,
                            "enabledInProfile":installed.enabled && active,
                            "unavailableReason":if !installed.enabled { Some("packageDisabled") }
                                else if !active { Some("moduleDisabled") } else { None },
                            "hotkeys":prefs.hotkeys.get(&key).cloned().unwrap_or_default(),
                            "pinned":prefs.pinned_commands.contains(&key),
                        })
                    }).collect::<Vec<_>>()
                }),
            ));
        }
    }
    if wanted.is_some() {
        match rows.len() {
            0 => return Err("Модуль или пакет не найден".into()),
            1 => {}
            _ => return Err("ID неоднозначен. Укажите type=core или type=community".into()),
        }
    }
    let mut count = 0;
    for (id, kind, enabled, version, data) in rows {
        if a.cmd == "plugins:enabled" && !enabled {
            continue;
        }
        let line = if wanted.is_some() {
            format!("{id}\t{kind}\t{version}\t{enabled}")
        } else if a.has("versions") {
            format!("{id}\t{version}")
        } else {
            id.to_owned()
        };
        out.row(&line.replace(['\n', '\r'], " "), || data)?;
        count += 1;
    }
    out.finish(count)
}
