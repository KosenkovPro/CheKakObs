//! S3 bucket listing and AWS Signature Version 4. Network I/O is owned by
//! the desktop client. No signed URL or credentials are stored in the journal.
use super::*;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use std::fmt::Write;

const BAD: &str = "Некорректный или неполный список S3. Передача остановлена";
const KEY: &str = "Проверьте регион, префикс и ключи доступа S3";
const TOO_MANY: &str = "Слишком много объектов S3. Ограничьте папку префиксом";
const COLLISION: &str = "Пути объектов S3 несовместимы с Windows или совпадают";

pub struct S3 {
    bucket: Endpoint,
    prefix: String,
    region: String,
    access: String,
    secret: String,
    token: String,
}

pub struct S3Request {
    pub method: &'static str,
    pub url: String,
    pub headers: BTreeMap<&'static str, String>,
}

fn encode(value: &str, path: bool) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || (path && b == b'/') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn mac(key: &[u8], text: &str) -> Result<[u8; 32]> {
    let mut h = Hmac::<Sha256>::new_from_slice(key).map_err(|_| KEY)?;
    h.update(text.as_bytes());
    Ok(h.finalize().into_bytes().into())
}

fn valid_tag(s: &str) -> bool {
    s.len() > 2
        && s.len() <= 256
        && s.starts_with('"')
        && s.ends_with('"')
        && s.as_bytes()[1..s.len() - 1]
            .iter()
            .all(|c| c.is_ascii_graphic() && *c != b'"')
}

impl S3 {
    pub fn new(
        bucket: &Endpoint,
        region: String,
        prefix: String,
        access: String,
        secret: String,
        token: String,
    ) -> Result<Self> {
        if region.is_empty()
            || region.len() > 64
            || !region
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || access.is_empty()
            || access.len() > 256
            || !access
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            || secret.is_empty()
            || !secret
                .bytes()
                .chain(token.bytes())
                .all(|b| b.is_ascii_graphic())
            || prefix.len() > 1023
            || prefix.starts_with('/')
            || prefix.contains('\\')
            || prefix.chars().any(char::is_control)
        {
            return Err(KEY.into());
        }
        let mut prefix = prefix.strip_suffix('/').unwrap_or(&prefix).to_owned();
        if !prefix.is_empty() {
            if prefix
                .split('/')
                .any(|p| p.is_empty() || p.starts_with('.'))
            {
                return Err(KEY.into());
            }
            prefix.push('/');
        }
        Ok(Self {
            bucket: bucket.clone(),
            prefix,
            region,
            access,
            secret,
            token,
        })
    }

    pub fn account(&self) -> String {
        format!("s3\0{}\0{}\0{}", self.region, self.prefix, self.access)
    }

    fn sign(
        &self,
        method: &'static str,
        key: &str,
        query: &str,
        tag: Option<&str>,
        body: &[u8],
    ) -> Result<S3Request> {
        let root = &self.bucket.root;
        let host = &root[url::Position::BeforeHost..url::Position::AfterPort];
        let base = path_parts(root.path())?.join("/");
        let path = if base.is_empty() {
            format!("/{key}")
        } else {
            format!("/{base}/{key}")
        };
        let path = encode(&path, true);
        let mut url = format!("https://{host}{path}");
        if !query.is_empty() {
            url.push('?');
            url.push_str(query);
        }
        let now = jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .strftime("%Y%m%dT%H%M%SZ")
            .to_string();
        let day = &now[..8];
        let payload = hex(&Sha256::digest(body));
        let mut headers = BTreeMap::from([
            ("host", host.to_owned()),
            ("x-amz-date", now.clone()),
            ("x-amz-content-sha256", payload.clone()),
        ]);
        if !self.token.is_empty() {
            headers.insert("x-amz-security-token", self.token.clone());
        }
        if method == "PUT" {
            headers.insert("content-type", "application/octet-stream".to_owned());
            if tag.is_none() {
                headers.insert("if-none-match", "*".to_owned());
            }
        }
        if let Some(tag) = tag {
            if !valid_tag(tag) {
                return Err(BAD.into());
            }
            headers.insert("if-match", tag.to_owned());
        }
        let signed = headers.keys().copied().collect::<Vec<_>>().join(";");
        let mut fields = String::new();
        for (k, v) in &headers {
            let _ = writeln!(fields, "{k}:{v}");
        }
        let canonical = format!("{method}\n{path}\n{query}\n{fields}\n{signed}\n{payload}");
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let text = format!(
            "AWS4-HMAC-SHA256\n{now}\n{scope}\n{}",
            hex(&Sha256::digest(canonical.as_bytes()))
        );
        let date_key = mac(format!("AWS4{}", self.secret).as_bytes(), day)?;
        let region_key = mac(&date_key, &self.region)?;
        let signing_key = mac(&mac(&region_key, "s3")?, "aws4_request")?;
        let signature = hex(&mac(&signing_key, &text)?);
        headers.insert("authorization",format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}",self.access));
        Ok(S3Request {
            method,
            url,
            headers,
        })
    }

    pub fn object(
        &self,
        method: &'static str,
        url: &str,
        tag: Option<&str>,
        body: &[u8],
    ) -> Result<S3Request> {
        if !matches!(
            (method, tag),
            ("GET" | "DELETE", Some(_)) | ("HEAD", None) | ("PUT", _)
        ) || (method != "PUT" && !body.is_empty())
        {
            return Err(BAD.into());
        }
        let suffix = url.strip_prefix(self.bucket.root.as_str()).ok_or(BAD)?;
        let path = suffix
            .split('/')
            .map(decode)
            .collect::<Result<Vec<_>>>()?
            .join("/");
        if self.bucket.file_url(&path)?.as_str() != url {
            return Err(BAD.into());
        }
        let key = format!("{}{path}", self.prefix);
        if key.len() > 1024 {
            return Err("Путь S3 длиннее 1024 байт".into());
        }
        self.sign(method, &key, "", tag, body)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    pub fn compare(
        &self,
        local: &crate::Vault,
        selection: &Selection,
        attachments: bool,
        previous: Option<&Inventory>,
        requested: &[Transfer],
        check: impl Fn() -> Result<()>,
        list: impl FnMut(S3Request) -> Result<Vec<u8>>,
        get: impl FnMut(&str, &str, usize) -> Result<Vec<u8>>,
    ) -> Result<Inventory> {
        self.bucket.compare_listing(
            local,
            &self.account(),
            selection,
            attachments,
            previous,
            requested,
            check,
            || self.scan(selection, attachments, list),
            get,
        )
    }
}

fn value<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Result<Option<&'a str>> {
    let mut fields = node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == name);
    let Some(field) = fields.next() else {
        return Ok(None);
    };
    if fields.next().is_some() || field.children().any(|n| !n.is_text()) {
        return Err(BAD.into());
    }
    Ok(Some(field.text().unwrap_or("")))
}

fn decoded(raw: &str) -> Result<String> {
    for (i, _) in raw.match_indices('%') {
        if raw
            .as_bytes()
            .get(i + 1..i + 3)
            .is_none_or(|s| !s.iter().all(u8::is_ascii_hexdigit))
        {
            return Err(BAD.into());
        }
    }
    let text = percent_decode_str(raw).decode_utf8().map_err(|_| BAD)?;
    if text.chars().any(char::is_control) || text.contains('\\') {
        return Err(COLLISION.into());
    }
    Ok(text.into_owned())
}

impl S3 {
    pub fn scan(
        &self,
        selection: &Selection,
        attachments: bool,
        mut list: impl FnMut(S3Request) -> Result<Vec<u8>>,
    ) -> Result<Inventory> {
        let scope = Scope::from_selection(selection)?;
        let mut result = Inventory::default();
        let mut continuation = String::new();
        let mut tokens = BTreeSet::new();
        let mut names = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut bucket = None;
        let mut total = 0usize;
        loop {
            let mut query = String::new();
            if !continuation.is_empty() {
                let _ = write!(
                    query,
                    "continuation-token={}&",
                    encode(&continuation, false)
                );
            }
            let _ = write!(
                query,
                "encoding-type=url&list-type=2&max-keys=1000&prefix={}",
                encode(&self.prefix, false)
            );
            let raw = list(self.sign("GET", "", &query, None, &[])?)?;
            total = total.saturating_add(raw.len());
            if total > 64 * 1024 * 1024 || raw.len() > MAX_RESPONSE {
                return Err(TOO_MANY.into());
            }
            let doc = roxmltree::Document::parse_with_options(
                std::str::from_utf8(&raw).map_err(|_| BAD)?,
                roxmltree::ParsingOptions {
                    nodes_limit: 100_000,
                    ..Default::default()
                },
            )
            .map_err(|_| BAD)?;
            let root = doc.root_element();
            let name = value(root, "Name")?.ok_or(BAD)?;
            if root.tag_name().name() != "ListBucketResult"
                || name.is_empty()
                || bucket.replace(name.to_owned()).is_some_and(|s| s != name)
                || value(root, "EncodingType")? != Some("url")
                || decoded(value(root, "Prefix")?.unwrap_or(""))? != self.prefix
                || value(root, "ContinuationToken")?.unwrap_or("") != continuation
                || root.children().any(|n| {
                    n.is_element()
                        && matches!(
                            n.tag_name().name(),
                            "CommonPrefixes" | "Delimiter" | "Error"
                        )
                })
            {
                return Err(BAD.into());
            }
            let count = value(root, "KeyCount")?
                .ok_or(BAD)?
                .parse::<usize>()
                .map_err(|_| BAD)?;
            let contents = root
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "Contents")
                .collect::<Vec<_>>();
            if count != contents.len() || count > 1000 {
                return Err(BAD.into());
            }
            for object in contents {
                let key = decoded(value(object, "Key")?.ok_or(BAD)?)?;
                let path = key.strip_prefix(&self.prefix).ok_or(BAD)?;
                let size = value(object, "Size")?
                    .ok_or(BAD)?
                    .parse::<u64>()
                    .map_err(|_| BAD)?;
                if key.len() > 1024 || !seen.insert(key.clone()) {
                    return Err(BAD.into());
                }
                if seen.len() > 100_000 {
                    return Err(TOO_MANY.into());
                }
                if path.is_empty() || path.split('/').any(|p| p.starts_with('.')) {
                    result.skipped += 1;
                    continue;
                }
                let directory = path.ends_with('/');
                if directory && size != 0 {
                    return Err(COLLISION.into());
                }
                let path = path.strip_suffix('/').unwrap_or(path);
                self.bucket.file_url(path).map_err(|_| COLLISION)?;
                for end in path
                    .match_indices('/')
                    .map(|(i, _)| i)
                    .chain(std::iter::once(path.len()))
                {
                    let part = &path[..end];
                    let folder = directory || end < path.len();
                    let normalized = path_key(part);
                    let previous = names
                        .entry(normalized)
                        .or_insert_with(|| (part.to_owned(), folder));
                    if previous.0 != part || previous.1 != folder {
                        return Err(COLLISION.into());
                    }
                    if folder && result.collections.insert(part.to_owned()) {
                        result.folders += 1;
                        if result.folders > 4096 {
                            return Err(TOO_MANY.into());
                        }
                    }
                }
                if directory {
                    continue;
                }
                let mut plain_size = Some(size);
                let path = self.bucket.logical_path(path, &mut plain_size)?;
                if scope.excludes(path)
                    || !(path.to_ascii_lowercase().ends_with(".md")
                        || attachments && attachment_path(path))
                {
                    result.skipped += 1;
                    continue;
                }
                let tag = value(object, "ETag")?.filter(|t| valid_tag(t)).ok_or(BAD)?;
                result.files.insert(
                    path.to_owned(),
                    File {
                        comparison: Comparison::Listed,
                        etag: Some(tag.to_owned()),
                        size: plain_size,
                        ..Default::default()
                    },
                );
            }
            let next = value(root, "NextContinuationToken")?;
            match (value(root, "IsTruncated")?, next) {
                (Some("false"), None) => return Ok(result),
                (Some("true"), Some(token))
                    if !token.is_empty()
                        && token.len() <= 4096
                        && count > 0
                        && tokens.len() < 1000
                        && tokens.insert(token.to_owned()) =>
                {
                    continuation = token.to_owned();
                }
                _ => return Err(BAD.into()),
            }
        }
    }
}
