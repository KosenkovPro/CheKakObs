use super::*;

fn workspace_token(desk: &Desk, name: &str) -> Option<String> {
    let layout = desk.layouts.named.get(name)?;
    let session = format!("{:p}", std::sync::Arc::as_ptr(&desk.vault_session));
    let snapshot = serde_json::to_string(&(session, name, layout)).ok()?;
    Some(digest_hex(&snapshot))
}

pub(crate) fn resolve_command(
    desk: &Desk,
    args: &Value,
    view: hotkeys::CommandView,
    available: impl Fn(&Cmd) -> bool,
) -> Result<Cmd, &'static str> {
    if args.get("ribbonToken").is_some()
        && (args.get("view").is_some() || args.get("workspaceToken").is_some())
    {
        return Err("Ribbon buttons belong to the main window. Omit view and workspaceToken");
    }
    let id = args["id"].as_str().ok_or("Missing command ID")?;
    let builtin = hotkeys::import::builtin(id);
    // Always check the contextual state of the canonical action, including
    // when the caller uses its imported command ID.
    if builtin.is_some_and(|command| command.id != id)
        && (args.get("ribbonToken").is_some() || args.get("tabMenuToken").is_some())
    {
        return Err("Use the exact command ID from the ribbon or tab menu");
    }
    let id = builtin.map_or(id, |command| command.id);
    let cmd = if let Some(c) = builtin {
        if args.get("workspaceToken").is_some() {
            return Err("Unexpected workspace token");
        }
        c.action()
    } else {
        let stale =
            "Workspace changed or unavailable. Refresh desktop_commands with includeWorkspaces.";
        let token = args["workspaceToken"].as_str().ok_or(stale)?;
        let name = desk
            .layouts
            .named
            .keys()
            .find(|n| hotkeys::layout_command_id(&desk.layouts, n) == id)
            .ok_or(stale)?;
        if !desk.can_switch_layout(name) || workspace_token(desk, name).as_deref() != Some(token) {
            return Err(stale);
        }
        Cmd::LoadLayout(name.clone())
    };
    if !available(&cmd) {
        return Err("Unknown or unavailable command");
    }
    view.check(id, args)?;
    Ok(cmd)
}

pub(crate) fn command_page(
    desk: &Desk,
    args: &Value,
    view: hotkeys::CommandView,
    available: impl Fn(&Cmd) -> bool,
) -> Value {
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(25) as usize;
    let raw = args["filter"].as_str().unwrap_or("");
    let lang = desk.appearance.language;
    let prefs = &desk.workspace;
    let include = args["includeWorkspaces"] == true;
    let rows = if !include && raw.trim().is_empty() {
        hotkeys::COMMANDS
            .iter()
            .map(|c| c.action())
            .filter(&available)
            .collect::<Vec<_>>()
    } else {
        hotkeys::palette_rows(prefs, lang, &desk.layouts, include, view, raw, |cmd| {
            !matches!(cmd, Cmd::Extension(..)) && available(cmd)
        })
        .into_iter()
        .map(|(_, cmd)| cmd)
        .collect()
    };
    let conflicts = hotkeys::conflicts(prefs, &desk.layouts);
    let entries = rows.iter().skip(offset).take(limit).map(|cmd| {
        if let Cmd::LoadLayout(name) = cmd {
            let id = hotkeys::layout_command_id(&desk.layouts,name);
            let keys = desk.layouts.shortcuts.get(name).map(Vec::as_slice).unwrap_or_default();
            return json!({"id":id, "module":cmd.owner_module(prefs).map(|m|m.setting()),"modules":["workspaces"], "workspaceName":name, "workspaceToken":workspace_token(desk,name),
                "title":format!("{} «{name}»",lang.text("Раскладка · Открыть","Open workspace")),
                "keys":keys,"displayKeys":hotkeys::display_keys(keys),
                "conflictKeys":keys.iter().filter(|k|conflicts.contains(k.as_str())).collect::<Vec<_>>(),
                "pinIndex":prefs.pinned_commands.iter().position(|key|key==&id),
                "recentIndex":prefs.recent_commands.iter().position(|key|key==&id),
                "customized":desk.layouts.shortcuts.contains_key(name)});
        }
        let c = hotkeys::Command::lookup(cmd).expect("built-in palette command");
        let keys = c.keys(prefs);
        let mut item = json!({"id":c.id,"title":c.view_title(lang, view),"keys":keys,
            "displayKeys":hotkeys::display_keys(&keys),
            "conflictKeys":keys.iter().copied().filter(|k|conflicts.contains(k)).collect::<Vec<_>>(),
            "pinIndex":prefs.pinned_commands.iter().position(|id| id == c.id),
            "recentIndex":prefs.recent_commands.iter().position(|id| id == c.id),
            "customized":prefs.hotkeys.contains_key(c.id)});
        item["module"] = json!(cmd.owner_module(prefs).map(|m|m.setting()));
        item["modules"]=json!(cmd.modules(prefs).into_iter().flatten().map(|m|m.setting()).collect::<Vec<_>>());
        item["importIds"] = json!(hotkeys::import::import_ids(c.id));
        if matches!(cmd, Cmd::Store) {
            item["externalUrl"] = json!(crate::STORE_URL);
        }
        if let Some(action) = view.next(c.id) {
            item["nextAction"] = json!(action);
        }
        item
    }).collect::<Vec<_>>();
    json!({"commands":entries,"total":rows.len(),"nextOffset":(offset+limit<rows.len()).then_some(offset+limit)})
}
