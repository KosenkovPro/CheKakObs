//! Public HTML endpoint. No access to sync tables or to paths in a vault.
use super::dav::{field, response};
use super::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
};
use rusqlite::{Connection, TransactionBehavior, params};
use vault::publish::{EDITION_LIMIT, EDITION_PREFIX};

const INIT: &str = "BEGIN IMMEDIATE;
PRAGMA application_id=0x434b5031;
PRAGMA user_version=1;
CREATE TABLE page(id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL,
 digest TEXT, html BLOB, CHECK((digest IS NULL)=(html IS NULL))) STRICT;
INSERT INTO page VALUES(1,0,NULL,NULL);
COMMIT;";
type Reply = Response<Full<Bytes>>;
pub fn open(root: &Path, create: bool) -> Result<Connection, String> {
    let db = db::open_database(root, create, "publish.sqlite3", 0x434b5031, INIT)?;
    db.execute_batch("PRAGMA secure_delete=ON;")
        .map_err(|e| e.to_string())?;
    Ok(db)
}

fn page(
    db: &mut Connection,
    method: &str,
    expect: Option<&str>,
    create: Option<&str>,
    bytes: Bytes,
) -> Dav<Reply> {
    let read = matches!(method, "GET" | "HEAD");
    let tx = db.transaction_with_behavior(if read {
        TransactionBehavior::Deferred
    } else {
        TransactionBehavior::Immediate
    })?;
    let (version, hash): (i64, Option<String>) =
        tx.query_row("SELECT revision,digest FROM page WHERE id=1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let tag = hash.as_ref().map(|h| format!("\"page-{version}-{h}\""));
    if read {
        let hash = hash.ok_or(Error(404))?;
        let html: Vec<u8> = tx.query_row("SELECT html FROM page WHERE id=1", [], |r| r.get(0))?;
        if db::digest(&html) != hash {
            return Err(Error(500));
        }
        let mut reply = response(200, html, tag);
        let h = reply.headers_mut();
        h.insert("content-type", "text/html; charset=utf-8".parse().unwrap());
        h.insert("referrer-policy", "no-referrer".parse().unwrap());
        h.insert("content-security-policy","default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox".parse().unwrap());
        return Ok(reply);
    }
    match (method, expect, create) {
        ("PUT", None, Some("*")) if tag.is_none() => {}
        ("PUT" | "DELETE", Some(t), None) if tag.as_deref() == Some(t) => {}
        (_, None, None) => return Err(Error(428)),
        _ => return Err(Error(412)),
    }
    if method == "DELETE" {
        tx.execute(
            "UPDATE page SET revision=revision+1,html=NULL,digest=NULL WHERE id=1",
            [],
        )?;
        tx.commit()?;
        return Ok(response(204, Bytes::new(), None));
    }
    let body = std::str::from_utf8(&bytes).map_err(|_| Error(415))?;
    if !body.starts_with(EDITION_PREFIX) || !body.ends_with("</main></body></html>") {
        return Err(Error(415));
    }
    let next = db::digest(&bytes);
    if hash.as_ref() == Some(&next) {
        return Ok(response(204, Bytes::new(), tag));
    }
    tx.execute(
        "UPDATE page SET revision=revision+1,html=?1,digest=?2 WHERE id=1",
        params![bytes.as_ref(), next],
    )?;
    tx.commit()?;
    Ok(response(
        if tag.is_some() { 204 } else { 201 },
        Bytes::new(),
        Some(format!("\"page-{}-{next}\"", version + 1)),
    ))
}

pub async fn process(req: Request<Incoming>, db: Arc<Mutex<Connection>>) -> Dav<Reply> {
    let method = req.method().as_str().to_owned();
    let limit = match (method.as_str(), req.uri().path()) {
        ("GET" | "HEAD", "/" | "/index.html") => 0,
        ("PUT" | "DELETE", "/index.html") => {
            if req.headers().contains_key("origin")
                || field(req.headers(), "x-chekakobs-review")? != Some("1")
            {
                return Err(Error(403));
            }
            if method == "PUT" { EDITION_LIMIT } else { 0 }
        }
        _ => return Err(Error(404)),
    };
    let expected = field(req.headers(), "if-match")?.map(str::to_owned);
    let create = field(req.headers(), "if-none-match")?.map(str::to_owned);
    let bytes = Limited::new(req.into_body(), limit)
        .collect()
        .await
        .map_err(|_| Error(413))?
        .to_bytes();
    tokio::task::spawn_blocking(move || {
        let mut db = db.lock().map_err(|_| Error(500))?;
        page(
            &mut db,
            &method,
            expected.as_deref(),
            create.as_deref(),
            bytes,
        )
    })
    .await
    .map_err(|_| Error(500))?
}
