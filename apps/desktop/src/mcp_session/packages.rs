//! Metadata and declarative commands only. No path access or extension execution.
use super::*;
use vault::extensions::{Installed, Manifest, Package};

pub(super) fn handle(
    d: &mut Desk,
    name: &str,
    a: &Value,
    w: &Window,
    cx: &mut Context<Desk>,
) -> Reply {
    let save = name == "desktop_extension_control";
    let op = a["operation"]
        .as_str()
        .ok_or("Specify an extension operation")?;
    let fields = match op {
        "view" if !save => &[][..],
        "closeView" | "clearActivity" | "detachView" | "dockView" if save => &[][..],
        "inspect" if !save => &["source"][..],
        "list" if !save => &["offset", "limit", "itemOffset", "token"][..],
        "import" => &["source"][..],
        "update" => &["id", "source"][..],
        "enable" | "disable" | "remove" => &["id"][..],
        _ => return Err("Unsupported extension operation"),
    };
    if !a.as_object().is_some_and(|obj| {
        obj.keys().all(|key| {
            key == "operation"
                || fields.contains(&key.as_str())
                || save && matches!(key.as_str(), "reviewed" | "token")
        })
    }) {
        return Err("Unexpected field for this extension operation");
    }
    if op == "view" {
        return Ok(d.package_view_state(cx));
    }
    if matches!(
        op,
        "closeView" | "clearActivity" | "detachView" | "dockView"
    ) {
        return d.package_view_control(op, a, w, cx);
    }
    let source = || a["source"].as_str().ok_or("Supply JSON text, not a path");
    if op == "inspect" {
        let manifest = Manifest::inspect_bytes(source()?.as_bytes())
            .map_err(|_| "Invalid manifest fields or size exceeds 64 KiB")?;
        return Ok(
            json!({"manifest":manifest,"warnings":manifest.warnings_for(d.appearance.language),"executable":false}),
        );
    }

    let packs = &d.workspace.extensions;
    let token = digest_hex(
        &json!([
            format!("{:p}", Arc::as_ptr(&d.vault_session)),
            op,
            a["id"],
            a["source"],
            packs.iter().map(Installed::key).collect::<Vec<_>>(),
            d.workspace
                .hotkeys
                .iter()
                .filter(|(k, _)| k.starts_with("package:"))
                .collect::<Vec<_>>(),
            d.workspace.pinned_commands,
            d.workspace.recent_commands
        ])
        .to_string(),
    );
    if op == "list" {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        if offset > packs.len()
            || ((offset != 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
                && a["token"] != token)
        {
            return Err("Refresh desktop_extensions list from offset zero");
        }
        let rows = packs.iter().skip(offset).take(limit).map(|p| json!(p));
        let (items, next) = record_page(a, offset, packs.len(), rows)?;
        return Ok(json!({
            "items":items,"nextOffset":next,"total":packs.len(),"token":token,
            "storeUrl":crate::STORE_URL,
            "capabilities":{
                "packageApi":1,"javascript":false,"obsidianManifest":"metadataOnly",
                "actions":["search","open","outline","backlinks","outgoing","properties","localGraph","quickSwitcher","bookmarks","calendar","footnotes","globalGraph","allProperties","tags","view"],
                "customViews":true,"eventHandlers":true,"eventHandlerKinds":["activity","counter"],"scriptHandlers":false,
                "view":{"host":"main","detachable":true,"widgets":["text","note","activeView","workspace","metrics","selection","saveState","actions","activity","counter"],
                    "events":["activeNote","activeViewChanged","layoutChanged","documentChanged","selectionChanged","saveStateChanged","revisionChanged","conflictChanged","modeChanged","themeChanged","tabsChanged","vaultCreate","vaultModify","vaultRename","vaultDelete"],
                    "historyLimit":32,"automaticActions":false}
            }
        }));
    }

    let mut next = d.workspace.clone();
    let mut update = None;
    let (package, before, after) = if op == "update" {
        let index = packs
            .iter()
            .position(|p| a["id"] == p.package.id)
            .ok_or("Package not installed. Refresh desktop_extensions list")?;
        let package = Package::from_bytes(source()?.as_bytes())
            .map_err(|_| "Invalid API 1 command package or size exceeds 64 KiB")?;
        update = Some(
            crate::extensions::replace_package(&mut next, index, package.clone())
                .map_err(|_| "Choose a newer version of the same package ID")?,
        );
        (package, Some(packs[index].enabled), Some(false))
    } else if op == "import" {
        let package = Package::from_bytes(source()?.as_bytes())
            .map_err(|_| "Invalid API 1 command package or size exceeds 64 KiB")?;
        next.extensions.push(Installed {
            package: package.clone(),
            enabled: false,
        });
        (package, None, Some(false))
    } else {
        let index = packs
            .iter()
            .position(|p| a["id"] == p.package.id)
            .ok_or("Package not installed. Refresh desktop_extensions list")?;
        let current = &packs[index];
        let after = if op == "remove" {
            crate::extensions::remove_package(&mut next, index);
            None
        } else {
            let enabled = op == "enable";
            next.extensions[index].enabled = enabled;
            Some(enabled)
        };
        (current.package.clone(), Some(current.enabled), after)
    };
    vault::extensions::validate(&next.extensions)
        .map_err(|_| "Duplicate package ID, invalid command or package limit reached")?;
    let changed = update.is_some() || before != after;
    if !save {
        let bindings = package
            .commands
            .iter()
            .map(|command| command.id.as_str())
            .chain(
                update
                    .iter()
                    .flat_map(|u| u.removed.iter().map(String::as_str)),
            )
            .map(|command| {
                let id = format!("package:{}:{command}", package.id);
                let cleared =
                    op == "remove" || update.as_ref().is_some_and(|u| u.clears_binding(command));
                let keys = d
                    .workspace
                    .hotkeys
                    .get(&id)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                json!({"command":command,"id":id,"keys":keys,"cleared":cleared,
                "pinIndex":d.workspace.pinned_commands.iter().position(|k| k==&id),
                "recentIndex":d.workspace.recent_commands.iter().position(|k| k==&id)})
            })
            .collect::<Vec<_>>();
        return Ok(
            json!({"operation":op,"token":token,"package":package,"bindings":bindings,
            "update":update,"enabledBefore":before,"enabledAfter":after,"changed":changed}),
        );
    }
    if a["reviewed"] != true || a["token"] != token || !changed {
        return Err("Review a changed desktop_extensions preview with identical arguments first");
    }
    if d.mcp_background_busy() || d.mcp_dialog_open() || cx.has_active_drag() {
        return Err("Close settings and finish current operations first");
    }
    d.v.save_workspace(&d.workspace, &next)
        .map_err(|_| "Cannot save command packages")?;
    d.workspace = next;
    d.sync_package_view(cx);
    d.refresh_palette_pins(cx);
    cx.notify();
    Ok(json!({"saved":true,"id":package.id,"installed":after.is_some(),"enabled":after}))
}
