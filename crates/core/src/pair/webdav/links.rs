use super::*;
use crate::{
    Vault,
    pair::{MoveLinks, Phase, Progress},
};
use std::io::Read;

const STALE: &str = "Состав или версии файлов изменились. Повторите сравнение";
const MAX_NOTE: usize = 2 * 1024 * 1024;

fn preserves_properties(before: &str, after: &str) -> bool {
    if before
        .lines()
        .next()
        .is_none_or(|line| line.trim() != "---")
    {
        return true;
    }
    // Decline malformed/ambiguous delimiters instead of treating YAML as prose.
    let prefix = before.len() - crate::properties::body(before).len();
    prefix > 0 && after.starts_with(&before[..prefix])
}

pub(super) struct Edit {
    before: String,
    raw: String,
    after: String,
}

// Model the exact local namespace that apply_move_links will reconstruct.
// The local side may already have the new name (upload) or still have the
// old name (download). Only indexed names are needed, never excluded bytes.
fn local_projection(local: &Vault, source: &str, target: &str, at_target: bool) -> Result<Vault> {
    let (from, to) = if at_target {
        (target, source)
    } else {
        (source, target)
    };
    let mut projected = local.clone();
    let names = if attachment_path(from) {
        &mut projected.assets
    } else {
        &mut projected.paths
    };
    if !names.remove(from) || !names.insert(to.to_owned()) {
        return Err(STALE.into());
    }
    projected.index_folders(to);
    Ok(projected)
}

fn before_download_copy(index: &Vault, target: &str) -> Result<Vault> {
    let mut before = index.clone();
    let names = if attachment_path(target) {
        &mut before.assets
    } else {
        &mut before.paths
    };
    if !names.remove(target) {
        return Err(STALE.into());
    }
    Ok(before)
}

fn same_namespace(a: &Vault, b: &Vault) -> bool {
    a.root == b.root
        && a.paths.iter().eq(b.paths.iter())
        && a.assets.iter().eq(b.assets.iter())
        && a.canvases.iter().eq(b.canvases.iter())
        && a.bases == b.bases
        && a.folders == b.folders
}

impl Inventory {
    pub fn link_edit_paths(&self) -> impl ExactSizeIterator<Item = &String> {
        self.edits.keys()
    }
    pub fn will_edit(&self, path: &str) -> bool {
        self.edits.contains_key(path)
    }

    pub fn verify_uploaded_links(&self, result: &Inventory) -> Result<()> {
        if self.edits.is_empty() || self.journal != result.journal {
            return Err(STALE.into());
        }
        for (path, edit) in &self.edits {
            let f = result.files.get(path).ok_or(STALE)?;
            if f.comparison != Comparison::Equal || f.local_digest.as_ref() != Some(&edit.after) {
                return Err(format!("{path} · результат правки ссылок не подтверждён"));
            }
        }
        Ok(())
    }

    // Only upload exactly the reviewed bytes. An unrelated local save after
    // the rewrite must never be treated as part of this confirmation.
    pub fn link_uploads(&self, moved: &Inventory, updated: &Inventory) -> Result<Vec<Transfer>> {
        if self.edits.is_empty() || self.journal != moved.journal || self.journal != updated.journal
        {
            return Err(STALE.into());
        }
        self.edits
            .iter()
            .map(|(path, edit)| {
                let before = moved.files.get(path).ok_or(STALE)?;
                let file = updated.files.get(path).ok_or(STALE)?;
                if file.comparison != Comparison::LocalChanged
                    || file.interrupted
                    || file.local_digest.as_ref() != Some(&edit.after)
                    || file.remote_digest.as_ref() != Some(&edit.before)
                    || file.etag.is_none()
                    || file.etag != before.etag
                {
                    return Err(format!("{path} · {STALE}"));
                }
                updated.transfer(path).ok_or_else(|| STALE.to_owned())
            })
            .collect()
    }

    pub fn move_links(&self, source: &str) -> Option<&MoveLinks> {
        self.preview
            .as_ref()
            .filter(|(path, _)| path == source)
            .map(|(_, report)| report)
    }

    pub fn clear_move_links(&mut self) {
        self.preview = None;
        self.edits.clear();
    }

    pub fn verify_move_links(&self, previous: &Self, source: &str) -> Result<()> {
        if previous.move_links(source).is_none()
            || self.journal != previous.journal
            || self.files != previous.files
            || self.collections != previous.collections
            || !self.moves.contains_key(source)
            || self.moves.get(source) != previous.moves.get(source)
            || !self
                .move_index
                .as_ref()
                .zip(previous.move_index.as_ref())
                .is_some_and(|(current, prior)| same_namespace(current, prior))
        {
            return Err(STALE.into());
        }
        Ok(())
    }
}

impl Endpoint {
    /// Compare the receiving side with the complete local index. Never resolve a remote path by
    /// opening it locally unless the local comparison recorded identical bytes.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    pub fn preview_move_links(
        &self,
        local: &Vault,
        account: &str,
        inv: &mut Inventory,
        source: &str,
        progress: &Progress,
        check: impl Fn() -> Result<()>,
        mut get: impl FnMut(&str, &str, usize) -> Result<Vec<u8>>,
    ) -> Result<()> {
        if inv.journal.as_ref() != Some(&journal::Session::open(local, self, account)?) {
            return Err(STALE.into());
        }
        let target = inv.moves.get(source).ok_or(STALE)?;
        let remote = inv.files.get(source).ok_or(STALE)?.comparison == Comparison::LocalDeleted;
        let side = usize::from(remote);
        let mut report = MoveLinks::default();
        let mut edits = BTreeMap::new();
        let mut edit_bytes = 0usize;
        report.planned_moves[side] = 1;
        let mut tree = Vault {
            restricted_inputs: local.restricted_inputs,
            root: local.root.clone(),
            ..Vault::default()
        };
        for (path, file) in &inv.files {
            // On resume the verified destination already exists. Rebuild
            // the receiving namespace as it was before the copy.
            if path == target && inv.move_copied(source) {
                continue;
            }
            check()?;
            progress.check()?;
            let digest = if remote {
                &file.remote_digest
            } else {
                &file.local_digest
            };
            if digest.is_none() {
                if matches!(file.comparison, Comparison::Draft | Comparison::Unverified)
                    || (remote && (file.etag.is_some() || file.size.is_some()))
                {
                    report.skipped += 1;
                }
                continue;
            }
            tree.index_folders(path);
            if attachment_path(path) {
                tree.assets.insert(path.clone());
            } else {
                tree.paths.insert(path.clone());
            }
        }
        let mut next = tree.clone();
        next.index_folders(target);
        if next.assets.remove(source) {
            next.assets.insert(target.clone());
        } else if next.paths.remove(source) {
            next.paths.insert(target.clone());
        } else {
            return Err(STALE.into());
        }
        let mut inspect =
            tree.project_move_links(&next, BTreeMap::from([(source.to_owned(), target.clone())]));
        let indexed = inv.move_index.as_ref().ok_or(STALE)?;
        // An interrupted download still has both names locally. Drop the
        // verified copy from the simulated pre-move index only.
        let prior;
        let indexed = if !remote && inv.move_copied(source) {
            prior = before_download_copy(indexed, target)?;
            &prior
        } else {
            indexed.as_ref()
        };
        let projected = local_projection(indexed, source, target, remote)?;
        let (before, after) = if remote {
            (&projected, indexed)
        } else {
            (indexed, &projected)
        };
        let mut inspect_local =
            before.project_move_links(after, BTreeMap::from([(source.to_owned(), target.clone())]));
        let mut remaining = 512 * 1024 * 1024usize;
        let paths = tree
            .paths
            .get(source)
            .into_iter()
            .chain(tree.paths.iter().filter(|p| p.as_str() != source));
        for (i, path) in paths.enumerate() {
            check()?;
            progress.check()?;
            progress.update(Phase::Comparing, i, tree.paths.len(), path);
            let f = inv.files.get(path).ok_or(STALE)?;
            let (digest, size) = if remote {
                (&f.remote_digest, f.size)
            } else {
                (&f.local_digest, f.local_size)
            };
            let size = size.ok_or(STALE)?;
            if size > MAX_NOTE.min(remaining) as u64 {
                report.skipped += 1;
                continue;
            }
            let len = size as usize;
            remaining -= len;
            let bytes = if remote && f.local_digest != f.remote_digest {
                let tag = f.etag.as_deref().ok_or(STALE)?;
                self.read_object(path, tag, len, &mut get)?
            } else {
                let mut bytes = Vec::new();
                std::fs::File::open(local.canonical_file(path)?)
                    .map_err(crate::err)?
                    .take(size + 1)
                    .read_to_end(&mut bytes)
                    .map_err(crate::err)?;
                bytes
            };
            if bytes.len() != len || Some(&crate::hash(&bytes)) != digest.as_ref() {
                return Err(STALE.into());
            }
            let note = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|raw| Vault::decode_note(path, raw, local.revision(path, &bytes)).ok());
            let Some(note) = note else {
                report.skipped += 1;
                continue;
            };
            let (text, mut changes, mut warnings) = inspect(&note, None);
            if !changes.is_empty() && warnings.is_empty() {
                let (local_text, _, local_warnings) = inspect_local(&note, None);
                if local_text != text || !local_warnings.is_empty() {
                    changes.clear();
                    warnings.push(
                        "Полный местный индекс даёт другое разрешение ссылок. Правка пропущена."
                            .into(),
                    );
                }
            }
            // The moved note will be equal at the new path after the copy.
            // Other notes must already match on both sides.
            if !changes.is_empty()
                && warnings.is_empty()
                && (path == source || f.comparison == Comparison::Equal)
                && !f.interrupted
                && text != note.text
                && preserves_properties(&note.text, &text)
                && let Ok(raw) = note.encoded(&text)
                && raw.len() <= MAX_NOTE
                && edits.len() <= MAX_BATCH
                && edit_bytes <= 64 * 1024 * 1024
            {
                let name = if path == source { target } else { path };
                edit_bytes += raw.len();
                edits.insert(
                    name.clone(),
                    Edit {
                        before: digest.clone().ok_or(STALE)?,
                        after: crate::hash(raw.as_bytes()),
                        raw,
                    },
                );
            }
            report.record(side, path, path == source, changes, warnings);
        }
        progress.check()?;
        check()?;
        if report.omitted != 0 || edits.len() > MAX_BATCH || edit_bytes > 64 * 1024 * 1024 {
            edits.clear();
        }
        inv.edits = edits;
        inv.preview = Some((source.to_owned(), report));
        Ok(())
    }
}

impl Endpoint {
    /// The original move is already confirmed at this point. Resolve again
    /// with the complete local index, including names outside the sync filter.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    pub fn apply_move_links(
        &self,
        policy: &crate::pair::TransferScope<'_>,
        account: &str,
        reviewed: &Inventory,
        moved: &Inventory,
        source: &str,
        progress: &Progress,
        mut get: impl FnMut(&str, &str, usize) -> Result<Vec<u8>>,
    ) -> Result<()> {
        let local = policy.local;
        let selection = policy.selection;
        use crate::pair::{has_draft, stamp};
        let session = journal::Session::open(local, self, account)?;
        if reviewed.move_links(source).is_none()
            || reviewed.edits.is_empty()
            || reviewed.journal.as_ref() != Some(&session)
            || moved.journal != reviewed.journal
            || !moved.deleted_paths.contains_key(source)
            || moved.files.contains_key(source)
        {
            return Err(STALE.into());
        }
        let _lock = session.lock()?;
        let journal = session.read()?;
        let target = reviewed.moves.get(source).ok_or(STALE)?;
        let dest = moved.files.get(target).ok_or(STALE)?;
        let old = reviewed.files.get(source).ok_or(STALE)?;
        if dest.comparison != Comparison::Equal
            || moved.deleted_paths.get(source) != dest.local_digest.as_ref()
            || dest.local_digest.as_ref()
                != old.local_digest.as_ref().or(old.remote_digest.as_ref())
            || moved.files.len() + 1 != reviewed.files.len()
            || reviewed.files.iter().any(|(path, file)| {
                path != source && path != target && moved.files.get(path) != Some(file)
            })
        {
            return Err(STALE.into());
        }
        let transfer = progress.transfer_guard(local)?;
        let v = Vault::open_interruptible(&local.root, || progress.check())?;
        if v.root != local.root || v.workspace()?.pair_selection != *selection {
            return Err(STALE.into());
        }
        let scope = Scope::from_selection(selection)?;
        if scope.excludes(source)
            || scope.excludes(target)
            || reviewed.edits.keys().any(|path| scope.excludes(path))
        {
            return Err(STALE.into());
        }
        let before = local_projection(&v, source, target, true)?;
        let mut inspect =
            before.project_move_links(&v, BTreeMap::from([(source.to_owned(), target.clone())]));
        let mut revisions = BTreeMap::new();
        for (i, (path, edit)) in reviewed.edits.iter().enumerate() {
            progress.check()?;
            progress.update(Phase::Preparing, i, reviewed.edits.len(), path);
            let f = moved.files.get(path).ok_or(STALE)?;
            if f.comparison != Comparison::Equal
                || f.interrupted
                || has_draft(&v, path)?
                || f.local_digest.as_ref() != Some(&edit.before)
                || journal.common.get(path) != Some(&edit.before)
                || journal.pending.contains_key(path)
            {
                return Err(format!("{path} · {STALE}"));
            }
            let current = stamp(&v, path)?.ok_or(STALE)?;
            if current.digest != edit.before || current.length > MAX_NOTE {
                return Err(STALE.into());
            }
            let raw = self.read_object(
                path,
                f.etag.as_deref().ok_or(STALE)?,
                current.length,
                &mut get,
            )?;
            if raw.len() != current.length || crate::hash(&raw) != edit.before {
                return Err(STALE.into());
            }
            let original = if path == target {
                source
            } else {
                path.as_str()
            };
            let note = Vault::decode_note(
                original,
                std::str::from_utf8(&raw).map_err(|_| STALE)?,
                String::new(),
            )?;
            let (text, _, warnings) = inspect(&note, None);
            if !warnings.is_empty() || note.encoded(&text)? != edit.raw {
                return Err(format!(
                    "{path} · разрешение ссылок в местной папке отличается от просмотра"
                ));
            }
            revisions.insert(path, current.rev);
        }
        for (i, (path, edit)) in reviewed.edits.iter().enumerate() {
            if transfer.stopping() {
                return progress.interrupted().map(|_| ());
            }
            progress.update(Phase::Writing, i, reviewed.edits.len(), path);
            if v.workspace()?.pair_selection != *selection || has_draft(&v, path)? {
                return Err(format!("{path} · {STALE}"));
            }
            v.save_checked(path, &revisions[path], |raw| {
                if crate::hash(raw.as_bytes()) != edit.before {
                    return Err(STALE.into());
                }
                Ok(edit.raw.clone())
            })
            .map_err(|e| format!("{path} · {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_preview_preserves_out_of_scope_names_in_both_directions() {
        for ext in ["md", "png"] {
            let from = format!("Shared/Old.{ext}");
            let to = format!("Shared/New.{ext}");
            let outside = format!("Private/Old.{ext}");
            let mut original = Vault::default();
            original.index_folders(&from);
            original.index_folders(&outside);
            let names = if ext == "md" {
                &mut original.paths
            } else {
                &mut original.assets
            };
            names.insert(from.clone());
            names.insert(outside.clone());
            let moved = local_projection(&original, &from, &to, false).unwrap();
            let names = if ext == "md" {
                &moved.paths
            } else {
                &moved.assets
            };
            assert!(names.contains(&outside) && names.contains(&to) && !names.contains(&from));
            let mut interrupted = original.clone();
            let names = if ext == "md" {
                &mut interrupted.paths
            } else {
                &mut interrupted.assets
            };
            names.insert(to.clone());
            let prior = before_download_copy(&interrupted, &to).unwrap();
            assert!(same_namespace(&prior, &original));
            assert!(same_namespace(
                &local_projection(&prior, &from, &to, false).unwrap(),
                &moved
            ));
            let restored = local_projection(&moved, &from, &to, true).unwrap();
            assert!(same_namespace(&original, &restored));
            assert!(local_projection(&original, &from, &outside, false).is_err());
        }
    }

    #[test]
    fn new_excluded_name_invalidates_move_before_copy() {
        fn inventory(index: Vault) -> Inventory {
            Inventory {
                move_index: Some(Box::new(index)),
                moves: BTreeMap::from([("Old.md".into(), "New.md".into())]),
                preview: Some(("Old.md".into(), MoveLinks::default())),
                ..Inventory::default()
            }
        }
        let mut tree = Vault::default();
        tree.paths.insert("Old.md".into());
        tree.index_folders("Private/Other.md");
        let approved = inventory(tree.clone());
        assert!(
            inventory(tree.clone())
                .verify_move_links(&approved, "Old.md")
                .is_ok()
        );
        tree.paths.insert("Private/Old.md".into());
        assert!(
            inventory(tree)
                .verify_move_links(&approved, "Old.md")
                .is_err()
        );
    }
}
