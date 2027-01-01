use super::{Args, Output, Path, Result, VaultReader, json};
use vault::{NoteHistory, RecoveryVersion};
mod timeline;

fn select<'a>(
    versions: &'a [RecoveryVersion],
    number: Option<&str>,
) -> Result<(usize, &'a RecoveryVersion)> {
    let n = number
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n > 0 && n <= versions.len())
        .ok_or("Укажите номер из списка history, начиная с 1")?;
    Ok((n, &versions[n - 1]))
}

fn skipped(count: usize) {
    if count != 0 {
        eprintln!("ckobs · Пропущено недоступных записей архива: {count}");
    }
}

pub(super) fn recycle(
    root: &Path,
    a: &Args,
    reader: &mut VaultReader,
    out: &mut Output<'_>,
) -> Result<()> {
    let path = a.note_path(reader)?;
    let plan = vault::RecycleNote::preview(root, reader, &path)?;
    let confirm = a.get("confirm");
    let mut report = json!({"command":"delete","path":path,"bytes":plan.bytes(),
        "revision":plan.revision(),"written":confirm.is_some(),"destination":"trash"});
    let text = if let Some(token) = confirm {
        plan.commit(token)?;
        format!("Перемещено в корзину CheKakObs · {path}\n")
    } else {
        let notice = "Закройте заметку в других окнах. Ссылки не изменятся. Копию можно получить через history:restore.";
        report["token"] = json!(plan.token());
        report["notice"] = json!(notice);
        format!(
            "В корзину CheKakObs · {path} · {} байт\n{notice}\nconfirm={}\n",
            plan.bytes(),
            plan.token()
        )
    };
    if out.json {
        out.write(&format!("{report}\n"))
    } else {
        out.write(&text)
    }
}

fn describe(raw: &str) -> serde_json::Value {
    json!({"bytes":raw.len(),"bom":raw.starts_with('\u{feff}'),
        "crlf":raw.contains("\r\n"),"finalNewline":raw.ends_with('\n')})
}

fn diff(
    out: &mut Output<'_>,
    path: &str,
    version: usize,
    against: Option<usize>,
    left: &str,
    right: &str,
) -> Result<()> {
    if left.lines().take(100_001).count() > 100_000 || right.lines().take(100_001).count() > 100_000
    {
        return Err("Для сравнения поддерживается до 100 000 строк на версию".into());
    }
    let changes = vault::comparison::compare(left, right);
    if out.json {
        let header = json!({"path":path,"version":version,"against":against,
            "left":describe(left),"right":describe(right),"same":left == right,
            "added":changes.added,"removed":changes.removed})
        .to_string();
        out.write(&header[..header.len() - 1])?;
        out.write(",\"lines\":[")?;
    } else {
        let target = against
            .map(|n| n.to_string())
            .unwrap_or_else(|| "диск".into());
        out.write(&format!(
            "{} · {} → {} · +{} −{}\n",
            path, version, target, changes.added, changes.removed
        ))?;
        out.write(&format!("- {}\n+ {}\n", describe(left), describe(right)))?;
    }
    for (i, line) in changes.lines.iter().enumerate() {
        let text = line.text.trim_end_matches('\r');
        if out.json {
            if i != 0 {
                out.write(",")?;
            }
            out.write(&json!({"left":line.left,"right":line.right,"text":text}).to_string())?;
        } else {
            let mark = match (line.left, line.right) {
                (Some(_), None) => "-",
                (None, Some(_)) => "+",
                (Some(_), Some(_)) => " ",
                _ => "…",
            };
            out.write(&format!("{mark} {text}\n"))?;
        }
    }
    if out.json {
        out.write("]}\n")?;
    }
    Ok(())
}

pub(super) fn archive_path(
    a: &Args,
    reader: &mut VaultReader,
    history: &mut NoteHistory,
) -> Result<String> {
    match (a.get("path"), a.get("file")) {
        (Some(path), None) => Ok(path.to_owned()),
        (None, Some(file))
            if NoteHistory::is_structured_path(file)
                || file.to_ascii_lowercase().ends_with(".md") =>
        {
            let (path, omitted) = history.archive_file(file)?;
            skipped(omitted);
            Ok(path)
        }
        (None, Some(_)) => a.note_path(reader),
        _ => Err("Укажите file или точный путь path к заметке, холсту или базе".into()),
    }
}

pub(super) fn run(
    root: &Path,
    a: &Args,
    reader: &mut VaultReader,
    out: &mut Output<'_>,
) -> Result<()> {
    let mut history = NoteHistory::open(root, reader)?;
    if a.cmd == "trash:folder" {
        let path = a
            .get("path")
            .filter(|p| p.ends_with('/'))
            .ok_or("Укажите путь папки из trash с завершающим /")?;
        let n = a
            .get("version")
            .unwrap_or("1")
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("Номер версии начинается с 1")?;
        let listing = history.trash()?;
        skipped(listing.skipped);
        let item = listing
            .entries
            .iter()
            .filter(|e| e.path == path)
            .nth(n - 1)
            .ok_or("Папка или версия отсутствует в корзине")?;
        let to = a.get("to");
        let confirm = a.get("confirm");
        let (tree, token) = history.folder(item, to, confirm)?;
        if out.json {
            let report = json!({"path":path,"version":n,"to":to,"written":confirm.is_some(),
                "keptInTrash":true,"token":token,"entries":tree.lines().collect::<Vec<_>>()});
            return out.write(&format!("{report}\n"));
        }
        if let Some(to) = to
            && confirm.is_some()
        {
            return out.write(&format!("Создана копия · {to}\n"));
        }
        out.write(&format!("{tree}\n"))?;
        if let (Some(to), Some(token)) = (to, token) {
            out.write(&format!("Создать копию · {to}\nconfirm={token}\n"))?;
        }
        return Ok(());
    }
    if a.cmd == "trash" {
        let listing = history.trash()?;
        skipped(listing.skipped);
        let query = a.get("query").unwrap_or("").trim().to_lowercase();
        let mut count = 0;
        for entry in listing.entries {
            if !entry.path.to_lowercase().contains(&query) {
                continue;
            }
            let timestamp = entry
                .modified
                .duration_since(std::time::UNIX_EPOCH)
                .map(|t| t.as_secs())
                .unwrap_or_default();
            out.row(
                &format!("{timestamp}\t{}", entry.path),
                || json!({"path":entry.path,"unixSeconds":timestamp}),
            )?;
            count += 1;
        }
        return out.finish(count);
    }
    if matches!(a.cmd.as_str(), "history:paths" | "history:list") {
        let current = a.get("currentPath");
        if let Some(path) = current {
            if a.has("query") {
                return Err("Выберите currentPath или query".into());
            }
            history.validate_archive_path(path)?;
        }
        let catalog = history.paths()?;
        skipped(catalog.skipped());
        let query = a.get("query").unwrap_or("").trim().replace('\\', "/");
        let mut count = 0;
        for path in catalog.paths() {
            if !(NoteHistory::is_structured_path(path)
                || path.to_ascii_lowercase().ends_with(".md"))
                || !current.map_or_else(
                    || catalog.matches_path(path, &query),
                    |target| catalog.matches_current_path(path, target),
                )
            {
                continue;
            }
            out.row(
                path,
                || json!({"path":path,"renamedTo":catalog.renamed_to(path)}),
            )?;
            count += 1;
        }
        return out.finish(count);
    }
    // Old names and deleted files no longer occur in the live file index.
    let path = archive_path(a, reader, &mut history)?;
    if a.cmd == "diff" {
        return timeline::run(a, &path, &mut history, out);
    }
    let list = history.versions(&path)?;
    skipped(list.skipped);
    let versions = &list.entries;
    if a.cmd == "history" {
        for (i, item) in versions.iter().enumerate() {
            let row = format!(
                "{}\t{}\t{}",
                i + 1,
                if item.interrupted() {
                    "draft (interrupted)"
                } else {
                    item.kind()
                },
                item.timestamp().unwrap_or_default()
            );
            out.row(&row, || json!({"version":i+1,"path":path,"kind":item.kind(),"interrupted":item.interrupted(),"timestamp":item.timestamp()}))?;
        }
        return out.finish(versions.len());
    }
    let (version, item) = select(
        versions,
        a.get("version")
            .or_else(|| (a.cmd == "history:read").then_some("1")),
    )?;
    let raw = history.read(item)?;
    if a.cmd == "history:diff" {
        let (against, right) = if let Some(number) = a.get("against") {
            let (n, other) = select(versions, Some(number))?;
            (Some(n), history.read(other)?)
        } else {
            (None, history.current(&path)?)
        };
        return diff(out, &path, version, against, &raw, &right);
    }
    let mut data = json!({"path":path,"version":version,"kind":item.kind(),"interrupted":item.interrupted(),
        "timestamp":item.timestamp(),"source":describe(&raw)});
    if a.cmd == "history:read" {
        if !out.json {
            return out.write(&raw);
        }
        data["text"] = json!(raw);
        return out.write(&format!("{data}\n"));
    }
    let structured = NoteHistory::is_structured_path(&path);
    let to = a
        .get("to")
        .ok_or("Укажите свободный путь to с исходным расширением")?;
    if a.has("reviewed") && (!structured || !a.has("confirm")) {
        return Err("Укажите reviewed вместе с confirm после просмотра полей документа".into());
    }
    data["to"] = json!(to);
    if let Some(token) = a.get("confirm") {
        if structured {
            history.restore_structured(item, to, token, &raw, a.has("reviewed"))?;
        } else {
            history.restore(item, to, token, &raw)?;
        }
        data["written"] = json!(true);
        let message = if out.json {
            format!("{data}\n")
        } else {
            format!("Создана копия · {to}\n")
        };
        return out
            .write(&message)
            .map_err(|e| format!("Копия создана, ошибка вывода · {e}"));
    }
    let (review, token) = if structured {
        let (fields, token) = history.preview_structured_copy(item, to, &raw)?;
        if out.json {
            let key = if NoteHistory::is_canvas_path(&path) {
                "canvasFields"
            } else {
                "baseFields"
            };
            data[key] = json!(fields);
            data["requiresFieldReview"] = json!(true);
        } else {
            out.write(&format!(
                "Проверьте дополнительные поля документа · {fields:?}
"
            ))?;
        }
        ("reviewed ", token)
    } else {
        ("", history.copy_token(item, to, &raw)?)
    };
    if out.json {
        data["token"] = json!(token);
        data["written"] = json!(false);
        data["text"] = json!(raw);
        out.write(&format!("{data}\n"))
    } else {
        out.write(&format!("Предпросмотр · {path} · {} · версия {version} → {to}\n{raw:?}\nДля создания копии повторите команду с {review}confirm={token}\n", item.label()))
    }
}
