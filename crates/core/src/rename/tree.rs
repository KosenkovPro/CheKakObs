type TreePositions = (BTreeSet<String>, Vec<(PathBuf, PathBuf)>);

use super::*;
mod copy;
pub use copy::TreeCopyPlan;
pub(crate) type Snapshot = std::collections::BTreeMap<String, String>;

#[cfg(windows)]
pub(crate) fn transfer(source: &Path, dest: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    // MoveFileEx without REPLACE_EXISTING or COPY_ALLOWED. Both buffers are terminated.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileExW(
            wide(source).as_ptr(),
            wide(dest).as_ptr(),
            0,
        )
    } == 0
    {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
}
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "android"))]
pub(crate) fn transfer(source: &Path, dest: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, source, CWD, dest, RenameFlags::NOREPLACE).map_err(err)
}
#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
)))]
pub(crate) fn transfer(_source: &Path, _dest: &Path) -> Result<()> {
    Err("Платформа не поддерживает безопасный перенос".into())
}
// Inspect directory entries because on a case-insensitive volume both
// spellings can pass try_exists() before AND after the rename.
pub(super) fn case_change(from: &Path, to: &Path) -> bool {
    let (Some(a), Some(b)) = (
        from.file_name().and_then(|n| n.to_str()),
        to.file_name().and_then(|n| n.to_str()),
    ) else {
        return false;
    };
    from.parent() == to.parent() && a != b && a.to_lowercase() == b.to_lowercase()
}
fn spelling(old: &Path, new: &Path) -> Result<bool> {
    let mut before = false;
    let mut after = false;
    for entry in fs::read_dir(old.parent().ok_or("Недоступная папка")?).map_err(err)?
    {
        let name = entry.map_err(err)?.file_name();
        before |= old.file_name() == Some(name.as_os_str());
        after |= new.file_name() == Some(name.as_os_str());
    }
    if before == after {
        return Err("Неоднозначное или изменённое имя".into());
    }
    let (present, other) = if after { (new, old) } else { (old, new) };
    if other.symlink_metadata().is_ok() && !same_file::is_same_file(present, other).map_err(err)? {
        return Err("Путь занят другим объектом".into());
    }
    Ok(after)
}
pub(super) fn destination_taken(source: &Path, dest: &Path) -> Result<bool> {
    if case_change(source, dest) {
        return spelling(source, dest);
    }
    Ok(dest.symlink_metadata().is_ok() || dest.try_exists().map_err(err)?)
}

impl RenamePlan {
    fn current_path(&self, path: &str, moved: &BTreeSet<String>) -> String {
        let root = if self.batch.is_empty() {
            Some(self.from.as_str())
        } else {
            self.batch_root(path).map(|(from, _)| from)
        };
        if root.is_some_and(|from| moved.contains(from)) {
            self.translated(path)
        } else {
            path.to_owned()
        }
    }
    fn translated(&self, path: &str) -> String {
        self.remap(path).unwrap_or_else(|| path.into())
    }
}
impl Vault {
    pub fn movable_entry(&self, path: &str) -> bool {
        self.folders.contains(path) || self.assets.contains(path) || self.canvases.contains(path)
    }
    pub(super) fn snapshot_tree(&self, path: &str) -> Result<Snapshot> {
        self.snapshot_with(path, |p| self.open_move_input(p), &|| false)
    }
    pub(crate) fn snapshot_with(
        &self,
        path: &str,
        mut open: impl FnMut(&Path) -> Result<fs::File>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Snapshot> {
        let root = self.entry_destination(path.trim_end_matches('/'))?;
        let mut files = Snapshot::new();
        for entry in walkdir::WalkDir::new(&root).follow_root_links(false) {
            if cancelled() {
                return Err("Просмотр закрыт".into());
            }
            let entry = entry.map_err(err)?;
            let p = entry.path();
            let folder = entry.file_type().is_dir();
            if entry.path_is_symlink()
                || (!folder && !entry.file_type().is_file())
                || p.canonicalize().map_err(err)? != p
                || (entry.depth() == 0 && folder != path.ends_with('/'))
            {
                return Err(format!("Недопустимый объект · {}", p.display()));
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if p.symlink_metadata().map_err(err)?.file_attributes() & 0x400 != 0 {
                    return Err("Папка содержит точку повторного анализа".into());
                }
            }
            let name = crate::file_paths::disk_relative(p.strip_prefix(&self.root).map_err(err)?)
                .ok_or("Недопустимый путь")?;
            self.validate_note_path(&format!("{name}/check.md"))?;
            let key = if folder { format!("{name}/") } else { name };
            if !self.paths.contains(&key) && !self.movable_entry(&key) {
                return Err(format!("Перенос не поддерживается · {key}"));
            }
            let digest = if folder {
                String::new()
            } else if self.canvases.contains(&key) || self.bases.contains(&key) {
                // Validate and hash the same bytes. Never serialize a projection over the file.
                use std::io::Read;
                let canvas = self.canvases.contains(&key);
                let limit = if canvas { 8 * 1024 * 1024 } else { 1024 * 1024 };
                let mut raw = String::new();
                open(p)?
                    .take(limit + 1)
                    .read_to_string(&mut raw)
                    .map_err(|e| format!("{key} · {e}"))?;
                if raw.len() as u64 > limit {
                    return Err(format!("Документ слишком велик для переноса · {key}"));
                }
                if canvas {
                    self.check_canvas_move(&key, &raw)
                } else {
                    crate::bases::check_inline_source(raw.strip_prefix('\u{feff}').unwrap_or(&raw))
                }
                .map_err(|e| format!("{key} · {e}"))?;
                blake3::hash(raw.as_bytes()).to_string()
            } else {
                let mut h = blake3::Hasher::new();
                h.update_reader(open(p)?).map_err(err)?;
                h.finalize().to_string()
            };
            files.insert(
                key.strip_prefix(path).ok_or("Изменился путь")?.to_owned(),
                digest,
            );
        }
        Ok(files)
    }
    pub fn entry_revision(&self, path: &str) -> Result<String> {
        if !self.movable_entry(path) {
            return Err("Неподдерживаемый тип файла".into());
        }
        self.tree_revision(path, &self.snapshot_tree(path)?)
    }
    fn tree_revision(&self, path: &str, tree: &Snapshot) -> Result<String> {
        Ok(self.revision(path, &serde_json::to_vec(tree).map_err(err)?))
    }
    pub fn plan_entry_rename(&self, from: &str, to: &str, rev: &str) -> Result<RenamePlan> {
        self.plan_tree_at(from, to, Some(rev))
    }
    pub(super) fn plan_tree(&self, from: &str, to: &str) -> Result<RenamePlan> {
        self.plan_tree_at(from, to, None)
    }
    fn plan_tree_at(&self, from: &str, to: &str, rev: Option<&str>) -> Result<RenamePlan> {
        if !self.movable_entry(from) {
            return Err("Перенос недоступен".into());
        }
        let folder = from.ends_with('/');
        let name = if folder {
            to.strip_suffix('/').unwrap_or(to)
        } else {
            to
        };
        let dest = self.entry_destination(name)?;
        let source = self.entry_destination(from.trim_end_matches('/'))?;
        if destination_taken(&source, &dest)?
            || name.contains(['#', '[', ']', '^', '%'])
            || (folder && dest.parent().unwrap().starts_with(self.root.join(from)))
        {
            return Err("Недопустимое или занятое имя".into());
        }
        if !folder
            && !matches!((source.extension(),dest.extension()),(Some(a),Some(b)) if a.eq_ignore_ascii_case(b))
        {
            return Err("Сохраните расширение вложения".into());
        }
        let to = if folder {
            format!("{name}/")
        } else {
            name.into()
        };
        let tree = self.snapshot_tree(from)?;
        if let Some(expected) = rev
            && self.tree_revision(from, &tree)? != expected
        {
            return Err("Содержимое изменилось. Повторите переименование".into());
        }
        let plan = RenamePlan {
            from: from.into(),
            to,
            batch: Default::default(),
            tree: Some(tree),
            rev: String::new(),
            raw: String::new(),
            edits: vec![],
            dependencies: Default::default(),
            matches: vec![],
            warnings: vec![],
            details: vec![],
        };
        let mut next = self.clone();
        for paths in [
            &mut next.paths,
            &mut next.assets,
            &mut next.folders,
            &mut next.canvases,
            &mut next.bases,
        ] {
            *paths = paths.iter().map(|p| plan.translated(p)).collect();
        }
        self.link_plan(next, plan)
    }
    pub fn plan_move_files(&self, files: &BTreeSet<String>, folder: &str) -> Result<RenamePlan> {
        self.plan_move_roots(files, folder, false, &mut Vec::new())
    }

    pub fn review_move_files(
        &self,
        files: &BTreeSet<String>,
        folder: &str,
    ) -> (Result<RenamePlan>, Vec<MoveConflict>) {
        let mut conflicts = Vec::new();
        // An edited group still needs a visible move row when only one root remains.
        let result = self.plan_move_roots(files, folder, true, &mut conflicts);
        (result, conflicts)
    }
    fn plan_move_roots(
        &self,
        files: &BTreeSet<String>,
        folder: &str,
        retain_batch: bool,
        conflicts: &mut Vec<MoveConflict>,
    ) -> Result<RenamePlan> {
        if files.is_empty() {
            return Err("Выберите файлы или папки".into());
        }
        if !folder.is_empty() && !self.folders.contains(folder) {
            return Err("Папка назначения недоступна".into());
        }
        let batch = self.move_targets(files, folder, conflicts)?;
        if !retain_batch && files.len() == 1 {
            let (path, to) = batch.first_key_value().ok_or("Выберите файлы или папки")?;
            return self.plan_rename(path, to);
        }
        let mut snapshot = Snapshot::new();
        for path in batch.keys() {
            for (relative, digest) in self.snapshot_tree(path)? {
                snapshot.insert(format!("{path}{relative}"), digest);
            }
        }
        let (from, to) = batch.first_key_value().unwrap();
        let plan = RenamePlan {
            from: from.clone(),
            to: to.clone(),
            tree: Some(snapshot),
            batch,
            rev: String::new(),
            raw: String::new(),
            edits: vec![],
            details: vec![],
            dependencies: Default::default(),
            matches: vec![],
            warnings: vec![],
        };
        let mut next = self.clone();
        for paths in [
            &mut next.paths,
            &mut next.assets,
            &mut next.folders,
            &mut next.canvases,
            &mut next.bases,
        ] {
            *paths = paths.iter().map(|p| plan.translated(p)).collect();
        }
        self.link_plan(next, plan)
    }
    pub(super) fn rebuild_plan(&self, p: &RenamePlan) -> Result<RenamePlan> {
        if p.batch.is_empty() {
            return self.plan_rename(&p.from, &p.to);
        }
        let dest = p.to.trim_end_matches('/');
        let folder = dest.rfind('/').map_or("", |i| &dest[..=i]);
        let roots = p.batch.keys().cloned().collect();
        self.plan_move_roots(&roots, folder, true, &mut Vec::new())
    }
    // Keep original full paths as journal keys, including empty directories.
    // Single-tree journals retain the older relative-key representation.
    fn transfer_snapshot(&self, p: &RenamePlan, moved: &BTreeSet<String>) -> Result<Snapshot> {
        if p.batch.is_empty() {
            return self.snapshot_tree(if moved.contains(&p.from) {
                &p.to
            } else {
                &p.from
            });
        }
        let mut snapshot = Snapshot::new();
        for (from, to) in &p.batch {
            let current = if moved.contains(from) { to } else { from };
            for (relative, digest) in self.snapshot_tree(current)? {
                snapshot.insert(format!("{from}{relative}"), digest);
            }
        }
        Ok(snapshot)
    }
    // Use original names as keys even after a partial move or a link rewrite.
    // The journal can describe a mixture of source and destination paths.
    fn claim_tree(
        &self,
        p: &RenamePlan,
        moved: &BTreeSet<String>,
        claims: &mut Claims,
    ) -> Result<()> {
        let mut paths: BTreeSet<_> = p.edits.iter().map(|e| e.path.clone()).collect();
        for key in p.tree.as_ref().ok_or("Нет снимка переноса")?.keys() {
            let path = if p.batch.is_empty() {
                format!("{}{key}", p.from)
            } else {
                key.clone()
            };
            if Path::new(&path).extension().is_some_and(|ext| {
                ["md", "base", "canvas"]
                    .iter()
                    .any(|kind| ext.eq_ignore_ascii_case(kind))
            }) && !path.ends_with('/')
            {
                paths.insert(path);
            }
        }
        for original in paths {
            let current = p.current_path(&original, moved);
            let path = self.checked_entry(&current)?;
            if let Some(lock) = claims.get(&original) {
                lock.verify(&path)?;
            } else {
                let lock = NoteLock::acquire(&path).map_err(|e| format!("{e} · {current}"))?;
                claims.insert(original, lock);
            }
        }
        Ok(())
    }
    // Keep unmodified files stable while link edits are written. NoteLock
    // coordinates our own writers, FILE_SHARE_READ also excludes other apps.
    // Rewritten notes are pinned separately after their atomic replacements.
    #[cfg(windows)]
    fn pin_tree_inputs(
        &self,
        plan: &RenamePlan,
        moved: &BTreeSet<String>,
        claims: &Claims,
    ) -> Result<Vec<fs::File>> {
        let rewritten: BTreeSet<_> = plan.edits.iter().map(|e| e.path.as_str()).collect();
        let mut files = Vec::new();
        for (key, digest) in plan.tree.as_ref().ok_or("Нет снимка переноса")? {
            if digest.is_empty() {
                continue;
            }
            let original = if plan.batch.is_empty() {
                format!("{}{key}", plan.from)
            } else {
                key.clone()
            };
            if rewritten.contains(original.as_str()) {
                continue;
            }
            let path = plan.current_path(&original, moved);
            let file = access::external_input(&self.canonical_file(&path)?)
                .map_err(|e| format!("{e} · {path}"))?;
            if self.restricted_inputs && !crate::reader::unique(&file) {
                return Err(format!("Обнаружена жёсткая ссылка · {path}"));
            }
            if let Some(lock) = claims.get(&original) {
                lock.verify_file(&file)
                    .map_err(|e| format!("{e} · {path}"))?;
            }
            files.push(file);
        }
        Ok(files)
    }

    pub(crate) fn refresh_move(&mut self) -> Result<()> {
        if let Some(mut next) = self.rescan(&[])? {
            next.missing.clone_from(&self.missing);
            *self = next;
        }
        Ok(())
    }
    // A folder move can restore a missing editor or adopt a checkpoint
    // without creating any individual Markdown file through create_checked.
    fn check_tree_destinations(&self, plan: &RenamePlan) -> Result<()> {
        let mut reserved = None;
        for (key, digest) in plan.tree.as_ref().ok_or("Нет снимка переноса")? {
            if digest.is_empty() {
                continue;
            }
            let original = if plan.batch.is_empty() {
                format!("{}{key}", plan.from)
            } else {
                key.clone()
            };
            let dest = plan.translated(&original);
            if !dest.to_ascii_lowercase().ends_with(".md") {
                continue;
            }
            if reserved.is_none() {
                reserved = Some(copy::reserved(self, &|| false)?);
            }
            let names = reserved.as_ref().unwrap();
            for path in [&original, &dest] {
                if names.contains(&crate::pair::path_key(path)) || self.legacy_draft_exists(path)? {
                    return Err(format!(
                        "Имя занято черновиком или открытой заметкой · {path}"
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn apply_tree(
        &mut self,
        plan: RenamePlan,
        policy: LinkPolicy,
        prior_paths: history_paths::Hints,
        journal_started: &mut bool,
    ) -> Result<()> {
        let mut claims = Claims::new();
        let initial = BTreeSet::new();
        self.claim_tree(&plan, &initial, &mut claims)?;
        if self.transfer_snapshot(&plan, &initial)? != *plan.tree.as_ref().unwrap() {
            return Err("Состав изменился до переноса".into());
        }
        for edit in &plan.edits {
            if self.changed(&edit.path, &edit.rev) {
                return Err(format!("Ссылка изменена извне · {}", edit.path));
            }
            let file = self.checked(&edit.path)?;
            access::preflight(&file, &file)?;
        }
        self.check_tree_destinations(&plan)?;
        let mut targets = vec![];
        for (from, to) in plan.moves() {
            let source = self.entry_destination(from.trim_end_matches('/'))?;
            let dest = self.entry_destination(to.trim_end_matches('/'))?;
            if self.contains_note(&from) {
                access::writable(&source)?;
            }
            targets.push((from, source, dest));
        }
        let mut j = Journal {
            prior_paths,
            plan,
            phase: Phase::Prepared,
            link_run: None,
            copy_key: None,
            skipped: policy == LinkPolicy::Skip,
        };
        *journal_started = true;
        self.journal(&j)?;
        let result = (|| -> Result<()> {
            if let Err(e) = self.check_tree_destinations(&j.plan) {
                j.phase = Phase::Undone;
                self.journal(&j)?;
                return Err(e);
            }
            let mut moved = BTreeSet::new();
            for (from, source, dest) in targets {
                if let Err(e) = transfer(&source, &dest) {
                    if moved.is_empty() {
                        j.phase = Phase::Undone;
                        self.journal(&j)?;
                    }
                    return Err(e);
                }
                moved.insert(from);
                #[cfg(test)]
                trash::interrupt("tree-moved");
            }
            self.refresh_move()?;
            let p = &j.plan;
            self.claim_tree(p, &moved, &mut claims)?;
            #[cfg(windows)]
            let _inputs = self.pin_tree_inputs(p, &moved, &claims)?;
            if self.transfer_snapshot(p, &moved)? != *p.tree.as_ref().unwrap() {
                return Err("Состав изменился при переносе".into());
            }
            self.check_tree_destinations(p)?;
            // Only a durable Created record permits the first link rewrite.
            j.phase = Phase::Created;
            self.publish_rename_links(&mut j, &mut claims)?;
            let _links = self.pin_rename_links(&j.plan, &claims, true)?;
            j.phase = Phase::Complete;
            self.journal(&j)
        })();
        if let Err(e) = result {
            if j.phase == Phase::Undone {
                return Err(e);
            }
            return match self.rollback_claimed(&mut j, &mut claims, None) {
                Ok(_) => Err(format!("{e} · изменения отменены")),
                Err(reason) => Err(format!("{e} · откат остановлен · {reason}")),
            };
        }
        Ok(())
    }

    fn tree_positions(&self, j: &Journal) -> Result<TreePositions> {
        let p = &j.plan;
        let mut moved = BTreeSet::new();
        let mut targets = vec![];
        for (from, to) in p.moves() {
            let old = self.entry_destination(from.trim_end_matches('/'))?;
            let new = self.entry_destination(to.trim_end_matches('/'))?;
            let transferred = if case_change(&old, &new) {
                spelling(&old, &new)?
            } else {
                let before = old.try_exists().map_err(err)?;
                let after = new.try_exists().map_err(err)?;
                // During preparation a different writer may have won the
                // destination. Never move or remove that writer's file.
                if before && j.phase == Phase::Prepared {
                    false
                } else if before == after {
                    return Err(format!(
                        "Исходное имя занято или объект недоступен · {from}"
                    ));
                } else {
                    after
                }
            };
            if transferred {
                moved.insert(from);
                targets.push((new, old));
            } else if !matches!(j.phase, Phase::Prepared | Phase::Reverting) {
                return Err(format!("Объект не перенесён · {from}"));
            }
        }
        Ok((moved, targets))
    }

    pub(super) fn prepared_moves(&self, j: &Journal) -> Result<Vec<(String, String)>> {
        let (moved, _) = self.tree_positions(j)?;
        Ok(j.reverse_moves()
            .into_iter()
            .filter(|(_, from)| moved.contains(from))
            .collect())
    }

    pub(super) fn rollback_tree(
        &mut self,
        j: &mut Journal,
        reviewed: &[(String, String)],
    ) -> Result<(String, String)> {
        self.rollback_claimed(j, &mut Claims::new(), Some(reviewed))
    }

    fn rollback_claimed(
        &mut self,
        j: &mut Journal,
        claims: &mut Claims,
        reviewed: Option<&[(String, String)]>,
    ) -> Result<(String, String)> {
        self.refresh_move()?;
        j.discard_unstarted_links();
        let (moved, targets) = self.tree_positions(j)?;
        if j.phase == Phase::Prepared
            && reviewed.is_some_and(|moves| {
                moves.len() != moved.len() || moves.iter().any(|(_, from)| !moved.contains(from))
            })
        {
            return Err("Состав перенесённых файлов изменился. Откройте журнал заново".into());
        }
        let p = &j.plan;
        let complete = j.phase == Phase::Complete;
        self.claim_tree(p, &moved, claims)?;
        let mut expected = p.tree.clone().unwrap();
        let mut restore = vec![];
        for e in &p.edits {
            let key = if p.batch.is_empty() {
                e.path.strip_prefix(&p.from)
            } else {
                p.batch_root(&e.path).map(|_| e.path.as_str())
            };
            let path = p.current_path(&e.path, &moved);
            let rev = self.revision(&path, e.after.as_bytes());
            if !moved.is_empty() && j.phase != Phase::Prepared && !self.changed(&path, &rev) {
                e.verify_publication(claims)?;
                if let Some(key) = key {
                    expected.insert(key.into(), blake3::hash(e.after.as_bytes()).to_string());
                }
                restore.push((path, rev, e))
            } else if complete || self.changed(&path, &self.revision(&path, e.before.as_bytes())) {
                return Err(format!("Ссылка изменена извне · {path}"));
            }
        }
        if self.transfer_snapshot(p, &moved)? != expected {
            return Err("Содержимое изменено извне. Откат остановлен".into());
        }
        if !moved.is_empty() {
            self.check_tree_destinations(p)?;
        }
        for (path, _, _) in &restore {
            self.require_clean_move_note(path)?;
        }
        // Prepared has never published link edits. Keep that evidence across
        // another interruption even if an unrelated destination now exists.
        if j.phase != Phase::Prepared {
            j.phase = Phase::Reverting;
            self.journal(j)?;
        }
        for (path, rev, edit) in restore {
            self.restore_move_link(
                &path,
                &rev,
                &normalized(&edit.before),
                claims.get_mut(&edit.path).ok_or("Нет блокировки заметки")?,
            )?;
        }
        if !moved.is_empty() {
            if self.transfer_snapshot(p, &moved)? != *p.tree.as_ref().unwrap() {
                return Err("Файлы изменились при откате".into());
            }
            self.check_tree_destinations(p)?;
            for (new, old) in targets.into_iter().rev() {
                transfer(&new, &old)?;
                #[cfg(test)]
                trash::interrupt("tree-restored");
            }
            self.refresh_move()?;
        }
        // Open after the reverse moves so Windows can rename the directories.
        let _links = self.pin_rename_links(p, claims, false)?;
        let original = BTreeSet::new();
        #[cfg(windows)]
        let _inputs = self.pin_tree_inputs(p, &original, claims)?;
        if self.transfer_snapshot(p, &original)? != *p.tree.as_ref().unwrap() {
            return Err("Содержимое изменилось при восстановлении исходных путей".into());
        }
        j.phase = Phase::Undone;
        self.journal(j)?;
        Ok((p.to.clone(), p.from.clone()))
    }
}
