//! WebDAV collection discovery. The caller owns networking and credentials.
//! Never send a request to an href supplied by the server.
mod journal;
mod protection;
pub use protection::{
    ArchiveKey, MAX_ARCHIVE_NOTE, MAX_STORED_FILE, generate_sync_key, server_key_id,
    server_logical_path,
};
mod git;
pub use git::Git;
mod s3;
pub use s3::{S3, S3Request};
mod links;
use super::path_key;
use super::{Scope, Selection, attachment_path};
use crate::Result;
pub use journal::{Direction, MAX_BATCH, MAX_BYTES, Resolution, Transfer};
use percent_encoding::percent_decode_str;
use roxmltree::Node;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use url::Url;

pub const PROPFIND: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getetag/><D:getcontentlength/></D:prop></D:propfind>"#;
pub const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const INVALID: &str = "Некорректный ответ WebDAV. Список файлов неполный";
const OUTSIDE: &str = "Путь выходит за пределы выбранной папки или недопустим";
const LIMIT: &str = "Превышен лимит синхронизации";

#[derive(Clone)]
pub struct Endpoint {
    root: Url,
    protection: Option<std::sync::Arc<protection::Key>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Comparison {
    #[default]
    Listed,
    LocalOnly,
    RemoteOnly,
    Equal,
    Different,
    LocalChanged,
    RemoteChanged,
    LocalDeleted,
    RemoteDeleted,
    Conflict,
    Draft,
    Unverified,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    missing_history: Option<Box<journal::MissingHistory>>,
    local_digest: Option<String>,
    remote_digest: Option<String>,
    pub interrupted: bool,
    pub preserve_as: Option<String>,
    pub comparison: Comparison,
    pub local_size: Option<u64>,
    pub size: Option<u64>,
    /// Only strong validators are usable for conditional replacement.
    pub etag: Option<String>,
}

#[derive(Default)]
pub struct Inventory {
    pub files: BTreeMap<String, File>,
    pub compared: bool,
    pub git_commit: Option<String>,
    preview: Option<(String, super::MoveLinks)>,
    move_index: Option<Box<crate::Vault>>,
    edits: BTreeMap<String, links::Edit>,
    pub moves: BTreeMap<String, String>,
    recorded_moves: BTreeSet<String>,
    pub deleted_both: usize,
    deleted_paths: BTreeMap<String, String>,
    journal: Option<journal::Session>,
    collections: BTreeSet<String>,
    pub folders: usize,
    pub skipped: usize,
}

fn decode(segment: &str) -> Result<String> {
    for (i, _) in segment.match_indices('%') {
        if !segment
            .as_bytes()
            .get(i + 1..i + 3)
            .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
        {
            return Err(INVALID.into());
        }
    }
    let s = percent_decode_str(segment)
        .decode_utf8()
        .map_err(|_| INVALID)?;
    if s.is_empty()
        || matches!(s.as_ref(), "." | "..")
        || s.contains(['/', '\\'])
        || s.chars().any(char::is_control)
    {
        return Err(OUTSIDE.into());
    }
    Ok(s.into_owned())
}

fn path_parts(raw: &str) -> Result<Vec<String>> {
    let path = raw.strip_prefix('/').ok_or(OUTSIDE)?;
    if path.is_empty() {
        return Ok(Vec::new());
    }
    path.strip_suffix('/')
        .unwrap_or(path)
        .split('/')
        .map(decode)
        .collect()
}

pub(crate) fn checked_url(raw: &str) -> Result<Url> {
    let invalid = "Укажите адрес HTTPS без пароля, параметров и фрагмента";
    if raw.len() > 8192 || raw.contains(['\\', '?', '#']) || raw.chars().any(char::is_control) {
        return Err(invalid.into());
    }
    let (scheme, rest) = raw.split_once("://").ok_or(invalid)?;
    let host = rest.split('/').next().ok_or(invalid)?;
    if !scheme.eq_ignore_ascii_case("https") || host.is_empty() || host.contains('@') {
        return Err(invalid.into());
    }
    // Validate before the URL parser can normalize dot segments.
    if let Some(i) = rest.find('/') {
        path_parts(&rest[i..])?;
    }
    let url = Url::parse(raw).map_err(|_| invalid)?;
    if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
        return Err(invalid.into());
    }
    Ok(url)
}

pub fn server_file_unique(file: &std::fs::File) -> bool {
    crate::reader::unique(file)
}

/// Virtual names only. Never join these to a server filesystem root.
pub fn server_path(raw: &str) -> Result<String> {
    if raw.len() > 8192 || raw.contains(['?', '#', '\\']) || raw.starts_with("//") {
        return Err(OUTSIDE.into());
    }
    let parts = path_parts(raw)?;
    if parts.len() > 64 || parts.iter().any(|p| p.starts_with('.') || !windows_name(p)) {
        return Err(OUTSIDE.into());
    }
    let path = parts.join("/");
    if path.len() > 4096 {
        return Err(OUTSIDE.into());
    }
    Ok(path)
}

pub fn server_content(path: &str, bytes: &[u8]) -> Result<()> {
    if protection::server_envelope(path, bytes)? {
        return Ok(());
    }
    if bytes.len() > journal::MAX_FILE {
        return Err(LIMIT.into());
    }
    if attachment_path(path) {
        return Ok(());
    }
    if !path.to_ascii_lowercase().ends_with(".md") {
        return Err(OUTSIDE.into());
    }
    crate::Vault::decode_note(
        path,
        std::str::from_utf8(bytes).map_err(|_| INVALID)?,
        String::new(),
    )?;
    Ok(())
}

use crate::new_vault::windows_name;

fn child<'a, 'b>(node: Node<'a, 'b>, tag: &str) -> Result<Option<Node<'a, 'b>>> {
    let mut list = node.children().filter(|n| n.has_tag_name(("DAV:", tag)));
    let first = list.next();
    if list.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(first)
}

fn scalar<'a, 'b>(node: Node<'a, 'b>, tag: &str) -> Result<Option<&'a str>> {
    let Some(n) = child(node, tag)? else {
        return Ok(None);
    };
    if n.children().count() > 1 {
        return Err(INVALID.into());
    }
    Ok(n.text().map(str::trim))
}

fn properties(response: Node<'_, '_>) -> Result<(bool, File)> {
    let mut folder = None;
    let mut size = None;
    let mut etag = None;
    for part in response
        .children()
        .filter(|n| n.has_tag_name(("DAV:", "propstat")))
    {
        let code = scalar(part, "status")?
            .and_then(|s| s.split_ascii_whitespace().nth(1))
            .ok_or(INVALID)?;
        if code == "404" {
            continue;
        }
        if code != "200" {
            return Err(INVALID.into());
        }
        let prop = child(part, "prop")?.ok_or(INVALID)?;
        if let Some(kind) = child(prop, "resourcetype")? {
            let collection = child(kind, "collection")?.is_some();
            if kind
                .children()
                .any(|n| n.is_element() && !n.has_tag_name(("DAV:", "collection")))
                || folder.replace(collection).is_some()
            {
                return Err(INVALID.into());
            }
        }
        if let Some(s) = scalar(prop, "getcontentlength")?
            && size
                .replace(s.parse::<u64>().map_err(|_| INVALID)?)
                .is_some()
        {
            return Err(INVALID.into());
        }
        if let Some(s) = scalar(prop, "getetag")?
            && let Some(inner) = s.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
            && s.len() <= 1024
            && inner.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
            && etag.replace(s.to_owned()).is_some()
        {
            return Err(INVALID.into());
        }
    }
    Ok((
        folder.ok_or(INVALID)?,
        File {
            size,
            etag,
            ..Default::default()
        },
    ))
}

impl Endpoint {
    pub fn sync_root(raw: &str) -> Result<String> {
        let endpoint = Self::parse(raw)?;
        if !endpoint.is_sync_server() {
            return Err("Для CheKak Sync нужен адрес HTTPS с путём /vault/".into());
        }
        Ok(endpoint.root.to_string())
    }

    pub fn history_url(&self, path: &str) -> Result<String> {
        if !self.is_sync_server() || !path.to_ascii_lowercase().ends_with(".md") {
            return Err(OUTSIDE.into());
        }
        let url = self.file_url(path)?;
        if server_path(url.path().strip_prefix("/vault").ok_or(OUTSIDE)?)? != path {
            return Err(OUTSIDE.into());
        }
        Ok(url.into())
    }

    pub fn is_sync_server(&self) -> bool {
        self.root.path() == "/vault/"
    }
    pub fn parse(raw: &str) -> Result<Self> {
        let mut root = checked_url(raw.trim())?;
        if path_parts(root.path())?
            .iter()
            .any(|name| name.starts_with('.'))
        {
            return Err("Скрытые папки исключены из синхронизации".into());
        }
        if !root.path().ends_with('/') {
            root.path_segments_mut().map_err(|_| OUTSIDE)?.push("");
        }
        Ok(Self {
            root,
            protection: None,
        })
    }

    fn location(&self, parent: &[String], name: &str) -> Url {
        let mut url = self.root.clone();
        let mut path = url.path_segments_mut().expect("HTTPS base");
        path.pop_if_empty();
        for component in parent {
            path.push(component);
        }
        path.push(name).push("");
        drop(path);
        url
    }

    /// Compare original bytes only when a strong remote validator is available.
    /// No local filename or digest is sent to the server for a local-only row.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    pub fn compare(
        &self,
        local: &crate::Vault,
        account: &str,
        selection: &Selection,
        attachments: bool,
        previous: Option<&Inventory>,
        requested: &[Transfer],
        check: impl Fn() -> Result<()>,
        list: impl FnMut(&str) -> Result<Vec<u8>>,
        get: impl FnMut(&str, &str, usize) -> Result<Vec<u8>>,
    ) -> Result<Inventory> {
        self.compare_listing(
            local,
            account,
            selection,
            attachments,
            previous,
            requested,
            check,
            || self.scan(selection, attachments, list),
            get,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    fn compare_listing(
        &self,
        local: &crate::Vault,
        account: &str,
        selection: &Selection,
        attachments: bool,
        previous: Option<&Inventory>,
        requested: &[Transfer],
        check: impl Fn() -> Result<()>,
        listing: impl FnOnce() -> Result<Inventory>,
        mut get: impl FnMut(&str, &str, usize) -> Result<Vec<u8>>,
    ) -> Result<Inventory> {
        use Comparison::*;
        let session = journal::Session::open(local, self, account)?;
        let _guard = session.lock()?;
        let old = session.read()?;
        let mut next = old.clone();
        let mut inventory = listing()?;
        let scope = Scope::from_selection(selection)?;
        let v = crate::Vault::open_interruptible(&local.root, &check)?;
        if v.root != local.root {
            return Err("Местная папка изменилась".into());
        }
        let drafts = super::drafts(&v)?;
        for path in v.paths.iter().chain(
            v.assets
                .iter()
                .filter(|p| attachments && attachment_path(p)),
        ) {
            check()?;
            if !scope.excludes(path) {
                inventory.files.entry(path.clone()).or_insert_with(|| File {
                    comparison: LocalOnly,
                    ..Default::default()
                });
            }
        }
        // The server can distinguish names Windows treats as identical.
        // Include directory names in conflict-copy and deletion checks too.
        let mut names = BTreeSet::new();
        let mut folders = BTreeMap::new();
        for folder in inventory.collections.iter().chain(v.folders.iter()) {
            check()?;
            let folder = folder.trim_end_matches('/');
            let key = path_key(folder);
            names.insert(key.clone());
            let prior = folders.entry(key).or_insert(Some(folder));
            if *prior != Some(folder) {
                *prior = None;
            }
        }
        for path in inventory.files.keys() {
            check()?;
            for (end, _) in path.match_indices('/') {
                let folder = &path[..end];
                let key = path_key(folder);
                if folders.get(&key).is_some_and(|p| *p != Some(folder)) {
                    return Err(format!("Различия в написании папки Windows · {folder}"));
                }
            }
        }
        drop(folders);
        let mut remaining = 512 * 1024 * 1024usize;
        let previous = previous.filter(|prior| prior.journal.as_ref() == Some(&session));
        let priority = requested
            .iter()
            .map(|t| t.path.as_str())
            .collect::<BTreeSet<_>>();
        let mut ordered = inventory.files.iter_mut().collect::<Vec<_>>();
        if !priority.is_empty() {
            ordered.sort_by_key(|(path, _)| !priority.contains(path.as_str()));
        }
        for (path, file) in ordered {
            check()?;
            if !names.insert(path_key(path)) {
                return Err(format!(
                    "Совпадающие имена файла или папки Windows · {path}"
                ));
            }
            if drafts.contains(&crate::hash(path.as_bytes())) {
                file.comparison = Draft;
                continue;
            }
            let prior = old.common.get(path);
            file.interrupted = old.pending.contains_key(path);
            match super::stamp(&v, path) {
                Ok(Some(stamp)) => {
                    file.local_size = Some(stamp.length as u64);
                    file.local_digest = Some(stamp.digest);
                }
                Ok(None) if file.comparison == Listed => {}
                _ => {
                    file.comparison = Unverified;
                    continue;
                }
            }
            if file.comparison == LocalOnly {
                if let Some(base) = prior {
                    file.comparison = if Some(base) == file.local_digest.as_ref() {
                        RemoteDeleted
                    } else {
                        Conflict
                    };
                }
                continue;
            }
            file.comparison = Unverified;
            let Some(tag) = file.etag.as_deref() else {
                continue;
            };
            // Never reuse a digest for the files being written. For other rows a
            // strong validator is scoped to the same account, collection and path.
            let cached = previous
                .and_then(|prior| prior.files.get(path))
                .filter(|old| {
                    !priority.contains(path.as_str())
                        && old.etag == file.etag
                        && old.size.is_some()
                        && (file.size.is_none() || file.size == old.size)
                });
            let digest = if let Some(old) = cached
                && let Some(digest) = &old.remote_digest
            {
                file.size = old.size;
                digest.clone()
            } else {
                let limit = remaining.min(journal::MAX_FILE);
                if file.size.is_some_and(|s| s > limit as u64)
                    || (limit == 0 && file.size != Some(0))
                {
                    continue;
                }
                let bytes =
                    self.read_object(path, tag, file.size.map_or(limit, |s| s as usize), &mut get)?;
                if bytes.len() > limit || file.size.is_some_and(|s| s != bytes.len() as u64) {
                    return Err(INVALID.into());
                }
                remaining -= bytes.len();
                file.size = Some(bytes.len() as u64);
                crate::hash(&bytes)
            };
            file.comparison = match (&file.local_digest, prior) {
                (Some(local), _) if *local == digest => {
                    next.deleted.remove(path);
                    next.common.insert(path.clone(), digest.clone());
                    next.pending.remove(path);
                    file.interrupted = false;
                    Equal
                }
                (None, None) => RemoteOnly,
                (None, Some(base)) if *base == digest => LocalDeleted,
                (Some(_), None) => Different,
                (Some(local), Some(base)) if local == base => RemoteChanged,
                (Some(_), Some(base)) if *base == digest => LocalChanged,
                _ => Conflict,
            };
            file.remote_digest = Some(digest);
        }
        check()?;
        for (path, pending) in &next.pending {
            if let Some(file) = inventory.files.get_mut(path)
                && file.direction().is_some()
                && !pending.matches(file)
            {
                file.comparison = Conflict;
            }
        }
        // Bind a manual restoration to both the compared bytes and the exact
        // history that caused this row to be unsuitable for an ordinary retry.
        for (path, file) in &mut inventory.files {
            if file.restore_direction().is_some() {
                file.missing_history = Some(Box::new(old.missing_history(path)));
            }
        }
        // An interrupted first copy may have no baseline at all. Retire its
        // queue record only after checking both namespaces in the same scope.
        for path in old
            .common
            .keys()
            .chain(old.pending.keys().filter(|p| !old.common.contains_key(*p)))
        {
            check()?;
            if inventory.files.contains_key(path)
                || scope.excludes(path)
                || (!attachments && attachment_path(path))
                || drafts.contains(&crate::hash(path.as_bytes()))
                || names.contains(&path_key(path))
                || inventory.collections.contains(path)
                || self.file_url(path).is_err()
                || !matches!(super::stamp(&v, path), Ok(None))
            {
                continue;
            }
            next.pending.remove(path);
            if let Some(digest) = next.common.remove(path) {
                next.deleted.insert(path.clone(), digest);
            }
        }
        inventory.deleted_both = next
            .deleted
            .keys()
            .filter(|path| {
                !scope.excludes(path)
                    && (attachments || !attachment_path(path))
                    && !inventory.files.contains_key(*path)
            })
            .count();

        // A conflict copy is an explicit choice, never selected by a page or retry action.
        let mut copies = Vec::new();
        for (path, file) in &inventory.files {
            if !matches!(file.comparison, Conflict | Different)
                || file.remote_digest.is_none()
                || file.local_size.is_none_or(|n| n > journal::MAX_FILE as u64)
            {
                continue;
            }
            let Some(digest) = file.local_digest.as_ref() else {
                continue;
            };
            let Some((base, ext)) = path.rsplit_once('.') else {
                continue;
            };
            let copy = format!("{base} (local-{}).{ext}", &digest[..12]);
            if self.file_url(&copy).is_err()
                || scope.excludes(&copy)
                || drafts.contains(&crate::hash(copy.as_bytes()))
                || inventory.collections.contains(&copy)
            {
                continue;
            }
            let occupied = names.contains(&path_key(&copy));
            if occupied
                && !inventory.files.get(&copy).is_some_and(|other| {
                    matches!(other.comparison, LocalOnly | Equal)
                        && other.local_digest.as_ref() == Some(digest)
                })
            {
                continue;
            }
            copies.push((path.clone(), copy));
        }
        for (path, copy) in copies {
            if let Some(file) = inventory.files.get_mut(&path) {
                file.preserve_as = Some(copy);
            }
        }
        check()?;
        inventory.detect_moves(&old);
        inventory.recover_moves(&mut next);
        // Keep the index from this comparison, including excluded names.
        // Never use it to expand the set of files read or transferred.
        inventory.move_index = (!inventory.moves.is_empty()).then(|| Box::new(v));
        session.store(&old, &next)?;
        inventory.deleted_paths = next.deleted;
        inventory.journal = Some(session);
        inventory.compared = true;
        Ok(inventory)
    }

    pub fn scan(
        &self,
        selection: &Selection,
        attachments: bool,
        mut request: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Inventory> {
        let scope = Scope::from_selection(selection)?;
        let mut result = Inventory::default();
        let mut queue = VecDeque::from([(self.root.clone(), Vec::<String>::new())]);
        let mut total = 0usize;
        let mut entries = 0usize;
        while let Some((url, parent)) = queue.pop_front() {
            let body = request(url.as_str())?;
            total = total.saturating_add(body.len());
            if body.len() > MAX_RESPONSE || total > 64 * 1024 * 1024 {
                return Err(LIMIT.into());
            }
            let xml = std::str::from_utf8(&body).map_err(|_| INVALID)?;
            let doc = roxmltree::Document::parse_with_options(
                xml,
                roxmltree::ParsingOptions {
                    allow_dtd: false,
                    nodes_limit: 300_000,
                    ..Default::default()
                },
            )
            .map_err(|_| INVALID)?;
            let root = doc.root_element();
            if !root.has_tag_name(("DAV:", "multistatus")) {
                return Err(INVALID.into());
            }
            let base = path_parts(url.path())?;
            let mut names = BTreeSet::new();
            let mut found_self = false;
            for response in root
                .children()
                .filter(|n| n.has_tag_name(("DAV:", "response")))
            {
                let href = scalar(response, "href")?.ok_or(INVALID)?;
                if href.len() > 8192 || href.contains(['?', '#']) {
                    return Err(OUTSIDE.into());
                }
                let parts = if href.starts_with('/') {
                    path_parts(href)?
                } else {
                    let absolute = checked_url(href)?;
                    if absolute.origin() != self.root.origin() {
                        return Err(OUTSIDE.into());
                    }
                    path_parts(absolute.path())?
                };
                let relative = parts.strip_prefix(base.as_slice()).ok_or(OUTSIDE)?;
                if relative.is_empty() {
                    if found_self || !properties(response)?.0 {
                        return Err(INVALID.into());
                    }
                    found_self = true;
                    continue;
                }
                let [name] = relative else {
                    return Err(OUTSIDE.into());
                };
                entries += 1;
                if entries > 100_000 {
                    return Err(LIMIT.into());
                }
                if name.starts_with('.') {
                    result.skipped += 1;
                    continue;
                }
                if !windows_name(name) || !names.insert(path_key(name)) {
                    return Err(
                        "WebDAV содержит несовместимые с Windows или совпадающие имена".into(),
                    );
                }
                let mut components = parent.clone();
                components.push(name.clone());
                let path = components.join("/");
                if path.len() > 4096 || components.len() > 64 {
                    return Err(LIMIT.into());
                }
                let (folder, file) = properties(response)?;
                if folder {
                    if scope.folders.contains(&super::path_key(&path)) {
                        result.skipped += 1;
                        continue;
                    }
                    result.collections.insert(path.clone());
                    result.folders += 1;
                    if result.folders > 4096 {
                        return Err(LIMIT.into());
                    }
                    let next = self.location(&parent, name);
                    if next.as_str().len() > 8192 {
                        return Err(LIMIT.into());
                    }
                    queue.push_back((next, components));
                } else {
                    let mut file = file;
                    let path = self.logical_path(&path, &mut file.size)?;
                    if !scope.excludes(path)
                        && (path.to_ascii_lowercase().ends_with(".md")
                            || attachments && attachment_path(path))
                    {
                        if result.files.insert(path.to_owned(), file).is_some() {
                            return Err(INVALID.into());
                        }
                    } else {
                        result.skipped += 1;
                    }
                }
            }
            if !found_self {
                return Err(INVALID.into());
            }
        }
        Ok(result)
    }
}
