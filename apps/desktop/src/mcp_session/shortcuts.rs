use super::*;
use hotkeys::{Binding, Change};

fn describe(binding: &Binding, title: String, keys: &[&str], custom: bool) -> Value {
    let (kind, id, defaults) = match binding {
        Binding::Command(cmd) => ("command", cmd.id, cmd.defaults),
        Binding::Layout(name) => ("layout", name.as_str(), &[][..]),
    };
    let token = digest_hex(&json!([kind, id, keys, custom, defaults]).to_string());
    json!({"kind":kind,"id":id,"title":title,"keys":keys,"custom":custom,"defaults":defaults,"token":token})
}

pub(super) fn page(d: &Desk, args: &Value, offset: usize, limit: usize) -> Reply {
    let query = args["filter"].as_str().unwrap_or("").to_lowercase();
    let matches = hotkeys::shortcut_rows(&d.layouts, &d.workspace)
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
    let (binding, change) = {
        let (binding, _, keys, _) = hotkeys::shortcut_rows(&d.layouts, &d.workspace)
            .find(|(binding, title, keys, custom)| {
                describe(binding, title.clone(), keys, *custom)["token"] == args["token"]
            })
            .ok_or("Unknown or changed binding. Read desktop_shortcuts again.")?;
        let change = match (args["operation"].as_str(), args["chord"].as_str()) {
            (Some("add"), Some(text)) => Change::Add(parse_chord(text).ok_or(
                "Invalid chord. Use canonical Ctrl+Alt+Shift order and uppercase letters.",
            )?),
            (Some("remove"), Some(text)) => Change::Remove(
                keys.iter()
                    .position(|key| *key == text)
                    .ok_or("Chord not assigned")?,
            ),
            (Some("reset"), None) => Change::Reset,
            _ => return Err("Specify chord only for add or remove"),
        };
        (binding, change)
    };
    d.bind_shortcut(binding.clone(), change, cx)
        .map_err(|_| "Shortcut rejected. Check reserved keys, conflicts and concurrent changes.")?;
    let (_, title, keys, custom) = hotkeys::shortcut_rows(&d.layouts, &d.workspace)
        .find(|(b, _, _, _)| b == &binding)
        .ok_or("Binding no longer visible. Refresh desktop_shortcuts.")?;
    Ok(describe(&binding, title, &keys, custom))
}
