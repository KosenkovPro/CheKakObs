use super::*;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

mod inventory;
pub(super) use inventory::{deleted, deleted_notes, history_total, status};

pub(crate) use crate::sync_archive::SyncHistory;
use crate::sync_archive::{APP, database};
pub(super) use crate::sync_archive::{digest, snapshot};
const INIT: &str = r#"
BEGIN IMMEDIATE;
PRAGMA application_id=0x434b5331;
PRAGMA user_version=1;
CREATE TABLE objects(hash TEXT PRIMARY KEY, body BLOB NOT NULL) STRICT;
CREATE TABLE versions(id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('file','folder','deleted')),
 digest TEXT REFERENCES objects(hash), size INTEGER NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch()),
 CHECK((kind='file')=(digest IS NOT NULL))) STRICT;
CREATE INDEX versions_path ON versions(path,id);
CREATE TABLE heads(path TEXT PRIMARY KEY, folded TEXT NOT NULL UNIQUE, parent TEXT NOT NULL,
 version INTEGER NOT NULL REFERENCES versions(id), cost INTEGER NOT NULL) STRICT;
CREATE INDEX heads_parent ON heads(parent);
INSERT INTO versions(path,kind,size) VALUES('','folder',0);
INSERT INTO heads VALUES('','','',last_insert_rowid(),0);
COMMIT;
"#;
const CURRENT: &str = "SELECT v.path,v.kind,v.id,v.digest,v.size FROM heads h JOIN versions v ON h.version=v.id WHERE h.path=?1 AND v.kind!='deleted'";

pub struct Entry {
    pub path: String,
    pub folder: bool,
    pub id: i64,
    pub digest: Option<String>,
    pub size: usize,
}
impl Entry {
    pub fn tag(&self) -> String {
        format!(
            "\"ck-{}-{}\"",
            self.id,
            self.digest.as_deref().unwrap_or("folder")
        )
    }
    fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            path: r.get(0)?,
            folder: r.get::<_, String>(1)? == "folder",
            id: r.get(2)?,
            digest: r.get(3)?,
            size: r.get(4)?,
        })
    }
}
pub enum Change<'a> {
    Folder,
    Put(&'a [u8]),
    Delete,
}

pub fn open(root: &Path, create: bool) -> Result<Connection, String> {
    open_database(root, create, "sync.sqlite3", APP, INIT)
}
pub(super) fn open_database(
    root: &Path,
    create: bool,
    name: &str,
    application: i64,
    schema: &str,
) -> Result<Connection, String> {
    database(root, create, name, application, schema, false)
}

pub fn current(db: &Connection, path: &str) -> Dav<Option<Entry>> {
    Ok(db.query_row(CURRENT, [path], Entry::read).optional()?)
}
pub fn list(db: &Connection, path: &str) -> Dav<Vec<Entry>> {
    let mut statement=db.prepare("SELECT v.path,v.kind,v.id,v.digest,v.size FROM heads h JOIN versions v ON h.version=v.id WHERE h.parent=?1 AND h.path<>'' AND v.kind!='deleted' ORDER BY h.path")?;
    Ok(statement
        .query_map([path], Entry::read)?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn content(db: &Connection, entry: &Entry) -> Dav<Vec<u8>> {
    let hash = entry.digest.as_deref().ok_or(Error(405))?;
    let bytes: Vec<u8> = db.query_row("SELECT body FROM objects WHERE hash=?1", [hash], |r| {
        r.get(0)
    })?;
    if bytes.len() != entry.size || digest(&bytes) != hash {
        return Err(Error(500));
    }
    Ok(bytes)
}

pub fn protection(db: &Connection) -> Dav<Option<String>> {
    crate::sync_archive::protection(db).map_err(|_| Error(500))
}

pub(super) fn history_path(db: &Connection, path: &str) -> Dav<String> {
    crate::sync_archive::history_path(db, path).map_err(|_| Error(500))
}

fn record(db: &Connection, path: &str, change: Change<'_>) -> Dav<Entry> {
    if path.is_empty() {
        return Err(Error(403));
    }
    let parent = path.rsplit_once('/').map_or("", |p| p.0);
    if !current(db, parent)?.is_some_and(|p| p.folder) {
        return Err(Error(409));
    }
    let folded = path.nfc().collect::<String>().to_uppercase();
    let occupied: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM heads WHERE folded=?1 AND path!=?2)",
        params![folded, path],
        |r| r.get(0),
    )?;
    if occupied {
        return Err(Error(409));
    }
    let existing = current(db, path)?;
    if existing.as_ref().is_some_and(|e| e.folder) {
        return Err(Error(405));
    }
    let (kind, digest, size) = match change {
        Change::Delete => ("deleted", None, 0),
        Change::Folder => ("folder", None, 0),
        Change::Put(body) => {
            vault::pair::webdav::server_content(path, body).map_err(|_| Error(415))?;
            // The first committed file fixes this database's protection mode,
            // including after every file is removed or a backup is restored.
            if let Some(mode) = protection(db)? {
                let supplied = vault::pair::webdav::server_key_id(path)
                    .map_err(|_| Error(415))?
                    .unwrap_or("plain");
                if mode != supplied {
                    return Err(Error(409));
                }
            }
            let hash = digest(body);
            if let Some(old) = existing.as_ref()
                && old.digest.as_ref() == Some(&hash)
            {
                if content(db, old)? != body {
                    return Err(Error(500));
                }
                return existing.ok_or(Error(500));
            }
            let inserted = db.execute(
                "INSERT INTO objects(hash,body) VALUES(?1,?2) ON CONFLICT(hash) DO NOTHING",
                params![hash, body],
            )?;
            if inserted == 0
                && !db.query_row(
                    "SELECT body=?2 FROM objects WHERE hash=?1",
                    params![hash, body],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(Error(500));
            }
            ("file", Some(hash), body.len())
        }
    };
    if href(path).len() + 1 > 8192 {
        return Err(Error(414));
    }
    let cost = if kind == "deleted" {
        0
    } else {
        512 + href(path).len()
    };
    if existing.is_none() {
        let (count, total): (usize, usize) = db.query_row(
            "SELECT count(*),coalesce(sum(cost),0) FROM heads WHERE cost>0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let siblings: usize = db.query_row(
            "SELECT coalesce(sum(cost),0) FROM heads WHERE parent=?1",
            [parent],
            |r| r.get(0),
        )?;
        if total + cost > 58 * 1024 * 1024 || count >= 100_000 || siblings + cost > 7 * 1024 * 1024
        {
            return Err(Error(507));
        }
        if kind=="folder" && db.query_row("SELECT count(*) FROM heads h JOIN versions v ON v.id=h.version WHERE v.kind='folder'",[],|r|r.get::<_,usize>(0))?>4096 {
            return Err(Error(507));
        }
    }
    db.execute(
        "INSERT INTO versions(path,kind,digest,size) VALUES(?1,?2,?3,?4)",
        params![path, kind, digest, size],
    )?;
    let id = db.last_insert_rowid();
    db.execute("INSERT INTO heads(path,folded,parent,version,cost) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(path) DO UPDATE SET version=excluded.version,cost=excluded.cost",params![path,folded,parent,id,cost])?;
    Ok(Entry {
        path: path.to_owned(),
        folder: kind == "folder",
        id,
        digest,
        size,
    })
}

pub fn change(
    db: &mut Connection,
    path: &str,
    expected: Option<&str>,
    change: Change<'_>,
) -> Dav<Entry> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let old = current(&tx, path)?;
    if old.as_ref().map(Entry::tag).as_deref() != expected {
        return Err(Error(412));
    }
    if matches!(change, Change::Delete) && old.is_none() {
        return Err(Error(404));
    }
    let result = record(&tx, path, change)?;
    tx.commit()?;
    Ok(result)
}

pub fn history(db: &Connection, path: &str, before: i64) -> Dav<()> {
    let stored = history_path(db, path)?;
    let mut stmt=db.prepare("SELECT id,kind,digest,size,created FROM versions WHERE path=?1 AND id<?2 ORDER BY id DESC LIMIT 100")?;
    let values=stmt.query_map(params![stored,before],|r|Ok(serde_json::json!({
        "version":r.get::<_,i64>(0)?,"kind":r.get::<_,String>(1)?,"sha256":r.get::<_,Option<String>>(2)?,
        "size":r.get::<_,i64>(3)?,"unixSeconds":r.get::<_,i64>(4)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    println!("{}", serde_json::json!({"path":path,"versions":values}));
    Ok(())
}

pub fn restore(db: &mut Connection, path: &str, version: i64, expected: i64) -> Dav<i64> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = restore_in(&tx, path, version, expected)?;
    tx.commit()?;
    Ok(id)
}

pub(super) fn restore_in(tx: &Connection, path: &str, version: i64, expected: i64) -> Dav<i64> {
    let stored = history_path(tx, path)?;
    let path = stored.as_str();
    let latest: Option<i64> = tx
        .query_row("SELECT version FROM heads WHERE path=?1", [path], |r| {
            r.get(0)
        })
        .optional()?;
    if latest != Some(expected) {
        return Err(Error(412));
    }
    let old = tx
        .query_row(
            "SELECT path,kind,id,digest,size FROM versions WHERE path=?1 AND id=?2 AND kind='file'",
            params![path, version],
            Entry::read,
        )
        .optional()?
        .ok_or(Error(404))?;
    let raw = content(tx, &old)?;
    let result = record(tx, path, Change::Put(&raw))?;
    Ok(result.id)
}

#[test]
fn diff_reads_only_matching_file_versions_without_mutating_sync() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("sync");
    let db = open(&root, true).unwrap();
    let path = "Note.md";
    let first = record(&db, path, Change::Put(b"one\r\n")).ok().unwrap();
    let other = record(&db, "Other.md", Change::Put(b"other")).ok().unwrap();
    let last = record(&db, path, Change::Put(b"two\n")).ok().unwrap();
    assert!(record(&db, path, Change::Delete).is_ok());
    drop(db);
    let bytes = || std::fs::read(root.join("sync.sqlite3")).unwrap();
    let before = bytes();
    let history = SyncHistory::open(&root, path, None).unwrap();
    let ids = history
        .versions()
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [last.id, first.id]);
    assert_eq!(history.read(first.id).unwrap(), "one\r\n");
    assert_eq!(history.read(last.id).unwrap(), "two\n");
    assert!(history.read(other.id).is_err());
    assert!(history.db.execute("DELETE FROM versions", []).is_err());
    drop(history);
    assert_eq!(bytes(), before);
}
