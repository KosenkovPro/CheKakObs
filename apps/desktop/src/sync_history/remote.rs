//! One authenticated HTTPS session per history window. Only the server password
//! participates in HTTP authorization. Archive keys stay in the local reader.
use super::{Arc, ArchiveKey, Snapshot, SyncHistory};
use base64::Engine;
use std::sync::Mutex;
use ureq::http::{HeaderValue, Request};
use vault::{
    Result,
    pair::webdav::{Endpoint, MAX_ARCHIVE_NOTE, server_content},
};

const INVALID: &str = "Сервер не подтвердил версию CheKak Sync. Обновите список";

use crate::sync_archive::VersionList as List;

impl List {
    fn parse(bytes: &[u8], path: &str) -> Result<Self> {
        let list: Self = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        if list.head.as_ref().is_some_and(|head| {
            head.id <= 0
                || match (&head.hash, list.versions.first()) {
                    (Some(hash), Some((id, _, latest))) => head.id != *id || hash != latest,
                    (None, Some((id, _, _))) => head.id <= *id,
                    (Some(_), None) => true,
                    (None, None) => false,
                }
        }) || list.path != path
            || list.versions.len() > 100_000
            || list
                .key_id
                .as_ref()
                .is_some_and(|s| s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
            || list.versions.windows(2).any(|p| p[0].0 <= p[1].0)
            || list.versions.iter().any(|(id, _, hash)| {
                *id <= 0 || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            return Err(INVALID.into());
        }
        Ok(list)
    }
}

#[derive(Clone)]
pub(super) struct Restore {
    pub source: i64,
    pub current: i64,
    pub deleted: bool,
    tag: String,
    hash: String,
}

pub(super) struct Session {
    agent: ureq::Agent,
    root: String,
    url: String,
    authorization: HeaderValue,
    list: Mutex<Option<Arc<List>>>,
}

impl Session {
    pub(super) fn new(root: &str, path: &str, password: &str) -> Result<Self> {
        let root = Endpoint::sync_root(root)?;
        if (password.trim().starts_with("ck1_")
            && ArchiveKey::from_reader(password.trim().as_bytes()).is_ok())
            || password.len() < 24
            || password.len() > 512
            || password.chars().any(char::is_control)
        {
            return Err("Проверьте пароль сервера CheKak Sync".into());
        }
        let url = Self::location(&root, path)?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(format!("ckobs:{password}"));
        let mut authorization =
            HeaderValue::from_str(&format!("Basic {encoded}")).map_err(|_| INVALID)?;
        authorization.set_sensitive(true);
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .build()
            .new_agent();
        Ok(Self {
            agent,
            root,
            url,
            authorization,
            list: Mutex::new(None),
        })
    }

    fn location(root: &str, path: &str) -> Result<String> {
        if path.is_empty() {
            return Ok(root.to_owned());
        }
        SyncHistory::validate_path(path)?;
        Endpoint::parse(root)?.history_url(path)
    }

    pub(super) fn at(&self, path: &str) -> Result<Self> {
        Ok(Self {
            root: self.root.clone(),
            url: Self::location(&self.root, path)?,
            agent: self.agent.clone(),
            authorization: self.authorization.clone(),
            list: Mutex::new(None),
        })
    }

    pub(super) fn deleted(&self, before: i64) -> Result<Snapshot> {
        use crate::sync_archive::{DELETED_PAGE, DeletedPage};
        if self.url != self.root {
            return Err(INVALID.into());
        }
        let bytes = self.get(&format!("deleted-{before}"), None, 1024 * 1024)?;
        let page: DeletedPage = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if page.entries.len() > DELETED_PAGE || (page.more && page.entries.len() != DELETED_PAGE) {
            return Err(INVALID.into());
        }
        let mut upper = before;
        let mut paths = std::collections::HashSet::new();
        for row in &page.entries {
            if row.deletion >= upper
                || row.version <= 0
                || row.version >= row.deletion
                || row.path.is_empty()
                || !paths.insert(&row.path)
            {
                return Err(INVALID.into());
            }
            Self::location(&self.root, &row.path)?;
            upper = row.deletion;
        }
        Ok(Snapshot {
            deleted: Some(page),
            ..Default::default()
        })
    }

    fn get(&self, request: &str, tag: Option<&str>, limit: usize) -> Result<Vec<u8>> {
        self.request(request, tag, limit, None)
    }

    pub(super) fn restore(&self, plan: &Restore) -> Result<i64> {
        let bytes = self.request(
            &format!("restore-{}", plan.source),
            Some(&plan.tag),
            20,
            Some(plan),
        )?;
        std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| INVALID.into())
    }

    fn request(
        &self,
        request: &str,
        tag: Option<&str>,
        limit: usize,
        restore: Option<&Restore>,
    ) -> Result<Vec<u8>> {
        let mut req = Request::builder()
            .method(if restore.is_some() { "POST" } else { "GET" })
            .uri(&self.url)
            .header("Accept-Encoding", "identity")
            .header("Authorization", self.authorization.clone())
            .header("X-CheKakObs-History", request);
        if let Some(tag) = tag {
            req = req.header("If-Match", tag);
        }
        let mut res = self
            .agent
            .run(req.body(()).map_err(|_| INVALID)?)
            .map_err(|e| match e {
                ureq::Error::StatusCode(401) => "Проверьте пароль CheKak Sync",
                ureq::Error::StatusCode(428) => {
                    "Сервер не поддерживает историю. Обновите CheKak Sync"
                }
                ureq::Error::StatusCode(404 | 412) => INVALID,
                ureq::Error::StatusCode(409) => "Проверьте папку и имя на сервере CheKak Sync",
                _ if restore.is_some() => {
                    "Результат восстановления неизвестен. Обновите список версий"
                }
                _ => "Не удалось получить историю CheKak Sync по HTTPS",
            })?;
        let one = |name: &str, value: &str| {
            let mut fields = res.headers().get_all(name).iter();
            fields
                .next()
                .is_some_and(|v| v.as_bytes() == value.as_bytes())
                && fields.next().is_none()
        };
        if res.status().as_u16() != 200
            || !one("x-chekakobs-history", request)
            || (restore.is_none() && tag.is_some_and(|tag| !one("etag", tag)))
            || res.headers().contains_key("content-encoding")
        {
            return Err(INVALID.into());
        }
        let bytes = res
            .body_mut()
            .with_config()
            .limit(limit as u64)
            .read_to_vec()
            .map_err(|_| INVALID)?;
        if let Some(plan) = restore {
            let id = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|id| *id > plan.current)
                .ok_or(INVALID)?;
            let etag = format!("\"ck-{id}-{}\"", plan.hash);
            let mut tags = res.headers().get_all("etag").iter();
            if !tags.next().is_some_and(|t| t.as_bytes() == etag.as_bytes())
                || tags.next().is_some()
            {
                return Err(INVALID.into());
            }
        }
        Ok(bytes)
    }

    pub(super) fn load(
        &self,
        path: &str,
        key: Option<Arc<ArchiveKey>>,
        target: Option<i64>,
        deletion: Option<i64>,
        compare: bool,
    ) -> Result<Snapshot> {
        let cached = self.list.lock().map_err(|_| INVALID)?.clone();
        let list = match cached.filter(|_| target.is_some()) {
            Some(data) => data,
            None => Arc::new(List::parse(
                &self.get("list", None, 12 * 1024 * 1024)?,
                path,
            )?),
        };
        if let Some(id) = deletion
            && (!list
                .head
                .as_ref()
                .is_some_and(|h| h.id == id && h.hash.is_none())
                || list.versions.first().map(|v| v.0) != target)
        {
            return Err("Удаление больше не актуально. Обновите список удалённых заметок".into());
        }
        if key
            .as_ref()
            .is_some_and(|k| Some(k.id()) != list.key_id.as_deref())
        {
            return Err("Ключ не соответствует архиву CheKak Sync".into());
        }
        let versions = list
            .versions
            .iter()
            .map(|(id, time, _)| (*id, *time))
            .collect();
        let encrypted = list.key_id.is_some();
        let mut snapshot = Snapshot::from_versions(
            versions,
            encrypted && key.is_none(),
            target,
            compare,
            |index| {
                let (id, _, hash) = &list.versions[index];
                let tag = format!("\"ck-{id}-{hash}\"");
                let limit = if encrypted {
                    MAX_ARCHIVE_NOTE
                } else {
                    8 * 1024 * 1024
                };
                let bytes = self.get(&id.to_string(), Some(&tag), limit)?;
                if crate::sync_archive::digest(&bytes) != *hash {
                    return Err(INVALID.into());
                }
                let raw = match &key {
                    Some(key) => key.open_note(path, bytes)?,
                    None => bytes,
                };
                server_content(path, &raw)?;
                String::from_utf8(raw).map_err(|_| INVALID.into())
            },
        )?;
        if !compare
            && !snapshot.locked
            && snapshot.read_error.is_none()
            && let Some(i) = snapshot.selected
            && let Some(head) = &list.head
        {
            let (source, _, hash) = &list.versions[i];
            if head.hash.as_ref() != Some(hash) {
                snapshot.restore = Some(Restore {
                    source: *source,
                    current: head.id,
                    deleted: head.hash.is_none(),
                    tag: head.restore_tag(path, *source, hash),
                    hash: hash.clone(),
                });
            }
        }
        // Keep the displayed version numbers and their validators together.
        *self.list.lock().map_err(|_| INVALID)? = Some(list);
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::{List, Session};
    #[test]
    fn history_rejects_mismatched_metadata_before_reading_contents() {
        let hash = "a".repeat(64);
        let mut data = serde_json::json!({"path":"A.md","versions":[[4,12,hash],[1,11,hash]]});
        let parse = |v: &serde_json::Value| List::parse(&serde_json::to_vec(v).unwrap(), "A.md");
        assert!(parse(&data).is_ok());
        for (field, invalid) in [
            ("/path", serde_json::json!("B.md")),
            ("/versions/1/0", serde_json::json!(4)),
            ("/versions/0/0", serde_json::json!(0)),
            ("/versions/1/2", serde_json::json!("invalid")),
        ] {
            let mut bad = data.clone();
            *bad.pointer_mut(field).unwrap() = invalid;
            assert!(parse(&bad).is_err());
        }
        data["head"] = serde_json::json!({"id":4,"hash":null});
        assert!(parse(&data).is_err());
        data["head"] = serde_json::json!({"id":5,"hash":null});
        assert!(parse(&data).is_ok());
        data["keyId"] = serde_json::json!("wrong");
        assert!(parse(&data).is_err());
        let key = format!(" {} ", vault::pair::webdav::generate_sync_key().unwrap());
        assert!(Session::new("https://example.org/vault/", "A.md", &key).is_err());
    }
}
