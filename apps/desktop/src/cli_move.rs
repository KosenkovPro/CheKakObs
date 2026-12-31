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

fn preview(root: &Path, a: &Args, reader: &mut VaultReader) -> Result<FileMove> {
    if a.cmd == "move:undo" {
        return FileMove::undo(root, reader);
    }
    let update = match a.get("links").unwrap_or("update") {
        "update" => true,
        "skip" => false,
        _ => return Err("Укажите links=update или links=skip".into()),
    };
    let from = if a.has("file") {
        a.note_path(reader)?
    } else {
        a.get("path").ok_or("Укажите file или path")?.to_owned()
    };
    let to = if a.cmd == "rename" {
        rename_target(&from, a.get("name").ok_or("Укажите name")?)?
    } else {
        a.get("to")
            .ok_or("Укажите полный относительный путь to")?
            .to_owned()
    };
    FileMove::preview(root, reader, &from, &to, update)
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
        text.push_str("Предпросмотр. Сохраните изменения и закройте хранилище в других окнах.\nЗакладки и раскладки окон через CLI не обновляются.\n");
        report["notice"] = json!(text.trim());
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
        action.commit(token)?;
        text.push_str("Выполнено.\n");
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
