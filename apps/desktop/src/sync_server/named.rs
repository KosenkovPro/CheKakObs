//! Vault-style selectors for the separate local CheKak Sync archive.
use super::{SyncHistory, db};
use crate::{Args, Result, VaultReader, cli_workspace};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{io::Write, path::Path};

pub(crate) fn supports(cmd: &str) -> bool {
    matches!(
        cmd,
        "sync:history" | "sync:read" | "sync:restore" | "sync:status" | "sync:deleted"
    )
}

fn select(a: &mut Args, vault: Option<&Path>) -> Result<String> {
    if let Some(path) = a.get("path") {
        if a.has("file") {
            return Err("Выберите file или path".into());
        }
        // A tombstone or older revision may have no local file.
        return Ok(path.to_owned());
    }
    let (root, live) = match vault {
        Some(path) => (path.to_owned(), false),
        None => crate::cli_vaults::current()?,
    };
    let mut reader = VaultReader::open(&root)?;
    cli_workspace::resolve_active(a, &reader, &root, live)?;
    if let Some(path) = a.get("path") {
        Ok(path.to_owned())
    } else {
        a.note_path(&mut reader)
    }
}

fn number(a: &Args, key: &str) -> Result<i64> {
    a.get(key)
        .and_then(|s| s.parse().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("Укажите положительный номер {key}"))
}

pub(crate) fn run(mut a: Args, vault: Option<&Path>) -> Result<()> {
    let root = std::path::PathBuf::from(
        a.get("syncRoot")
            .ok_or("Укажите syncRoot с абсолютным путём к базе CheKak Sync")?,
    );
    let mut args = vec![root.clone().into_os_string()];
    if matches!(a.cmd.as_str(), "sync:status" | "sync:deleted") {
        if a.has("total") {
            args.push("total".into());
        }
        return super::run(&a.cmd, args);
    }
    let path = select(&mut a, vault)?;
    SyncHistory::validate_path(&path)?;
    if a.cmd == "sync:history" {
        args.push(path.into());
        if a.has("before") && a.has("total") {
            return Err("Выберите before или total".into());
        }
        if a.has("before") {
            args.push(number(&a, "before")?.to_string().into());
        } else if a.has("total") {
            args.push("total".into());
        }
        return super::run(&a.cmd, args);
    }
    let id = number(&a, "version")?;
    let result = if a.cmd == "sync:read" {
        let key = a.has("key-stdin").then(super::archive_key).transpose()?;
        let text = SyncHistory::open(&root, &path, key)?.read(id)?;
        if a.format == "text" {
            return std::io::stdout()
                .lock()
                .write_all(text.as_bytes())
                .map_err(|e| e.to_string());
        }
        json!({"path":path, "version":id, "text":text})
    } else {
        restore(&root, &path, id, a.get("confirm"))?
    };
    writeln!(std::io::stdout().lock(), "{result}").map_err(|e| e.to_string())
}

fn review(db: &Connection, root: &Path, path: &str, id: i64) -> Result<(Value, i64, String)> {
    let stored = db::history_path(db, path).map_err(|_| "Не удалось определить тип базы")?;
    let (current, kind, digest, size, source, bytes): (
        i64,
        String,
        Option<String>,
        i64,
        String,
        i64,
    ) = db
        .query_row(
            "SELECT h.version,v.kind,v.digest,v.size,s.digest,s.size
         FROM heads h JOIN versions v ON v.id=h.version AND v.path=h.path
         JOIN versions s ON s.path=h.path AND s.id=?2 AND s.kind='file'
         WHERE h.path=?1 AND v.kind IN ('file','deleted')",
            params![stored, id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .map_err(|_| "Версия заметки отсутствует или архив недоступен")?;
    let report = json!({"syncRoot":root, "path":path,"encrypted":stored != path,
        "current":{"version":current,"kind":kind,"sha256":digest,"storedBytes":size},
        "source":{"version":id,"sha256":source,"storedBytes":bytes},
        "target":"sync","restored":false});
    let token = db::digest(format!("ckobs-sync-restore-v1\n{report}").as_bytes());
    Ok((report, current, token))
}

fn restore(root: &Path, path: &str, id: i64, confirm: Option<&str>) -> Result<Value> {
    let Some(confirm) = confirm else {
        let (mut report, _, token) = review(&db::snapshot(root)?, root, path, id)?;
        report["confirm"] = json!(token);
        return Ok(report);
    };
    let mut conn = db::open(root, false)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let (mut report, current, token) = review(&tx, root, path, id)?;
    if token != confirm {
        return Err("Версия или параметры изменились. Повторите предпросмотр sync:restore".into());
    }
    let version = db::restore_in(&tx, path, id, current)
        .map_err(|_| "Не удалось восстановить версию CheKak Sync")?;
    tx.commit().map_err(|e| e.to_string())?;
    report["restored"] = json!(true);
    report["version"] = json!(version);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use db::Change;

    #[test]
    fn named_restore_requires_same_head_and_recovers_tombstone() {
        let tmp = tempfile::Builder::new()
            .prefix("CKReader-")
            .tempdir()
            .unwrap();
        let root = tmp.path().join("archive");
        let path = "Список.md";
        let mut conn = db::open(&root, true).unwrap();
        let first = db::change(&mut conn, path, None, Change::Put(b"one\r\n"))
            .ok()
            .unwrap();
        let second = db::change(&mut conn, path, Some(&first.tag()), Change::Put(b"two"))
            .ok()
            .unwrap();
        let review = restore(&root, path, first.id, None).unwrap();
        assert_eq!(review["current"]["version"], second.id);
        assert_eq!(review["restored"], false);
        assert_eq!(db::history_total(&conn, path).ok(), Some(2));
        let deleted = db::change(&mut conn, path, Some(&second.tag()), Change::Delete)
            .ok()
            .unwrap();
        assert!(restore(&root, path, first.id, review["confirm"].as_str()).is_err());
        assert!(db::current(&conn, path).ok().unwrap().is_none());
        let next = restore(&root, path, first.id, None).unwrap();
        assert_eq!(next["current"]["version"], deleted.id);
        assert_eq!(next["current"]["kind"], "deleted");
        let token = next["confirm"].as_str().unwrap();
        assert!(restore(&root, path, second.id, Some(token)).is_err());
        let result = restore(&root, path, first.id, Some(token)).unwrap();
        assert_eq!(result["restored"], true);
        let head = db::current(&conn, path).ok().unwrap().unwrap();
        assert_eq!(result["version"], head.id);
        assert_eq!(db::content(&conn, &head).ok().unwrap(), b"one\r\n");
        assert!(restore(&root, path, first.id, Some(token)).is_err());
    }

    #[test]
    fn sync_selection_keeps_archived_paths_separate_from_local_names() {
        let parse = |values: &[&str]| {
            Args::parse("sync:history".into(), values.iter().map(|s| s.to_string())).unwrap()
        };
        let mut a = parse(&["path=Gone.md"]);
        assert_eq!(select(&mut a, None).unwrap(), "Gone.md");
        assert!(select(&mut parse(&["file=A", "path=B.md"]), None).is_err());
        assert!(SyncHistory::validate_path("../Escape.md").is_err());
        assert!(SyncHistory::validate_path(".obsidian/hidden.md").is_err());
        let tmp = tempfile::Builder::new()
            .prefix("CKReader-")
            .tempdir()
            .unwrap();
        std::fs::write(tmp.path().join("Here.md"), "ok").unwrap();
        assert_eq!(
            select(&mut parse(&["file=Here"]), Some(tmp.path())).unwrap(),
            "Here.md"
        );
    }
}
