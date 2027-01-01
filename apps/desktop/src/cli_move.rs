use super::*;
use vault::{FileMove, MoveReview, UndoState};

fn rename_target(from: &str, name: &str) -> Result<String> {
    if name.contains(['/', '\\']) || name.starts_with('.') || name.trim() != name || name.is_empty()
    {
        return Err("Для rename укажите только новое имя. Для смены папки используйте move".into());
    }
    let folder = from.ends_with('/');
    let path = from.strip_suffix('/').unwrap_or(from);
    let prefix = path.rfind('/').map_or("", |i| &path[..=i]);
    let mut target = format!("{prefix}{name}");
    if folder {
        target.push('/');
    } else if let Some(ext) = Path::new(path).extension()
        && !Path::new(name)
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case(ext))
    {
        target.push('.');
        target.push_str(ext.to_str().ok_or("Недоступное расширение")?);
    }
    Ok(target)
}

fn batch_paths(a: &Args) -> Result<Vec<String>> {
    use std::io::Read;
    const MAX_BYTES: usize = 1024 * 1024;
    let mut buffer = String::new();
    let raw = match (a.get("paths"), a.has("stdin")) {
        (Some(paths), false) => paths,
        (None, true) => {
            io::stdin()
                .lock()
                .take((MAX_BYTES + 1) as u64)
                .read_to_string(&mut buffer)
                .map_err(|e| e.to_string())?;
            &buffer
        }
        _ => return Err("Укажите один источник списка путей, paths или stdin".into()),
    };
    if raw.len() > MAX_BYTES {
        return Err("Список путей превышает 1 МиБ".into());
    }
    serde_json::from_str(raw.strip_prefix('\u{feff}').unwrap_or(raw))
        .map_err(|_| "Ожидается JSON-массив строк с путями".into())
}

fn preview(root: &Path, a: &Args, reader: &mut VaultReader) -> Result<FileMove> {
    if a.cmd == "move:undo" {
        return FileMove::undo(root, reader);
    }
    let update = match a.get("links").unwrap_or("update") {
        "update" => true,
        "skip" => false,
        _ => return Err("Укажите links=update или links=skip".into()),
    };
    if a.cmd == "move:batch" {
        let folder = match a.get("folder") {
            Some("/") => "",
            Some(path) if path.ends_with('/') => path,
            _ => return Err("Укажите folder=папка/ или folder=/ для корня".into()),
        };
        return FileMove::preview_batch(root, reader, batch_paths(a)?, folder, update);
    }
    let from = cli_files::target(a, reader)?;
    if a.cmd == "rename" {
        let to = rename_target(&from, a.get("name").ok_or("Укажите name")?)?;
        FileMove::preview(root, reader, &from, &to, update)
    } else {
        let to = a.get("to").ok_or("Укажите папку или путь назначения to")?;
        FileMove::preview_move(root, reader, &from, to, update)
    }
}

pub(super) fn run(
    root: &Path,
    a: &Args,
    reader: &mut VaultReader,
    out: &mut Output<'_>,
) -> Result<()> {
    let action = preview(root, a, reader)?;
    let confirm = a.get("confirm");
    let mut report = json!({"command":a.cmd,"written":confirm.is_some()});
    let mut text = String::new();
    if confirm.is_none() {
        report["token"] = json!(action.token());
        text.push_str("Предпросмотр. Сохраните изменения и закройте хранилище в других окнах.\n");
        report["notice"] = json!(text.trim());
    }
    let profile = action.profile();
    report["profile"] = json!(profile);
    for (changed, label) in [
        (profile.bookmarks, "закладки"),
        (profile.journal, "дневник и шаблоны"),
        (profile.destinations, "папки назначения"),
        (profile.last, "последняя раскладка"),
        (profile.recent, "недавние файлы"),
    ] {
        if changed {
            text.push_str(&format!("  Изменение путей · {label}\n"));
        }
    }
    if profile.named != 0 || profile.clip_rules != 0 {
        text.push_str(&format!(
            "  Именованных раскладок · {} · правил Web Clipper · {}\n",
            profile.named, profile.clip_rules
        ));
    }
    for line in &profile.warnings {
        text.push_str(&format!("  {line}\n"));
    }
    let (moves, warnings, details) = match action.review() {
        MoveReview::Forward {
            plan,
            update,
            replaces_undo,
        } => {
            report["replacesUndo"] = json!(replaces_undo);
            if *replaces_undo && confirm.is_none() {
                text.push_str("Предыдущая операция станет недоступна для отмены.\n");
            }
            report["links"] = json!(if *update { "update" } else { "skip" });
            report["candidateLinks"] = json!(plan.count());
            if !update {
                text.push_str(
                    "Ссылки останутся без изменений. Некоторые могут перестать работать.\n",
                );
            }
            report["files"] = Value::Array(
                plan.files()
                    .map(|(path, count)| {
                        text.push_str(&format!("  {path:?} · ссылок для обновления {count}\n"));
                        json!({"path":path,"candidateLinks":count})
                    })
                    .collect(),
            );
            report["documentLinks"] = json!(plan.document_links());
            for link in plan.document_links() {
                text.push_str(&format!(
                    "  Без правки · {:?} · {:?} · {:?}\n",
                    link.path, link.place, link.target
                ));
            }
            report["nameMatches"] = Value::Array(
                plan.name_matches()
                    .iter()
                    .map(|(path, before, after)| {
                        text.push_str(&format!(
                            "  Совпадение имени · {path:?} · {before} → {after}\n"
                        ));
                        json!({"path":path,"before":before,"after":after})
                    })
                    .collect(),
            );
            (plan.moves(), plan.warnings(), plan.details())
        }
        MoveReview::Undo(plan) => {
            let interrupted = plan.state == UndoState::Interrupted;
            report["interrupted"] = json!(interrupted);
            report["skippedLinks"] = json!(plan.skipped_links);
            if interrupted {
                text.push_str("Отмена прерванной операции.\n");
            }
            if confirm.is_none() {
                text.push_str("Данные из журнала. Файлы будут проверены при отмене.\n");
            }
            report["files"] = Value::Array(
                plan.files
                    .iter()
                    .map(|file| {
                        text.push_str(&format!("  Восстановление ссылок · {:?}\n", file.path));
                        json!({"path":file.path})
                    })
                    .collect(),
            );
            (
                plan.moves.clone(),
                plan.warnings.as_slice(),
                plan.details.as_slice(),
            )
        }
    };
    report["moves"] = Value::Array(
        moves
            .iter()
            .map(|(from, to)| {
                text.push_str(&format!("{from:?} → {to:?}\n"));
                json!({"from":from,"to":to})
            })
            .collect(),
    );
    report["warnings"] = json!(warnings);
    report["details"] = json!(details);
    for line in warnings.iter().chain(details) {
        text.push_str(&format!("  {line:?}\n"));
    }
    if let Some(token) = confirm {
        let notices = action.commit(token)?;
        report["profileWarnings"] = json!(notices);
        text.push_str("Выполнено.\n");
        for line in notices {
            text.push_str(&format!("  {line}\n"));
        }
    } else {
        text.push_str(&format!(
            "Для выполнения повторите команду с confirm={}\n",
            action.token()
        ));
    }
    if out.json {
        out.write(&format!("{report}\n"))
    } else {
        out.write(&text)
    }
}

pub(super) fn policy(a: &Args, reader: &VaultReader, out: &mut Output<'_>) -> Result<()> {
    use std::io::Read;
    let desired = match (a.get("mode"), a.has("stdin")) {
        (None, false) if !a.has("confirm") => None,
        (Some("ask"), false) => Some(false),
        (Some("always"), false) => Some(true),
        (None, true) => {
            let mut raw = String::new();
            io::stdin()
                .lock()
                .take(65537)
                .read_to_string(&mut raw)
                .map_err(|e| e.to_string())?;
            if raw.len() > 65536 {
                return Err("app.json превышает 64 КиБ".into());
            }
            let vault::shortcut_import::UniqueEntries(fields) =
                serde_json::from_str::<vault::shortcut_import::UniqueEntries<Value>>(
                    raw.trim_start_matches('\u{feff}'),
                )
                .map_err(|_| "Ожидается app.json без повторяющихся ключей")?;
            Some(
                fields
                    .get("alwaysUpdateLinks")
                    .and_then(Value::as_bool)
                    .ok_or("Укажите логическое значение alwaysUpdateLinks в app.json")?,
            )
        }
        _ => return Err("Укажите mode=ask, mode=always или stdin".into()),
    };
    let mode = |value| if value { "always" } else { "ask" };
    let mut report = json!({"command":"links:policy","scope":"vault","written":false});
    let text = if let Some(after) = desired {
        let plan = vault::LinkPreference::review(reader, after)?;
        let current = mode(plan.before());
        let next = mode(after);
        report["before"] = json!(current);
        report["requested"] = json!(next);
        if let Some(code) = a.get("confirm") {
            plan.apply(reader, code)?;
            report["written"] = json!(true);
            report["mode"] = json!(next);
            format!("Сохранено · {next}")
        } else {
            report["mode"] = json!(current);
            if current == next {
                format!("Уже установлено · {current}")
            } else {
                report["confirm"] = json!(plan.token());
                format!(
                    "Обновление ссылок при переносе в окне · {current} → {next}\nПовторите с confirm={}",
                    plan.token()
                )
            }
        }
    } else {
        let current = mode(reader.saved_auto_links()?);
        report["mode"] = json!(current);
        current.to_owned()
    };
    if out.json {
        out.write(&report.to_string())?;
    } else {
        out.write(&text)?;
    }
    out.write("\n")
}
