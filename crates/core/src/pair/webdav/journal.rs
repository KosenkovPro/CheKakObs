type FetchObject<'a> = dyn FnMut(&str, &str, usize) -> Result<Vec<u8>> + 'a;

use super::*;
use crate::pair::{Phase, Progress, Stamp, has_draft, media, stamp};
use crate::{Vault, err, hash, preferences};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) const MAX_FILE: usize = 32 * 1024 * 1024;
const STALE: &str = "Версии или параметры изменились. Повторите сравнение";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pending {
    direction: Direction,
    source: String,
    destination: Option<String>,
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_id: Option<String>,
    pub(super) common: BTreeMap<String, String>,
    #[serde(default)]
    pub(super) deleted: BTreeMap<String, String>,
    pub(super) pending: BTreeMap<String, Pending>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    moving: BTreeMap<String, MoveIntent>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveIntent {
    target: String,
    digest: String,
    direction: Direction,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Session(PathBuf, Option<String>);

impl Session {
    pub(super) fn open(v: &Vault, endpoint: &Endpoint, account: &str) -> Result<Self> {
        let key = [
            hash(v.root.as_os_str().as_encoded_bytes()),
            hash(endpoint.root.as_str().as_bytes()),
            hash(account.as_bytes()),
        ]
        .join("-");
        Ok(Self(
            v.state_dir("webdav", Path::new(&key))?,
            endpoint.key_id().map(str::to_owned),
        ))
    }
    pub(super) fn lock(&self) -> Result<std::fs::File> {
        Vault::writer(&self.0.join("operation"))
    }
    pub(super) fn read(&self) -> Result<Journal> {
        let journal: Journal = preferences::read(&self.0)?;
        if journal.key_id != self.1 && journal != Journal::default() {
            return Err(
                "Ключ или режим шифрования отличается от сохранённой истории синхронизации".into(),
            );
        }
        Ok(journal)
    }
    pub(super) fn store(&self, before: &Journal, after: &Journal) -> Result<()> {
        if before == after {
            return Ok(());
        }
        // Preserve the mode even when all live files have been removed.
        if after.key_id == self.1 {
            return preferences::store(&self.0, before, after);
        }
        let mut pinned = after.clone();
        pinned.key_id = self.1.clone();
        preferences::store(&self.0, before, &pinned)
    }
}

impl Pending {
    pub(super) fn matches(&self, file: &File) -> bool {
        let (source, destination) = match self.direction {
            Direction::Upload => (&file.local_digest, &file.remote_digest),
            Direction::Download => (&file.remote_digest, &file.local_digest),
        };
        source.as_ref() == Some(&self.source) && destination == &self.destination
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MissingHistory {
    common: Option<String>,
    pending: Option<Pending>,
}

impl Journal {
    pub(super) fn missing_history(&self, path: &str) -> MissingHistory {
        MissingHistory {
            common: self.common.get(path).cloned(),
            pending: self.pending.get(path).cloned(),
        }
    }
}

impl File {
    /// Explicit restoration only. Never include a delete/edit conflict in a batch.
    pub fn restore_direction(&self) -> Option<Direction> {
        use Comparison::*;
        match (self.comparison, &self.local_digest, &self.remote_digest) {
            (LocalDeleted | Conflict, None, Some(_))
                if self.local_size.is_none()
                    && self.etag.is_some()
                    && self.size? <= MAX_FILE as u64 =>
            {
                Some(Direction::Download)
            }
            (RemoteDeleted | Conflict, Some(_), None)
                if self.size.is_none()
                    && self.etag.is_none()
                    && self.local_size? <= MAX_FILE as u64 =>
            {
                Some(Direction::Upload)
            }
            _ => None,
        }
    }

    pub fn direction(&self) -> Option<Direction> {
        use Comparison::*;
        match self.comparison {
            LocalOnly | LocalChanged if self.local_size? <= MAX_FILE as u64 => {
                Some(Direction::Upload)
            }
            RemoteOnly | RemoteChanged if self.size? <= MAX_FILE as u64 => {
                Some(Direction::Download)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Restore,
    Remove,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Transfer {
    move_from: Option<String>,
    resolution: Option<Resolution>,
    session: Session,
    pub path: String,
    file: File,
}

pub const MAX_BATCH: usize = 256;
pub const MAX_BYTES: u64 = 512 * 1024 * 1024;
impl Transfer {
    pub fn verified_copy(&self) -> bool {
        self.move_from.is_some() && self.file.comparison == Comparison::Equal
    }

    pub fn resolution(&self) -> Option<Resolution> {
        self.resolution
    }

    pub fn confirmed_by(&self, inventory: &Inventory) -> bool {
        if inventory.journal.as_ref() != Some(&self.session) {
            return false;
        }
        let expected = match self.direction() {
            Some(Direction::Upload) => self.file.local_digest.as_ref(),
            Some(Direction::Download) => self.file.remote_digest.as_ref(),
            None => None,
        };
        let Some(expected) = expected else {
            return false;
        };
        if self.resolution == Some(Resolution::Remove) {
            inventory.deleted_paths.get(&self.path) == Some(expected)
                && !inventory.files.contains_key(&self.path)
        } else {
            inventory.files.get(&self.path).is_some_and(|f| {
                f.comparison == Comparison::Equal
                    && f.local_digest.as_ref() == Some(expected)
                    && f.remote_digest.as_ref() == Some(expected)
            })
        }
    }
    fn direction(&self) -> Option<Direction> {
        if self.verified_copy() {
            // Both sides match. Use the local digest for final verification.
            return Some(Direction::Upload);
        }
        if self.file.preserve_as.is_some() {
            return Some(Direction::Download);
        }
        if self.resolution.is_some() {
            return self.file.restore_direction();
        }
        self.file.direction()
    }

    pub fn bytes(&self) -> u64 {
        if self.verified_copy() {
            return 0;
        }
        match self.direction() {
            Some(Direction::Upload) => self.file.local_size.unwrap_or_default(),
            _ => self.file.size.unwrap_or_default(),
        }
    }
}

impl Inventory {
    pub(super) fn detect_moves(&mut self, old: &Journal) {
        use Comparison::*;
        let mut baseline = BTreeMap::new();
        for digest in old.common.values() {
            *baseline.entry(digest).or_insert(0usize) += 1;
        }
        let mut candidates = BTreeMap::new();
        for (path, file) in &self.files {
            for (side, digest) in [&file.local_digest, &file.remote_digest]
                .into_iter()
                .enumerate()
            {
                let Some(digest) = digest else { continue };
                if baseline.get(digest) != Some(&1) {
                    continue;
                }
                let slots = candidates.entry(digest).or_insert([None, None]);
                slots[side] = Some(if slots[side].is_some() {
                    ""
                } else {
                    path.as_str()
                });
            }
        }
        for (digest, slots) in candidates {
            let [Some(a), Some(b)] = slots else { continue };
            if a.is_empty() || b.is_empty() || a == b {
                continue;
            }
            let (source, dest) = match (self.files[a].comparison, self.files[b].comparison) {
                (LocalOnly, LocalDeleted) => (b, a),
                (RemoteDeleted, RemoteOnly) => (a, b),
                _ => continue,
            };
            let src = &self.files[source];
            let dst = &self.files[dest];
            // Interrupted first copies are eligible only for their original pair.
            // Keep the same uniqueness and size checks as a newly detected move.
            let recorded = old.moving.get(source);
            if src.interrupted
                || recorded.is_some_and(|intent| intent.target != dest || !dst.interrupted)
                || (dst.interrupted
                    && !recorded.is_some_and(|intent| {
                        intent.digest == *digest
                            && dst.direction() == Some(intent.direction)
                            && old.pending.get(dest).is_some_and(|p| {
                                p.direction == intent.direction
                                    && p.destination.is_none()
                                    && p.matches(dst)
                            })
                    }))
                || src.local_size.or(src.size) == Some(0)
                || old.common.get(source) != Some(digest)
                || old.common.contains_key(dest)
                || media::category(source) != media::category(dest)
                || dst.direction().is_none()
                || self.file_unavailable(source)
            {
                continue;
            }
            self.moves.insert(source.to_owned(), dest.to_owned());
        }
    }

    // A duplicate digest alone cannot distinguish an interrupted move
    // from two independent copies. Keep the deletion guard even if the
    // destination disappears, is excluded, or no longer matches.
    pub(super) fn recover_moves(&mut self, journal: &mut Journal) {
        use Comparison::*;
        journal.moving.retain(|source, intent| {
            let target = &intent.target;
            let digest = Some(&intent.digest);
            if source == target
                || journal.common.get(source) != digest
                || media::category(source) != media::category(target)
            {
                return false;
            }
            let Some(old) = self.files.get(source) else {
                return true;
            };
            if matches!(old.comparison, Draft | Unverified) {
                return true;
            }
            let same = match intent.direction {
                Direction::Upload => {
                    old.comparison == LocalDeleted && old.remote_digest.as_ref() == digest
                }
                Direction::Download => {
                    old.comparison == RemoteDeleted && old.local_digest.as_ref() == digest
                }
            };
            if !same {
                return old.comparison == Conflict;
            }
            if old.interrupted {
                return true;
            }
            let Some(copy) = self.files.get(target) else {
                return true;
            };
            if matches!(copy.comparison, Draft | Unverified) || copy.interrupted {
                return true;
            }
            if copy.comparison != Equal
                || copy.local_digest.as_ref() != digest
                || copy.remote_digest.as_ref() != digest
                || journal.common.get(target) != digest
            {
                return true;
            }
            if old.restore_direction().is_some()
                && copy.etag.is_some()
                && !self.file_unavailable(target)
            {
                self.moves.insert(source.clone(), target.clone());
            }
            true
        });
        self.recorded_moves = journal.moving.keys().cloned().collect();
    }

    pub fn move_removal_blocked(&self, source: &str) -> bool {
        self.recorded_moves.contains(source) && !self.moves.contains_key(source)
    }

    pub fn move_copied(&self, source: &str) -> bool {
        self.moves
            .get(source)
            .and_then(|path| self.files.get(path))
            .is_some_and(|file| file.comparison == Comparison::Equal)
    }

    fn file_unavailable(&self, path: &str) -> bool {
        self.files[path]
            .local_size
            .or(self.files[path].size)
            .is_none_or(|s| s > MAX_FILE as u64)
    }
    pub fn move_plan(&self, path: &str) -> Option<Vec<Transfer>> {
        let target = self.moves.get(path)?;
        let mut copy = if self.move_copied(path) {
            Transfer {
                move_from: None,
                resolution: None,
                session: self.journal.clone()?,
                path: target.clone(),
                file: self.files.get(target)?.clone(),
            }
        } else {
            self.transfer(target)?
        };
        copy.move_from = Some(path.to_owned());
        Some(vec![copy, self.missing_transfer(path, Resolution::Remove)?])
    }

    pub fn resolve_missing(&self, path: &str, choice: Resolution) -> Option<Transfer> {
        if choice == Resolution::Remove && self.recorded_moves.contains(path) {
            return None;
        }
        self.missing_transfer(path, choice)
    }

    fn missing_transfer(&self, path: &str, choice: Resolution) -> Option<Transfer> {
        let file = self.files.get(path)?;
        file.restore_direction()?;
        file.missing_history.as_ref()?;
        if choice == Resolution::Remove
            && (file.interrupted || file.comparison == Comparison::Conflict)
        {
            return None;
        }
        Some(Transfer {
            move_from: None,
            resolution: Some(choice),
            session: self.journal.clone()?,
            path: path.to_owned(),
            file: file.clone(),
        })
    }

    pub fn preserve(&self, path: &str) -> Option<Transfer> {
        let file = self.files.get(path)?;
        file.preserve_as.as_ref()?;
        Some(Transfer {
            move_from: None,
            resolution: None,
            session: self.journal.clone()?,
            path: path.into(),
            file: file.clone(),
        })
    }
    pub fn transfer(&self, path: &str) -> Option<Transfer> {
        let file = self.files.get(path)?;
        file.direction()?;
        Some(Transfer {
            move_from: None,
            resolution: None,
            session: self.journal.clone()?,
            path: path.into(),
            file: file.clone(),
        })
    }
}

impl Endpoint {
    pub(super) fn file_url(&self, path: &str) -> Result<Url> {
        if path.len() > 4096
            || path.split('/').count() > 64
            || path.split('/').any(|s| {
                s.is_empty()
                    || s.starts_with('.')
                    || s.contains('\\')
                    || s.chars().any(char::is_control)
                    || !windows_name(s)
            })
        {
            return Err(OUTSIDE.into());
        }
        let mut url = self.root.clone();
        url.path_segments_mut()
            .map_err(|_| OUTSIDE)?
            .pop_if_empty()
            .extend(path.split('/'));
        if url.as_str().len() > 8192 {
            return Err(LIMIT.into());
        }
        Ok(url)
    }

    /// Persist the whole confirmed queue before the first external mutation.
    /// A later comparison retires only rows whose byte equality it verifies.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    pub fn apply_batch(
        &self,
        policy: &crate::pair::TransferScope<'_>,
        account: &str,
        fresh: &Inventory,
        requests: &[Transfer],
        require_copy: Option<&str>,
        mut get: impl FnMut(&str, &str, usize) -> Result<Vec<u8>>,
        mut put: impl FnMut(&str, Option<&str>, &[u8]) -> Result<()>,
        mut mkdir: impl FnMut(&str) -> Result<()>,
        absent: impl Fn(&str) -> Result<()>,
        delete: impl FnOnce(&str, &str) -> Result<()>,
        progress: &Progress,
    ) -> Result<()> {
        let local = policy.local;
        let transfer = progress.transfer_guard(local)?;
        let selection = policy.selection;
        if requests.is_empty() || requests.len() > MAX_BATCH {
            return Err(LIMIT.into());
        }
        let session = Session::open(local, self, account)?;
        let _guard = session.lock()?;
        let old = session.read()?;
        let mut next = old.clone();
        let mut paths = BTreeSet::new();
        let mut v = Vault::open(&local.root)?;
        let mut total = 0u64;
        if v.root != local.root || v.workspace()?.pair_selection != *selection {
            return Err(STALE.into());
        }
        let scope = Scope::from_selection(selection)?;
        if require_copy.is_some_and(|path| scope.excludes(path)) {
            return Err(STALE.into());
        }
        for request in requests {
            let path = &request.path;
            if scope.excludes(path)
                || request
                    .file
                    .preserve_as
                    .as_deref()
                    .is_some_and(|copy| scope.excludes(copy))
            {
                return Err(STALE.into());
            }
            self.object_url(path)?;
            let preserve = request.file.preserve_as.is_some();
            let verified = if let Some(choice) = request.resolution {
                if requests.len() != 1 {
                    return Err(STALE.into());
                }
                if choice == Resolution::Remove && require_copy.is_some() {
                    // The destination and persisted intent are checked again under
                    // the session lock immediately before removing the source.
                    fresh.missing_transfer(path, choice)
                } else {
                    if choice == Resolution::Remove && old.moving.contains_key(path) {
                        return Err(STALE.into());
                    }
                    fresh.resolve_missing(path, choice)
                }
            } else if preserve {
                if requests.len() != 1 {
                    return Err(STALE.into());
                }
                fresh.preserve(path)
            } else if let Some(from) = &request.move_from {
                if requests.len() != 1
                    || request.verified_copy()
                    || scope.excludes(from)
                    || has_draft(&v, from)?
                    || !old.common.contains_key(from)
                    || old.moving.get(from).is_some_and(|intent| {
                        intent.target != *path
                            || Some(intent.direction) != request.direction()
                            || old.common.get(from) != Some(&intent.digest)
                    })
                {
                    return Err(STALE.into());
                }
                fresh
                    .move_plan(from)
                    .and_then(|plan| plan.into_iter().next())
            } else {
                fresh.transfer(path)
            };
            if session != request.session
                || verified.as_ref() != Some(request)
                || !paths.insert(path)
                || has_draft(&v, path)?
            {
                return Err(STALE.into());
            }
            let f = &request.file;
            let direction = request.direction().ok_or(STALE)?;
            let (source, destination) = match direction {
                Direction::Upload => (&f.local_digest, &f.remote_digest),
                Direction::Download => (&f.remote_digest, &f.local_digest),
            };
            total += request.bytes();
            if total > MAX_BYTES {
                return Err(LIMIT.into());
            }
            if request.resolution.is_some() {
                if destination.is_some()
                    || source.is_none()
                    || f.missing_history.as_deref() != Some(&old.missing_history(path))
                    || (request.resolution == Some(Resolution::Remove)
                        && (old.common.get(path) != source.as_ref()
                            || old.pending.contains_key(path)))
                {
                    return Err(STALE.into());
                }
                if request.resolution == Some(Resolution::Remove) {
                    if transfer.stopping() {
                        return progress.interrupted().map(|_| ());
                    }
                    progress.update(Phase::Writing, 0, 1, path);
                    let target = require_copy
                        .map(|name| -> Result<_> {
                            let dest = fresh.files.get(name).ok_or(STALE)?;
                            let intent = old.moving.get(path).ok_or(STALE)?;
                            if name == path
                                || intent.target != name
                                || Some(&intent.digest) != source.as_ref()
                                || intent.direction == direction
                                || !fresh.move_copied(path)
                                || fresh.moves.get(path).map(String::as_str) != Some(name)
                                || old.pending.contains_key(name)
                                || dest.comparison != Comparison::Equal
                                || dest.local_digest.as_ref() != source.as_ref()
                                || media::category(name) != media::category(path)
                                || old.common.get(name) != source.as_ref()
                            {
                                return Err(STALE.into());
                            }
                            Ok((name, dest))
                        })
                        .transpose()?;
                    self.remove_confirmed(
                        &mut v, selection, request, target, &mut get, absent, delete,
                    )?;
                    progress.update(Phase::Finishing, 1, 1, "");
                    return Ok(());
                }
            } else if !preserve
                && (old.pending.get(path).is_some_and(|p| !p.matches(f))
                    || old.common.get(path) != destination.as_ref())
            {
                return Err(STALE.into());
            }
            if let Some(from) = &request.move_from {
                if old.common.get(from) != source.as_ref() || old.pending.contains_key(from) {
                    return Err(STALE.into());
                }
                next.moving.insert(
                    from.clone(),
                    MoveIntent {
                        target: path.clone(),
                        digest: source.clone().ok_or(STALE)?,
                        direction,
                    },
                );
            }
            next.pending.insert(
                path.clone(),
                Pending {
                    direction,
                    source: source.clone().ok_or(STALE)?,
                    destination: destination.clone(),
                },
            );
        }
        transfer.check()?;
        session.store(&old, &next)?;
        let mut collections = fresh.collections.clone();
        for (index, request) in requests.iter().enumerate() {
            if transfer.stopping() {
                return progress.interrupted().map(|_| ());
            }
            progress.update(Phase::Writing, index, requests.len(), &request.path);
            self.apply_one(
                &mut v,
                &session,
                selection,
                request,
                &next.pending[&request.path],
                &mut collections,
                &mut get,
                &mut put,
                &mut mkdir,
            )
            .map_err(|e| format!("{} · {e}", request.path))?;
        }
        progress.update(Phase::Finishing, requests.len(), requests.len(), "");
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    fn remove_confirmed(
        &self,
        v: &mut Vault,
        selection: &Selection,
        request: &Transfer,
        target: Option<(&str, &File)>,
        mut get: impl FnMut(&str, &str, usize) -> Result<Vec<u8>>,
        absent: impl Fn(&str) -> Result<()>,
        delete: impl FnOnce(&str, &str) -> Result<()>,
    ) -> Result<()> {
        let path = &request.path;
        let f = &request.file;
        let url = self.object_url(path)?;
        let check = |v: &Vault| -> Result<()> {
            if v.workspace()?.pair_selection != *selection || has_draft(v, path)? {
                return Err(STALE.into());
            }
            if let Some((name, _)) = target
                && has_draft(v, name)?
            {
                return Err(STALE.into());
            }
            Ok(())
        };
        let verify_copy = |v: &Vault, get: &mut FetchObject<'_>| -> Result<Option<std::fs::File>> {
            let Some((name, dest)) = target else {
                return Ok(None);
            };
            let bytes = self.read_object(
                name,
                dest.etag.as_deref().ok_or(STALE)?,
                dest.size.ok_or(STALE)? as usize,
                get,
            )?;
            let expected = dest.local_digest.as_deref().ok_or(STALE)?;
            if hash(&bytes) != expected {
                return Err(STALE.into());
            }
            media::hold_copy(v, name, expected, bytes.len()).map(Some)
        };
        match f.comparison {
            Comparison::LocalDeleted => {
                let tag = f.etag.as_deref().ok_or(STALE)?;
                let expected = f.remote_digest.as_deref().ok_or(STALE)?;
                let data = self.read_object(path, tag, f.size.ok_or(STALE)? as usize, &mut get)?;
                if data.len() > MAX_FILE || hash(&data) != expected {
                    return Err(STALE.into());
                }
                check(v)?;
                crate::pair::ensure_missing(v, path)?;
                let _archive = if attachment_path(path) {
                    media::archive_remote(v, path, &data, expected)?
                } else {
                    v.archive_remote_note(
                        path,
                        String::from_utf8(data).map_err(|_| "Требуется UTF-8")?,
                    )?
                };
                check(v)?;
                crate::pair::ensure_missing(v, path)?;
                let _copy = verify_copy(v, &mut get)?;
                check(v)?;
                crate::pair::ensure_missing(v, path)?;
                delete(url.as_str(), tag)?;
                absent(url.as_str())?;
                crate::pair::ensure_missing(v, path)
            }
            Comparison::RemoteDeleted => {
                absent(url.as_str())?;
                check(v)?;
                let old = stamp(v, path)?.ok_or(STALE)?;
                if Some(&old.digest) != f.local_digest.as_ref() {
                    return Err(STALE.into());
                }
                if attachment_path(path) {
                    media::retire(
                        v,
                        path,
                        &old,
                        || {
                            let copy = verify_copy(v, &mut get)?;
                            absent(url.as_str())?;
                            check(v)?;
                            Ok(copy)
                        },
                        || {
                            absent(url.as_str())?;
                            check(v)
                        },
                    )?;
                    v.assets.remove(path);
                } else {
                    let _copy = verify_copy(v, &mut get)?;
                    check(v)?;
                    v.trash_guarded(path, &old.rev, |tree| {
                        absent(url.as_str())?;
                        check(tree)?;
                        crate::pair::ensure_missing(tree, path)
                    })?;
                }
                crate::pair::ensure_missing(v, path)?;
                absent(url.as_str())
            }
            _ => Err(STALE.into()),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    fn apply_one(
        &self,
        v: &mut Vault,
        session: &Session,
        selection: &Selection,
        request: &Transfer,
        pending: &Pending,
        collections: &mut BTreeSet<String>,
        get: impl FnOnce(&str, &str, usize) -> Result<Vec<u8>>,
        put: impl FnOnce(&str, Option<&str>, &[u8]) -> Result<()>,
        mkdir: &mut impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let path = &request.path;
        let f = &request.file;
        let source = &pending.source;
        let direction = pending.direction;
        let url = self.object_url(path)?;
        if has_draft(v, path)? {
            return Err(STALE.into());
        }
        let before = stamp(v, path)?;
        if before.as_ref().map(|s| &s.digest) != f.local_digest.as_ref() {
            return Err(STALE.into());
        }
        let data = match direction {
            Direction::Download => self.read_object(
                path,
                f.etag.as_deref().ok_or(STALE)?,
                f.size.ok_or(STALE)? as usize,
                get,
            )?,
            Direction::Upload => {
                let mut bytes = Vec::new();
                crate::access::pinned_copy(&v.canonical_file(path)?)?
                    .take(MAX_FILE as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(err)?;
                bytes
            }
        };
        if data.len() > MAX_FILE || hash(&data) != *source {
            return Err(STALE.into());
        }
        let text = if attachment_path(path) {
            None
        } else {
            let raw = std::str::from_utf8(&data).map_err(|_| "Требуется UTF-8")?;
            Vault::decode_note(path, raw, String::new())?;
            Some(raw)
        };
        if has_draft(v, path)? || stamp(v, path)? != before {
            return Err(STALE.into());
        }
        if v.workspace()?.pair_selection != *selection {
            return Err(STALE.into());
        }
        match direction {
            Direction::Upload => {
                if pending.destination.is_some() && f.etag.is_none() {
                    return Err(STALE.into());
                }
                for (i, _) in path.match_indices('/') {
                    let parent = &path[..i];
                    if collections.insert(parent.to_owned()) {
                        let mut folder = self.file_url(parent)?;
                        folder.path_segments_mut().map_err(|_| OUTSIDE)?.push("");
                        mkdir(folder.as_str())?;
                    }
                }
                if has_draft(v, path)? || stamp(v, path)? != before {
                    return Err(STALE.into());
                }
                let wire = self.seal_object(path, data)?;
                put(url.as_str(), f.etag.as_deref(), &wire)?;
                // A successful HTTP response alone is not proof of byte equality.
                // Only the next full comparison may retire the pending entry.
                return Ok(());
            }
            Direction::Download => {
                let _preserved = if let Some(copy) = &f.preserve_as {
                    let original = before.as_ref().ok_or(STALE)?;
                    if has_draft(v, copy)? {
                        return Err(STALE.into());
                    }
                    if stamp(v, copy)?.is_none() {
                        if attachment_path(path) {
                            let source_path = v.canonical_file(path)?;
                            media::install(v, copy, &source_path, original, None)?;
                        } else {
                            let (now, raw) =
                                crate::pair::markdown::inspect(v, path, true, true, None)?
                                    .ok_or(STALE)?;
                            if &now != original {
                                return Err(STALE.into());
                            }
                            v.create(copy, &raw)?;
                        }
                    }
                    let file = media::hold_copy(v, copy, &original.digest, original.length)?;
                    if has_draft(v, path)?
                        || stamp(v, path)? != before
                        || v.workspace()?.pair_selection != *selection
                    {
                        return Err(STALE.into());
                    }
                    Some(file)
                } else {
                    None
                };
                if let Some(raw) = text {
                    if let Some(previous) = before {
                        v.save_checked(path, &previous.rev, |_| Ok(raw.to_owned()))?;
                    } else {
                        for (n, _) in path.match_indices('/') {
                            if !v.folders.contains(&path[..=n]) {
                                v.create_folder(&path[..n])?;
                            }
                        }
                        v.create(path, raw)?;
                    }
                } else {
                    let mut temp = tempfile::NamedTempFile::new_in(&session.0).map_err(err)?;
                    temp.write_all(&data).map_err(err)?;
                    temp.flush().map_err(err)?;
                    let incoming = Stamp {
                        digest: source.clone(),
                        rev: source.clone(),
                        length: data.len(),
                    };
                    media::install(v, path, temp.path(), &incoming, before.as_ref())?;
                }
            }
        }
        if stamp(v, path)?.as_ref().map(|s| &s.digest) != Some(source) {
            return Err(STALE.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_recorded_move_can_resume_after_the_copy() {
        for direction in [Direction::Upload, Direction::Download] {
            let from = "Old.md";
            let to = "New.md";
            let digest = hash(b"content");
            let mut journal = Journal::default();
            for name in [from, to] {
                journal.common.insert(name.into(), digest.clone());
            }
            let mut inv = Inventory::default();
            let copy = File {
                comparison: Comparison::Equal,
                local_digest: Some(digest.clone()),
                remote_digest: Some(digest.clone()),
                size: Some(7),
                local_size: Some(7),
                etag: Some("\"etag\"".into()),
                ..Default::default()
            };
            let mut old = copy.clone();
            match direction {
                Direction::Upload => {
                    old.comparison = Comparison::LocalDeleted;
                    old.local_digest = None;
                    old.local_size = None;
                }
                Direction::Download => {
                    old.comparison = Comparison::RemoteDeleted;
                    old.remote_digest = None;
                    old.size = None;
                    old.etag = None;
                }
            }
            old.missing_history = Some(Box::new(journal.missing_history(from)));
            inv.journal = Some(Session(PathBuf::new(), None));
            inv.files.insert(from.into(), old);
            inv.files.insert(to.into(), copy);
            inv.recover_moves(&mut journal);
            assert!(inv.move_plan(from).is_none());
            journal.moving.insert(
                from.into(),
                MoveIntent {
                    target: to.into(),
                    direction,
                    digest: digest.clone(),
                },
            );
            let mut restored: Journal =
                serde_json::from_slice(&serde_json::to_vec(&journal).unwrap()).unwrap();
            inv.recover_moves(&mut restored);
            let plan = inv.move_plan(from).unwrap();
            assert!(plan[0].verified_copy() && plan[0].confirmed_by(&inv));
            assert_eq!(plan[0].bytes(), 0);
            assert!(plan[1].resolution() == Some(Resolution::Remove));
            assert!(inv.transfer(to).is_none());
            inv.moves.clear();
            inv.files.get_mut(to).unwrap().remote_digest = Some(hash(b"changed"));
            inv.recover_moves(&mut restored);
            assert!(inv.move_plan(from).is_none());
            assert!(inv.move_removal_blocked(from));
            assert!(inv.resolve_missing(from, Resolution::Remove).is_none());
            assert!(inv.resolve_missing(from, Resolution::Restore).is_some());
            let mut first = inv.files.remove(to).unwrap();
            restored.common.remove(to);
            inv.recover_moves(&mut restored);
            assert!(inv.move_removal_blocked(from));
            first.interrupted = true;
            match direction {
                Direction::Upload => {
                    first.comparison = Comparison::LocalOnly;
                    first.remote_digest = None;
                    first.size = None;
                    first.etag = None;
                }
                Direction::Download => {
                    first.comparison = Comparison::RemoteOnly;
                    first.remote_digest = Some(digest.clone());
                    first.local_digest = None;
                    first.local_size = None;
                }
            }
            inv.files.insert(to.into(), first.clone());
            restored.pending.insert(
                to.into(),
                Pending {
                    source: digest.clone(),
                    direction,
                    destination: None,
                },
            );
            inv.detect_moves(&restored);
            inv.recover_moves(&mut restored);
            let retry = inv.move_plan(from).unwrap();
            assert!(!retry[0].verified_copy());
            assert_eq!(retry[0].move_from.as_deref(), Some(from));
            assert!(inv.resolve_missing(from, Resolution::Remove).is_none());
            inv.moves.clear();
            inv.files.insert("Duplicate.md".into(), first);
            inv.detect_moves(&restored);
            inv.recover_moves(&mut restored);
            assert!(inv.move_removal_blocked(from));
            inv.files.remove("Duplicate.md");
            restored.pending.get_mut(to).unwrap().source = hash(b"other");
            inv.detect_moves(&restored);
            inv.recover_moves(&mut restored);
            assert!(inv.move_removal_blocked(from));
            inv.files.get_mut(from).unwrap().comparison = Comparison::Equal;
            inv.recover_moves(&mut restored);
            assert!(restored.moving.is_empty());
        }
    }
}
