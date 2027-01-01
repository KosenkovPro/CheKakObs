use super::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
    header::HeaderMap,
};
use std::fmt::Write;
use subtle::ConstantTimeEq;

type Reply = Response<Full<Bytes>>;
type Store = Arc<Mutex<rusqlite::Connection>>;

pub(super) fn response(code: u16, body: impl Into<Bytes>, tag: Option<String>) -> Reply {
    let mut reply = Response::builder()
        .status(code)
        .header("cache-control", "no-store")
        .header("x-content-type-options", "nosniff")
        .header(
            "content-type",
            if code == 207 {
                "application/xml; charset=utf-8"
            } else {
                "application/octet-stream"
            },
        );
    if code == 401 {
        reply = reply.header(
            "www-authenticate",
            "Basic realm=\"CheKak Sync\", charset=\"UTF-8\"",
        );
    }
    if let Some(tag) = tag {
        reply = reply.header("etag", tag);
    }
    reply
        .body(Full::new(body.into()))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

pub(super) fn field<'a>(headers: &'a HeaderMap, name: &str) -> Dav<Option<&'a str>> {
    let mut values = headers.get_all(name).iter();
    let value = values
        .next()
        .map(|v| v.to_str().map_err(|_| Error(400)))
        .transpose()?;
    if values.next().is_some() {
        return Err(Error(400));
    }
    Ok(value)
}

fn property(xml: &mut String, item: &db::Entry) {
    let mut url = href(&item.path);
    if item.folder && !url.ends_with('/') {
        url.push('/');
    }
    let _ = write!(
        xml,
        "<D:response><D:href>{url}</D:href><D:propstat><D:prop>"
    );
    if item.folder {
        xml.push_str("<D:resourcetype><D:collection/></D:resourcetype>");
    } else {
        let _ = write!(
            xml,
            "<D:resourcetype/><D:getetag>{}</D:getetag><D:getcontentlength>{}</D:getcontentlength>",
            item.tag(),
            item.size
        );
    }
    xml.push_str("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
}

// Only reached after Sync authentication. Logical Markdown paths are resolved
// inside the same read transaction as the version query, including tombstones.
fn history(
    db: &mut rusqlite::Connection,
    path: &str,
    request: &str,
    expected: Option<&str>,
) -> Dav<Reply> {
    use rusqlite::params;
    SyncHistory::validate_path(path).map_err(|_| Error(400))?;
    let tx = db.transaction()?;
    let stored = db::history_path(&tx, path)?;
    let key_id = vault::pair::webdav::server_key_id(&stored).map_err(|_| Error(500))?;
    let mut reply = if request == "list" && expected.is_none() {
        let mut query=tx.prepare(
            "SELECT id,created,digest FROM versions WHERE path=?1 AND kind='file' ORDER BY id DESC LIMIT 100001"
        )?;
        let rows = query
            .query_map([&stored], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.len() > 100_000 {
            return Err(Error(413));
        }
        let bytes = serde_json::to_vec(&crate::sync_archive::VersionList {
            path: path.to_owned(),
            key_id: key_id.map(str::to_owned),
            versions: rows,
            head: history_head(&tx, &stored)?,
        })
        .map_err(|_| Error(500))?;
        response(200, bytes, None)
    } else {
        let id = request
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0 && n.to_string() == request)
            .ok_or(Error(400))?;
        let limit = if key_id.is_some() {
            vault::pair::webdav::MAX_ARCHIVE_NOTE
        } else {
            8 * 1024 * 1024
        };
        let (hash,body):(String,Vec<u8>)=tx.query_row(
            "SELECT v.digest,o.body FROM versions v JOIN objects o ON v.digest=o.hash
             WHERE v.path=?1 AND v.id=?2 AND v.kind='file' AND v.size BETWEEN 0 AND ?3 AND length(o.body)=v.size",
            params![stored,id,limit],|r|Ok((r.get(0)?,r.get(1)?))
        ).map_err(|_|Error(404))?;
        let tag = format!("\"ck-{id}-{hash}\"");
        if expected.ok_or(Error(428))? != tag {
            return Err(Error(412));
        }
        if db::digest(&body) != hash {
            return Err(Error(500));
        }
        response(200, body, Some(tag))
    };
    reply.headers_mut().insert(
        "x-chekakobs-history",
        request.parse().map_err(|_| Error(400))?,
    );
    Ok(reply)
}

fn history_head(
    db: &rusqlite::Connection,
    stored: &str,
) -> Dav<Option<crate::sync_archive::HistoryHead>> {
    use rusqlite::OptionalExtension;
    Ok(db.query_row(
        "SELECT v.id,v.digest FROM heads h JOIN versions v ON v.id=h.version AND h.path=v.path
         WHERE h.path=?1 AND ((v.kind='file' AND v.digest IS NOT NULL) OR (v.kind='deleted' AND v.digest IS NULL))",
        [stored], |r| Ok(crate::sync_archive::HistoryHead{id:r.get(0)?,hash:r.get(1)?})
    ).optional()?)
}

// A reviewed restore appends an archived object without accepting any uploaded bytes.
fn restore_history(
    db: &mut rusqlite::Connection,
    path: &str,
    request: &str,
    expected: &str,
) -> Dav<Reply> {
    SyncHistory::validate_path(path).map_err(|_| Error(400))?;
    let source = request
        .strip_prefix("restore-")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0 && format!("restore-{id}") == request)
        .ok_or(Error(400))?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let stored = db::history_path(&tx, path)?;
    let head = history_head(&tx, &stored)?.ok_or(Error(412))?;
    let limit = if stored == path {
        8 * 1024 * 1024
    } else {
        vault::pair::webdav::MAX_ARCHIVE_NOTE
    };
    let hash:String=tx.query_row("SELECT digest FROM versions WHERE path=?1 AND id=?2 AND kind='file' AND size BETWEEN 0 AND ?3",
        rusqlite::params![stored,source,limit],|r|r.get(0)).map_err(|_|Error(404))?;
    if head.hash.as_ref() == Some(&hash) || head.restore_tag(path, source, &hash) != expected {
        return Err(Error(412));
    }
    let id = db::restore_in(&tx, path, source, head.id)?;
    tx.commit()?;
    let mut reply = response(200, id.to_string(), Some(format!("\"ck-{id}-{hash}\"")));
    reply.headers_mut().insert(
        "x-chekakobs-history",
        request.parse().map_err(|_| Error(400))?,
    );
    Ok(reply)
}

fn dispatch(
    db: &mut rusqlite::Connection,
    method: &str,
    path: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Dav<Reply> {
    let expected = field(headers, "if-match")?;
    let create = field(headers, "if-none-match")?;
    if let Some(request) = field(headers, "x-chekakobs-history")? {
        if method == "POST" && create.is_none() && body.is_empty() {
            return restore_history(db, path, request, expected.ok_or(Error(428))?);
        }
        if method != "GET" || create.is_some() {
            return Err(Error(400));
        }
        if path.is_empty() && expected.is_none() {
            let before = request
                .strip_prefix("deleted-")
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|id| *id > 0 && format!("deleted-{id}") == request)
                .ok_or(Error(400))?;
            let page = db::deleted_notes(db, before)?;
            let mut reply = response(
                200,
                serde_json::to_vec(&page).map_err(|_| Error(500))?,
                None,
            );
            reply.headers_mut().insert(
                "x-chekakobs-history",
                request.parse().map_err(|_| Error(400))?,
            );
            return Ok(reply);
        }
        return history(db, path, request, expected);
    }
    match method {
        "PROPFIND" => {
            let children = match field(headers, "depth")? {
                Some("0") => false,
                Some("1") => true,
                _ => return Err(Error(403)),
            };
            let tx = db.transaction()?;
            let item = db::current(&tx, path)?.ok_or(Error(404))?;
            let mut xml = String::from(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">",
            );
            property(&mut xml, &item);
            if children && item.folder {
                for child in db::list(&tx, path)? {
                    property(&mut xml, &child);
                }
            }
            xml.push_str("</D:multistatus>");
            if xml.len() > vault::pair::webdav::MAX_RESPONSE {
                return Err(Error(507));
            }
            let mut reply = response(207, xml, None);
            let mode = db::protection(&tx)?.unwrap_or_else(|| "empty".into());
            reply.headers_mut().insert(
                "x-chekakobs-protection",
                mode.parse().map_err(|_| Error(500))?,
            );
            Ok(reply)
        }
        "GET" => {
            let item = db::current(db, path)?.ok_or(Error(404))?;
            if expected.ok_or(Error(428))? != item.tag() {
                return Err(Error(412));
            }
            Ok(response(200, db::content(db, &item)?, Some(item.tag())))
        }
        "MKCOL" | "DELETE" | "PUT" => {
            let change = match (method, expected, create) {
                ("MKCOL", None, Some("*")) => db::Change::Folder,
                ("DELETE", Some(_), None) => db::Change::Delete,
                ("PUT", None, Some("*")) | ("PUT", Some(_), None) => db::Change::Put(body),
                _ => return Err(Error(428)),
            };
            let entry = db::change(db, path, expected, change)?;
            if method == "DELETE" {
                return Ok(response(204, Bytes::new(), None));
            }
            Ok(response(
                if expected.is_some() { 204 } else { 201 },
                Bytes::new(),
                Some(entry.tag()),
            ))
        }
        _ => Err(Error(405)),
    }
}

async fn process(req: Request<Incoming>, db: Store, secret: [u8; 32], public: bool) -> Dav<Reply> {
    let authorization = field(req.headers(), "authorization")?.unwrap_or("");
    let actual: [u8; 32] = Sha256::digest(authorization.as_bytes()).into();
    let reading = public
        && matches!(req.method().as_str(), "GET" | "HEAD")
        && !req.headers().contains_key("x-chekakobs-review");
    if !reading && !bool::from(actual.ct_eq(&secret)) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        return Err(Error(401));
    }
    if req.uri().authority().is_some()
        || req.uri().query().is_some()
        || req.headers().contains_key("content-encoding")
    {
        return Err(Error(400));
    }
    if public {
        return super::site::process(req, db).await;
    }
    let raw = req
        .uri()
        .path()
        .strip_prefix("/vault")
        .filter(|s| s.starts_with('/'))
        .ok_or(Error(404))?;
    let path = vault::pair::webdav::server_path(raw).map_err(|_| Error(400))?;
    let method = req.method().as_str().to_owned();
    if raw.ends_with('/')
        && !matches!(method.as_str(), "PROPFIND" | "MKCOL")
        && !(raw == "/" && method == "GET" && req.headers().contains_key("x-chekakobs-history"))
    {
        return Err(Error(405));
    }
    let limit = match method.as_str() {
        "PUT" => vault::pair::webdav::MAX_STORED_FILE,
        "PROPFIND" => 16384,
        "MKCOL" | "GET" | "DELETE" | "POST" => 0,
        _ => return Err(Error(405)),
    };
    let (mut parts, stream) = req.into_parts();
    parts.headers.remove("authorization");
    let bytes = Limited::new(stream, limit)
        .collect()
        .await
        .map_err(|_| Error(413))?
        .to_bytes();
    tokio::task::spawn_blocking(move || {
        let mut db = db.lock().map_err(|_| Error(500))?;
        dispatch(&mut db, &method, &path, &parts.headers, &bytes)
    })
    .await
    .map_err(|_| Error(500))?
}
pub(super) async fn handle(
    req: Request<Incoming>,
    db: Store,
    secret: [u8; 32],
    public: bool,
) -> Result<Reply, std::convert::Infallible> {
    let review = public
        && req.uri().path() == "/index.html"
        && req.headers().contains_key("x-chekakobs-review");
    let mut reply = process(req, db, secret, public)
        .await
        .unwrap_or_else(|e| response(e.0, Bytes::new(), None));
    if review {
        reply
            .headers_mut()
            .insert("x-chekakobs-publish", "1".parse().unwrap());
    }
    Ok(reply)
}

#[cfg(test)]
#[test]
fn deleted_note_history_is_read_only_and_bound_to_path_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = db::open(&dir.path().join("sync"), true).unwrap();
    let note = db::change(&mut db, "A.md", None, db::Change::Put(b"one"))
        .ok()
        .unwrap();
    let tag = note.tag();
    db::change(&mut db, "A.md", Some(&tag), db::Change::Delete)
        .ok()
        .unwrap();
    let mut headers = HeaderMap::new();
    let field = "x-chekakobs-history";
    headers.insert(field, "list".parse().unwrap());
    let mut request = |method, path, headers: &HeaderMap| {
        dispatch(&mut db, method, path, headers, &[]).map_err(|e| e.0)
    };
    let list = request("GET", "A.md", &headers).unwrap();
    assert_eq!(list.headers()[field], "list");
    assert_eq!(request("DELETE", "A.md", &headers).err(), Some(400));
    headers.insert(field, note.id.to_string().parse().unwrap());
    assert_eq!(request("GET", "A.md", &headers).err(), Some(428));
    headers.insert("if-match", "stale".parse().unwrap());
    assert_eq!(request("GET", "A.md", &headers).err(), Some(412));
    headers.insert("if-match", tag.parse().unwrap());
    assert_eq!(request("GET", "B.md", &headers).err(), Some(404));
    let version = request("GET", "A.md", &headers).unwrap();
    assert_eq!(version.headers()["etag"], tag.as_str());
    assert_eq!(version.status(), 200);
}

#[test]
fn restore_rechecks_deletion_and_refuses_replayed_or_mismatched_review() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = db::open(&dir.path().join("sync"), true).unwrap();
    let path = "A.md";
    let first = db::change(&mut db, path, None, db::Change::Put(b"one"))
        .ok()
        .unwrap();
    let second = db::change(&mut db, path, Some(&first.tag()), db::Change::Put(b"two"))
        .ok()
        .unwrap();
    let review = |db: &rusqlite::Connection| {
        history_head(db, path).ok().flatten().unwrap().restore_tag(
            path,
            first.id,
            first.digest.as_deref().unwrap(),
        )
    };
    let outdated = review(&db);
    db::change(&mut db, path, Some(&second.tag()), db::Change::Delete)
        .ok()
        .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-chekakobs-history",
        format!("restore-{}", first.id).parse().unwrap(),
    );
    assert_eq!(
        dispatch(&mut db, "POST", path, &headers, &[])
            .err()
            .unwrap()
            .0,
        428
    );
    headers.insert("if-match", outdated.parse().unwrap());
    assert_eq!(
        dispatch(&mut db, "POST", path, &headers, &[])
            .err()
            .unwrap()
            .0,
        412
    );
    headers.insert("if-match", review(&db).parse().unwrap());
    assert!(dispatch(&mut db, "POST", path, &headers, b"other").is_err());
    assert!(db::current(&db, path).ok().unwrap().is_none());
    let result = dispatch(&mut db, "POST", path, &headers, &[]).ok().unwrap();
    let head = db::current(&db, path).ok().flatten().unwrap();
    assert_eq!(result.headers()["etag"], head.tag().as_str());
    assert_eq!(db::content(&db, &head).ok().unwrap(), b"one");
    assert_eq!(
        dispatch(&mut db, "POST", path, &headers, &[])
            .err()
            .unwrap()
            .0,
        412
    );
    assert_eq!(db::current(&db, path).ok().flatten().unwrap().id, head.id);
}
