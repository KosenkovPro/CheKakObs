use super::*;
use hotkeys::{Binding, Change};

fn describe(binding: &Binding, title: String, keys: &[&str], custom: bool) -> Value {
    let (kind, id, defaults) = match binding {
        Binding::Command(cmd) => ("command", cmd.id, cmd.defaults),
        Binding::Layout(name) => ("layout", name.as_str(), &[][..]),
    };
    let token = digest_hex(&json!([kind, id, keys, custom, defaults]).to_string());
    json!({"kind":kind,"id":id,"title":title,"keys":keys,"displayKeys":keys.iter().map(|key|hotkeys::display_chord(key)).collect::<Vec<_>>(),"custom":custom,"defaults":defaults,"token":token})
}

pub(super) fn page(d: &Desk, args: &Value, offset: usize, limit: usize) -> Reply {
    let query = args["filter"].as_str().unwrap_or("").to_lowercase();
    let matches = hotkeys::shortcut_rows(&d.layouts, &d.workspace, d.appearance.language)
        .filter(|(_, _, keys, custom)| {
            let category = match args["category"].as_str() {
                Some("assigned") => !keys.is_empty(),
                Some("unassigned") => keys.is_empty(),
                Some("custom") => *custom,
                _ => true,
            };
            category && args["chord"].as_str().is_none_or(|key| keys.contains(&key))
        })
        .filter(|(binding, title, keys, _)| {
            query.is_empty()
                || title.to_lowercase().contains(&query)
                || matches!(binding,Binding::Command(cmd) if cmd.id.to_lowercase().contains(&query) || cmd.title_in(d.appearance.language.other()).to_lowercase().contains(&query))
                || keys.iter().any(|key| key.to_lowercase().contains(&query))
        })
        .collect::<Vec<_>>();
    let total = matches.len();
    let (items, next) = record_page(
        args,
        offset,
        total,
        matches
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(binding, title, keys, custom)| describe(&binding, title, &keys, custom)),
    )?;
    let chord_info = args["chord"].as_str().map(|key| {
        let state = hotkeys::usage(&d.workspace, &d.layouts, key);
        json!({"key":key,"display":hotkeys::display_chord(key),"state":state})
    });
    Ok(json!({"items":items,"total":total,"nextOffset":next,"chordInfo":chord_info}))
}

pub(super) fn apply(d: &mut Desk, args: &Value, cx: &mut Context<Desk>) -> Reply {
    if d.picker.is_some()
        || d.review.is_some()
        || d.move_progress.is_some()
        || d.recovery_in_progress()
    {
        return Err("Resolve the current dialog or pending operation first");
    }
    let transfer = args["operation"] == "transfer";
    if transfer != args.get("sourceToken").is_some() {
        return Err("Supply sourceToken only for transfer");
    }
    let (binding, change) = {
        let (binding, _, keys, _) =
            hotkeys::shortcut_rows(&d.layouts, &d.workspace, d.appearance.language)
                .find(|(binding, title, keys, custom)| {
                    describe(binding, title.clone(), keys, *custom)["token"] == args["token"]
                })
                .ok_or("Unknown or changed binding. Read desktop_shortcuts again.")?;
        let change = match (args["operation"].as_str(), args["chord"].as_str()) {
            (Some("add" | "transfer"), Some(text)) => {
                Change::Add(hotkeys::parse_chord(text).ok_or(
                    "Invalid chord. Use canonical Ctrl+Alt+Shift order and uppercase letters.",
                )?)
            }
            (Some("remove"), Some(text)) if keys.contains(&text) => Change::Remove(text.into()),
            (Some("remove"), Some(_)) => return Err("Chord not assigned"),
            (Some("reset"), None) => Change::Reset,
            _ => return Err("Specify chord only for add, transfer or remove"),
        };
        (binding, change)
    };
    if transfer {
        let Change::Add(chord) = change else {
            return Err("Specify chord");
        };
        let plan = d.shortcut_transfer(&binding, &chord).ok_or(
            "Transfer requires a single different owner of the same kind and an assignable chord",
        )?;
        let source = hotkeys::shortcut_rows(&d.layouts, &d.workspace, d.appearance.language)
            .find(|(b, _, _, _)| b == &plan.source)
            .map(|(b, t, k, c)| describe(&b, t, &k, c))
            .ok_or("Shortcut owner unavailable")?;
        if source["token"] != args["sourceToken"] {
            return Err("Shortcut owner changed. Refresh desktop_shortcuts.");
        }
        d.transfer_shortcut(&plan, cx)
            .map_err(|_| "Transfer rejected. Refresh desktop_shortcuts.")?;
    } else {
        d.bind_shortcut(binding.clone(), change, cx).map_err(
            |_| "Shortcut rejected. Check reserved keys, conflicts and concurrent changes.",
        )?;
    }
    let (_, title, keys, custom) =
        hotkeys::shortcut_rows(&d.layouts, &d.workspace, d.appearance.language)
            .find(|(b, _, _, _)| b == &binding)
            .ok_or("Binding no longer visible. Refresh desktop_shortcuts.")?;
    Ok(describe(&binding, title, &keys, custom))
}

pub(super) fn import(
    d: &mut Desk,
    name: &str,
    args: &Value,
    offset: usize,
    limit: usize,
    cx: &mut Context<Desk>,
) -> Reply {
    let source = args["source"].as_str().ok_or("Supply hotkeys.json text")?;
    let merge = match args.get("mode").map(Value::as_str) {
        None | Some(Some("replace")) => false,
        Some(Some("merge")) => true,
        _ => return Err("Use replace or merge"),
    };
    let only = if let Some(ids) = args.get("only") {
        let mut selected = std::collections::BTreeSet::new();
        for id in ids.as_array().ok_or("Expected source IDs")? {
            if !selected.insert(id.as_str().ok_or("Invalid source ID")?.to_owned()) {
                return Err("Duplicate source ID");
            }
        }
        Some(selected)
    } else {
        None
    };
    let plan = hotkeys::import::Plan::build(d, source, merge, only.as_ref())?;
    if name == "desktop_import_shortcuts" {
        if args["reviewed"] != true || args["token"] != plan.token {
            return Err("Review the current desktop_preview_shortcuts plan first");
        }
        let applied = plan.commit(d, source, cx)?;
        return Ok(json!({"applied":applied}));
    }
    let total = plan.rows.len();
    if offset > total {
        return Err("Invalid offset");
    }
    if (offset > 0 || args.get("itemOffset").is_some() || args.get("token").is_some())
        && args["token"] != plan.token
    {
        return Err("Refresh the shortcut preview");
    }
    let rows=plan.rows.iter().skip(offset).take(limit).map(|r|{
        let conflicts=r.conflicts.iter().map(|c|{
            let (kind,id)=match &c.owner{
                Binding::Command(cmd)=>("command",cmd.id),
                Binding::Layout(name)=>("layout",name.as_str()),
            };
            json!({"chord":c.chord,"kind":kind,"id":id,"proposed":c.proposed})
        }).collect::<Vec<_>>();
        let supported=matches!(r.status,"change"|"unchanged"|"conflict"|"excluded");
        json!({
            "sourceId":r.source,"command":r.command.map(|c|c.id),"title":r.command.map(|c|c.title_in(d.appearance.language)),
            "selectable":supported,"selected":plan.selected.contains(&r.source),"conflicts":conflicts,
            "status":r.status,"before":r.before,"after":supported.then_some(&r.after)
        })
    });
    let (items, next) = record_page(args, offset, total, rows)?;
    Ok(
        json!({"token":plan.token,"changes":plan.count(),"mode":if merge{"merge"}else{"replace"},"selectedCount":plan.selected.len(),"conflictCount":plan.conflict_count(),"clearedCount":plan.cleared_count(),"total":total,"nextOffset":next,"items":items}),
    )
}
