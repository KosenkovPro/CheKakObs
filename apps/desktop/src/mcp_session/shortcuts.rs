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
    let matches = hotkeys::shortcut_rows(&d.layouts, &d.workspace)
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
                || matches!(binding,Binding::Command(cmd) if cmd.id.to_lowercase().contains(&query))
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
    Ok(json!({"items":items,"total":total,"nextOffset":next}))
}

fn parse_chord(text: &str) -> Option<String> {
    let mut m = gpui::Modifiers::default();
    let mut parts = text.split('+');
    let key = parts.next_back()?;
    for part in parts {
        match part {
            "Ctrl" => m.control = true,
            "Alt" => m.alt = true,
            "Shift" => m.shift = true,
            _ => return None,
        }
    }
    let raw = match key {
        "←" => "left",
        "→" => "right",
        "↑" => "up",
        "↓" => "down",
        _ => key,
    };
    if raw.starts_with("F0") {
        return None;
    }
    hotkeys::named_chord(raw, m).filter(|s| s == text)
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
        let (binding, _, keys, _) = hotkeys::shortcut_rows(&d.layouts, &d.workspace)
            .find(|(binding, title, keys, custom)| {
                describe(binding, title.clone(), keys, *custom)["token"] == args["token"]
            })
            .ok_or("Unknown or changed binding. Read desktop_shortcuts again.")?;
        let change = match (args["operation"].as_str(), args["chord"].as_str()) {
            (Some("add" | "transfer"), Some(text)) => Change::Add(parse_chord(text).ok_or(
                "Invalid chord. Use canonical Ctrl+Alt+Shift order and uppercase letters.",
            )?),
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
        let source = hotkeys::shortcut_rows(&d.layouts, &d.workspace)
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
    let (_, title, keys, custom) = hotkeys::shortcut_rows(&d.layouts, &d.workspace)
        .find(|(b, _, _, _)| b == &binding)
        .ok_or("Binding no longer visible. Refresh desktop_shortcuts.")?;
    Ok(describe(&binding, title, &keys, custom))
}
