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

fn dispatch(
    db: &mut rusqlite::Connection,
    method: &str,
    path: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Dav<Reply> {
    let expected = field(headers, "if-match")?;
    let create = field(headers, "if-none-match")?;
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
    if raw.ends_with('/') && !matches!(method.as_str(), "PROPFIND" | "MKCOL") {
        return Err(Error(405));
    }
    let limit = match method.as_str() {
        "PUT" => vault::pair::webdav::MAX_STORED_FILE,
        "PROPFIND" => 16384,
        "MKCOL" | "GET" | "DELETE" => 0,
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
