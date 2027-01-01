//! Offline reporting over a read-only CheKak Sync snapshot.
use super::*;
use serde_json::{Value, json};
use std::io::Write;

// A tombstone is current only while it is the head. Look at the immediately
// preceding event, so a deleted folder that used to be a file is excluded.
const DELETED: &str = "
    FROM heads h
    JOIN versions d ON d.id=h.version AND d.path=h.path
    JOIN versions f ON f.id=(
        SELECT p.id FROM versions p WHERE p.path=h.path AND p.id<d.id
        ORDER BY p.id DESC LIMIT 1
    )
    WHERE d.kind='deleted' AND f.kind='file'";

pub(in crate::sync_server) fn deleted_notes(
    db: &Connection,
    before: i64,
) -> Dav<crate::sync_archive::DeletedPage> {
    use crate::sync_archive::{DELETED_PAGE, DeletedNote, DeletedPage};
    let mut statement = db.prepare(&format!(
        "SELECT d.path,d.id,d.created,f.id {DELETED} AND d.id<?1 ORDER BY d.id DESC"
    ))?;
    let mut rows = statement.query([before])?;
    let mut result = DeletedPage::default();
    while let Some(row) = rows.next()? {
        let stored: String = row.get(0)?;
        let path = vault::pair::webdav::server_logical_path(&stored).map_err(|_| Error(500))?;
        if SyncHistory::validate_path(path).is_err() {
            continue;
        }
        if result.entries.len() == DELETED_PAGE {
            result.more = true;
            break;
        }
        result.entries.push(DeletedNote {
            path: path.to_owned(),
            deletion: row.get(1)?,
            time: row.get(2)?,
            version: row.get(3)?,
        });
    }
    Ok(result)
}

fn deleted_count(db: &Connection) -> Dav<i64> {
    Ok(db.query_row(&format!("SELECT count(*) {DELETED}"), [], |r| r.get(0))?)
}

pub(in crate::sync_server) fn history_total(db: &Connection, path: &str) -> Dav<i64> {
    let stored = history_path(db, path)?;
    Ok(db.query_row(
        "SELECT count(*) FROM versions WHERE path=?1 AND kind='file'",
        [stored],
        |r| r.get(0),
    )?)
}

pub(in crate::sync_server) fn status(db: &Connection) -> Dav<Value> {
    let (files, folders, bytes): (i64, i64, i64) = db.query_row(
        "SELECT count(*) FILTER(WHERE v.kind='file'), count(*) FILTER(WHERE v.kind='folder'),
         coalesce(sum(v.size) FILTER(WHERE v.kind='file'),0)
         FROM heads h JOIN versions v ON h.version=v.id WHERE h.path<>''",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (versions, latest): (i64, Option<i64>) = db.query_row(
        "SELECT count(*) FILTER(WHERE kind='file'),max(id) FROM versions WHERE path<>''",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (objects, stored): (i64, i64) = db.query_row(
        "SELECT count(*),coalesce(sum(length(body)),0) FROM objects",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let encryption = protection(db)?.map(|mode| mode != "plain");
    Ok(json!({"files":files,"folders":folders,"currentBytes":bytes,
        "deletedFiles":deleted_count(db)?,"fileVersions":versions,
        "objects":objects,"storedBytes":stored,"latestEvent":latest,"encrypted":encryption}))
}

pub(in crate::sync_server) fn deleted(
    db: &Connection,
    total: bool,
    mut out: impl Write,
) -> Dav<()> {
    if total {
        return writeln!(out, "{}", deleted_count(db)?).map_err(|_| Error(500));
    }
    let mut statement = db.prepare(&format!(
        "SELECT d.path,d.id,d.created,f.id,f.created,f.size {DELETED} ORDER BY d.id DESC"
    ))?;
    let mut rows = statement.query([])?;
    let mut count = 0usize;
    out.write_all(b"[").map_err(|_| Error(500))?;
    while let Some(row) = rows.next()? {
        let stored: String = row.get(0)?;
        let path = vault::pair::webdav::server_logical_path(&stored).map_err(|_| Error(500))?;
        let entry = json!({"path":path, "encrypted":stored!=path,
            "deletedVersion":row.get::<_,i64>(1)?, "deletedUnixSeconds":row.get::<_,i64>(2)?,
            "fileVersion":row.get::<_,i64>(3)?, "fileUnixSeconds":row.get::<_,i64>(4)?,
            "storedBytes":row.get::<_,i64>(5)?});
        if count > 0 {
            out.write_all(b",").map_err(|_| Error(500))?;
        }
        serde_json::to_writer(&mut out, &entry).map_err(|_| Error(500))?;
        count += 1;
    }
    out.write_all(b"]\n").map_err(|_| Error(500))
}

#[test]
fn deleted_inventory_tracks_current_tombstones_and_deduplicated_storage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("sync");
    let mut db = open(&root, true).unwrap();
    let note = "Заметка.md";
    let first = record(&db, note, Change::Put(b"one")).ok().unwrap();
    let last = record(&db, note, Change::Put(b"two")).ok().unwrap();
    let removed = record(&db, note, Change::Delete).ok().unwrap();
    record(&db, "Other.md", Change::Put(b"two")).ok().unwrap();
    record(&db, "Old.md", Change::Put(b"one")).ok().unwrap();
    record(&db, "Old.md", Change::Delete).ok().unwrap();
    record(&db, "Old.md", Change::Folder).ok().unwrap();
    assert!(record(&db, "Old.md", Change::Delete).is_err());

    {
        let view = snapshot(&root).unwrap();
        let state = status(&view).ok().unwrap();
        assert_eq!(state["files"], 1);
        assert_eq!(state["folders"], 1);
        assert_eq!(state["deletedFiles"], 1);
        assert_eq!(state["fileVersions"], 4);
        assert_eq!(state["storedBytes"], 6);
        assert_eq!(state["currentBytes"], 3);
        assert_eq!(history_total(&view, note).ok(), Some(2));
        let mut bytes = vec![];
        assert!(deleted(&view, false, &mut bytes).is_ok());
        let rows: Vec<Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["path"], note);
        assert_eq!(rows[0]["fileVersion"], last.id);
        assert_eq!(rows[0]["deletedVersion"], removed.id);
    }
    assert!(restore(&mut db, note, first.id, removed.id).is_ok());
    let mut bytes = vec![];
    assert!(deleted(&db, true, &mut bytes).is_ok());
    assert_eq!(bytes, b"0\n");
    assert!(restore(&mut db, note, last.id, removed.id).is_err());
}

#[test]
fn deleted_note_pages_skip_restored_files_without_skipping_older_deletions() {
    use crate::sync_archive::DELETED_PAGE;
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(&dir.path().join("sync"), true).unwrap();
    for index in 0..=DELETED_PAGE {
        let path = format!("Заметка {index}.md");
        record(&db, &path, Change::Put(b"text")).ok().unwrap();
        record(&db, &path, Change::Delete).ok().unwrap();
    }
    let newest = deleted_notes(&db, i64::MAX).ok().unwrap();
    assert!(newest.more);
    assert_eq!(newest.entries.len(), DELETED_PAGE);
    let last = newest.entries.last().unwrap();
    assert!(restore(&mut db, &last.path, last.version, last.deletion).is_ok());
    let older = deleted_notes(&db, last.deletion).ok().unwrap();
    assert!(!older.more);
    assert_eq!(older.entries.len(), 1);
    assert_eq!(older.entries[0].path, "Заметка 0.md");
    let refreshed = deleted_notes(&db, i64::MAX).ok().unwrap();
    assert!(!refreshed.more);
    assert!(refreshed.entries.iter().all(|row| row.path != last.path));
}
