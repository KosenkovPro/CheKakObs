use super::*;
use hotkeys::{Binding, Change};

fn describe(d: &Desk, binding: &Binding, title: String, keys: &[&str], custom: bool) -> Value {
    let (kind, id) = binding.identity();
    let defaults = if let Binding::Command(c) = binding {
        c.defaults
    } else {
        &[][..]
    };
    let Some(token) = binding.token(&d.workspace, keys, custom) else {
        return Value::Null;
    };
    let module = binding.module(&d.workspace);
    let review =
        hotkeys::ResetReview::for_binding(binding, &d.workspace, &d.layouts, d.appearance.language);
    let import_ids = if let Binding::Command(c) = binding {
        hotkeys::import::import_ids(c.id)
    } else {
        Vec::new()
    };
    json!({"kind":kind,"id":id,"importIds":import_ids,"title":title,
        "editable":binding.editable(&d.workspace),"resetReview":review.as_ref().map(hotkeys::ResetReview::snapshot),
        "modules":binding.modules(&d.workspace).into_iter().flatten().map(|m|m.setting()).collect::<Vec<_>>(),
        "module":module.map(|m|m.setting()),"moduleDisabled":module.is_some_and(|m|!m.active(&d.workspace)),"keys":keys,"displayKeys":keys.iter().map(|key|hotkeys::display_chord(key)).collect::<Vec<_>>(),"custom":custom,"defaults":defaults,
        "displayDefaults":defaults.iter().map(|key|hotkeys::display_chord(key)).collect::<Vec<_>>(),"token":token})
}

pub(super) fn page(d: &Desk, args: &Value, offset: usize, limit: usize) -> Reply {
    let query = args["filter"].as_str().unwrap_or("").trim().to_lowercase();
    let conflicts = hotkeys::conflicts(&d.workspace, &d.layouts);
    let chord = args["chord"].as_str().map(hotkeys::lookup_chord);
    let matches = hotkeys::shortcut_rows(&d.layouts, &d.workspace, d.appearance.language)
        .filter(|(binding, _, keys, custom)| {
            hotkeys::shortcut_in_scope(
                binding
                    .module(&d.workspace)
                    .is_some_and(|m| !m.active(&d.workspace)),
                args["category"].as_str().unwrap_or("all"),
                chord.as_deref(),
                keys,
                *custom,
                &conflicts,
            )
        })
        .filter(|(binding, title, keys, _)| {
            hotkeys::shortcut_matches(
                &d.workspace,
                binding,
                title,
                keys,
                d.appearance.language,
                &query,
            )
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
            .map(|(binding, title, keys, custom)| {
                let mut row = describe(d, &binding, title, &keys, custom);
                if row.is_object() {
                    row["conflictKeys"] = json!(
                        keys.iter()
                            .copied()
                            .filter(|key| conflicts.contains(key))
                            .collect::<Vec<_>>()
                    );
                }
                row
            }),
    )?;
    let chord_info = chord.as_deref().map(|key| {
        let state = hotkeys::usage(&d.workspace, &d.layouts, key);
        json!({"key":key,"display":hotkeys::display_chord(key),"state":state})
    });
    Ok(
        json!({"items":items,"total":total,"nextOffset":next,"chordInfo":chord_info,"conflictCount":conflicts.len()}),
    )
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
    let reassign = args["operation"] == "resetTransfer";
    if reassign {
        if args["reviewed"] != true
            || !args["resetToken"].is_string()
            || args.get("chord").is_some()
        {
            return Err(
                "Review the default hotkeys and all owners, then supply resetToken and reviewed=true without chord",
            );
        }
    } else if args.get("resetToken").is_some() || args.get("reviewed").is_some() {
        return Err("Supply resetToken and reviewed only for resetTransfer");
    }
    let token = args["token"].as_str().ok_or("Expected binding token")?;
    if transfer != args.get("sourceToken").is_some() {
        return Err("Supply sourceToken only for transfer");
    }
    let (binding, change) = {
        let (binding, _, keys, _) =
            hotkeys::shortcut_rows(&d.layouts, &d.workspace, d.appearance.language)
                .find(|(binding, _, keys, custom)| {
                    binding.token(&d.workspace, keys, *custom).as_deref() == Some(token)
                })
                .ok_or("Unknown or changed binding. Read desktop_shortcuts again.")?;
        if !binding.editable(&d.workspace) {
            return Err("Enable Workspaces before changing its hotkeys");
        }
        let change = match (args["operation"].as_str(), args["chord"].as_str()) {
            (Some("add" | "transfer"), Some(text)) => {
                Change::Add(hotkeys::parse_chord(text).ok_or(
                    "Invalid chord. Use canonical Ctrl+Alt+Shift order and uppercase letters.",
                )?)
            }
            (Some("remove"), Some(text)) if keys.contains(&text) => Change::Remove(text.into()),
            (Some("remove"), Some(_)) => return Err("Chord not assigned"),
            (Some("reset" | "resetTransfer"), None) if args.get("chord").is_none() => Change::Reset,
            _ => return Err("Specify chord only for add, transfer or remove"),
        };
        (binding, change)
    };
    if reassign {
        d.reassign_defaults(
            &binding,
            args["resetToken"].as_str().unwrap_or_default(),
            cx,
        )
        .map_err(|_| "Reset rejected. Refresh desktop_shortcuts and review the current owners.")?;
    } else if transfer {
        let Change::Add(chord) = change else {
            return Err("Specify chord");
        };
        let plan = d.shortcut_transfer(&binding, &chord).ok_or(
            "Transfer requires a single different owner in the same settings file and an assignable chord",
        )?;
        if plan.source_token != args["sourceToken"] || plan.target_token != args["token"] {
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
    Ok(describe(d, &binding, title, &keys, custom))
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
    let mut mappings = std::collections::BTreeMap::new();
    if let Some(raw) = args.get("mappings") {
        let pairs = raw
            .as_array()
            .filter(|v| v.len() <= 512)
            .ok_or("Expected up to 512 mappings")?;
        for entry in pairs {
            if entry.as_object().is_none_or(|obj| obj.len() != 2) {
                return Err("Expected sourceId and command");
            }
            let id = entry["sourceId"].as_str().ok_or("Expected sourceId")?;
            let command = entry["command"].as_str().ok_or("Expected command")?;
            if mappings.insert(id.to_owned(), command.to_owned()).is_some() {
                return Err("Duplicate mapping");
            }
        }
    }
    let mut omitted = std::collections::BTreeMap::new();
    if let Some(raw) = args.get("omit") {
        for entry in raw
            .as_array()
            .filter(|v| v.len() <= 2048)
            .ok_or("Expected up to 2048 omissions")?
        {
            if entry.as_object().is_none_or(|obj| obj.len() != 2) {
                return Err("Expected sourceId and chord");
            }
            let id = entry["sourceId"].as_str().ok_or("Expected sourceId")?;
            let chord = entry["chord"].as_str().ok_or("Expected chord")?;
            if !omitted
                .entry(id.to_owned())
                .or_insert_with(std::collections::BTreeSet::new)
                .insert(chord.to_owned())
            {
                return Err("Duplicate shortcut omission");
            }
        }
    }
    let plan = hotkeys::import::Plan::mapped(d, source, merge, only.as_ref(), &mappings, &omitted)?;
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
    let rows = plan
        .rows
        .iter()
        .skip(offset)
        .take(limit)
        .map(|r| plan.describe_row(r, d));
    let (items, next) = record_page(args, offset, total, rows)?;
    Ok(
        json!({"token":plan.token,"changes":plan.count(),"mode":if merge{"merge"}else{"replace"},"selectedCount":plan.selected.len(),"conflictCount":plan.conflict_count(),"clearedCount":plan.cleared_count(),"total":total,"nextOffset":next,"items":items}),
    )
}
