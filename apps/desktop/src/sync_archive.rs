//! Shared archive reader. Each operation releases its SQLite snapshot before UI interaction.
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{path::Path, time::Duration};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VersionList {
    pub(crate) path: String,
    pub(crate) key_id: Option<String>,
    pub(crate) versions: Vec<(i64, u64, String)>,
    pub(crate) head: Option<HistoryHead>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct HistoryHead {
    pub(crate) id: i64,
    pub(crate) hash: Option<String>,
}

impl HistoryHead {
    pub(crate) fn restore_tag(&self, path: &str, source: i64, hash: &str) -> String {
        let current = self.hash.as_deref().unwrap_or("deleted");
        let data = format!(
            "ckobs-restore-v1\n{path}\n{}\n{current}\n{source}\n{hash}",
            self.id
        );
        format!("\"restore-{}\"", digest(data.as_bytes()))
    }
}

pub(crate) const DELETED_PAGE: usize = 40;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct DeletedNote {
    pub path: String,
    pub deletion: i64,
    pub time: u64,
    pub version: i64,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct DeletedPage {
    pub entries: Vec<DeletedNote>,
    pub more: bool,
}

pub(crate) const APP: i64 = 0x434b5331;

pub(crate) fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut hash = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        let _ = write!(hash, "{b:02x}");
    }
    hash
}

pub(crate) fn database(
    root: &Path,
    create: bool,
    name: &str,
    application: i64,
    schema: &str,
    read_only: bool,
) -> Result<Connection, String> {
    if !root.is_absolute()
        || root.components().any(|c| {
            matches!(c, std::path::Component::ParentDir)
                || c.as_os_str()
                    .to_string_lossy()
                    .trim_end_matches([' ', '.'])
                    .eq_ignore_ascii_case(".obsidian")
        })
    {
        return Err("Укажите абсолютный путь к отдельной папке сервера".into());
    }
    #[cfg(windows)]
    for ancestor in root.ancestors().skip(usize::from(create)) {
        use std::os::windows::fs::MetadataExt;
        if ancestor
            .symlink_metadata()
            .map_err(|e| e.to_string())?
            .file_attributes()
            & 0x400
            != 0
        {
            return Err("Для базы нужна папка без перенаправлений".into());
        }
    }
    if create {
        std::fs::create_dir(root).map_err(|e| format!("Нужна новая папка для базы · {e}"))?;
    }
    let meta = root.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_dir() || meta.is_symlink() {
        return Err("Ожидается папка сервера".into());
    }
    let path = root.join(name);
    if create {
        std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
    }
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let candidate = root.join(format!("{name}{suffix}"));
        match candidate.symlink_metadata() {
            Ok(meta) if meta.is_file() && !meta.is_symlink() => {
                let file = std::fs::File::open(&candidate).map_err(|e| e.to_string())?;
                if !vault::pair::webdav::server_file_unique(&file) {
                    return Err("Для базы и журнала нужна единственная ссылка на файл".into());
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if meta.file_attributes() & 0x400 != 0 {
                        return Err("Путь к базе перенаправлен".into());
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !suffix.is_empty() => {}
            _ => return Err("Недоступный путь к базе или её журналу".into()),
        }
    }
    let access = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let flags = access | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")
        .map_err(|e| e.to_string())?;
    if create {
        db.execute_batch(schema).map_err(|e| e.to_string())?;
    }
    let app: i64 = db
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if app != application || version != 1 {
        return Err("Неизвестный формат базы сервера".into());
    }
    Ok(db)
}

pub fn protection(db: &Connection) -> Result<Option<String>, String> {
    let first: Option<String> = db
        .query_row(
            "SELECT path FROM versions WHERE kind='file' ORDER BY id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    first
        .map(|path| {
            vault::pair::webdav::server_key_id(&path).map(|id| id.unwrap_or("plain").to_owned())
        })
        .transpose()
}

pub(crate) fn history_path(db: &Connection, path: &str) -> Result<String, String> {
    if let Some(id) = protection(db)?
        && id != "plain"
        && !path.ends_with(".ckenc")
    {
        return Ok(format!("{path}.ck1-{id}.ckenc"));
    }
    Ok(path.to_owned())
}

pub(crate) fn snapshot(root: &Path) -> Result<Connection, String> {
    let db = database(root, false, "sync.sqlite3", APP, "", true)?;
    db.execute_batch("PRAGMA query_only=ON; BEGIN DEFERRED;")
        .map_err(|e| e.to_string())?;
    Ok(db)
}

/// Keep one read snapshot for the version numbers and both sides of a diff.
pub(crate) struct SyncHistory {
    db: Connection,
    path: String,
    logical: String,
    key: Option<std::sync::Arc<vault::pair::webdav::ArchiveKey>>,
}

impl SyncHistory {
    pub(crate) fn open(
        root: &Path,
        path: &str,
        key: Option<vault::pair::webdav::ArchiveKey>,
    ) -> Result<Self, String> {
        Self::open_with_key(root, path, key.map(std::sync::Arc::new))
    }

    pub(crate) fn open_with_key(
        root: &Path,
        path: &str,
        key: Option<std::sync::Arc<vault::pair::webdav::ArchiveKey>>,
    ) -> Result<Self, String> {
        Self::validate_path(path)?;
        let db = snapshot(root)?;
        #[cfg(test)]
        {
            assert!(db.is_readonly(rusqlite::MAIN_DB).unwrap());
            assert!(db.execute("DELETE FROM versions WHERE 0", []).is_err());
        }
        let stored = history_path(&db, path).map_err(|_| "Не удалось определить тип базы")?;
        let id = vault::pair::webdav::server_key_id(&stored)?;
        if let Some(key) = &key
            && Some(key.id()) != id
        {
            return Err("Ключ не соответствует выбранной базе CheKak Sync".into());
        }
        Ok(Self {
            db,
            path: stored,
            logical: path.into(),
            key,
        })
    }

    pub(crate) fn validate_path(path: &str) -> Result<(), String> {
        if path.len() > 4096
            || !path.to_ascii_lowercase().ends_with(".md")
            || path.split('/').any(|p| {
                p.is_empty()
                    || p.starts_with('.')
                    || p.contains(['\\', ':'])
                    || p.chars().any(char::is_control)
            })
        {
            return Err("Нужен относительный путь к Markdown".into());
        }
        Ok(())
    }

    pub(crate) fn encrypted(&self) -> bool {
        self.path != self.logical
    }

    pub(crate) fn versions(&self) -> Result<Vec<(i64, u64)>, String> {
        let mut stmt = self.db.prepare(
            "SELECT id,created FROM versions WHERE path=?1 AND kind='file' ORDER BY id DESC LIMIT 100001"
        ).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([&self.path], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        if rows.len() > 100_000 {
            return Err("Для сравнения доступно до 100 000 версий файла".into());
        }
        Ok(rows)
    }

    pub(crate) fn read(&self, id: i64) -> Result<String, String> {
        if self.encrypted() && self.key.is_none() {
            return Err("Для чтения передайте ключ CheKak Sync через key-stdin".into());
        }
        let max_size = if self.encrypted() {
            vault::pair::webdav::MAX_ARCHIVE_NOTE
        } else {
            8 * 1024 * 1024
        };
        let (hash, bytes): (String, Vec<u8>) = self.db.query_row(
            "SELECT v.digest,o.body FROM versions v JOIN objects o ON v.digest=o.hash
             WHERE v.path=?1 AND v.id=?2 AND v.kind='file' AND v.size BETWEEN 0 AND ?3 AND length(o.body)=v.size",
            params![self.path,id,max_size], |r| Ok((r.get(0)?, r.get(1)?))
        ).map_err(|_| "Версия недоступна или превышает 8 МиБ")?;
        if digest(&bytes) != hash {
            return Err("Содержимое версии не совпадает с контрольной суммой".into());
        }
        let bytes = match &self.key {
            Some(key) => key.open_note(&self.logical, bytes)?,
            None => bytes,
        };
        vault::pair::webdav::server_content(&self.logical, &bytes)?;
        String::from_utf8(bytes).map_err(|_| "Ожидается текст UTF-8".into())
    }
}
