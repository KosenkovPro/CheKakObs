use super::*;

fn read_for_preview(tree: &Vault, path: &str) -> Result<Note> {
    use std::io::Read;
    const MAX: u64 = 2 * 1024 * 1024;
    let mut raw = String::new();
    fs::File::open(tree.checked(path)?)
        .map_err(err)?
        .take(MAX + 1)
        .read_to_string(&mut raw)
        .map_err(err)?;
    if raw.len() as u64 > MAX {
        return Err("Слишком большая заметка".into());
    }
    Vault::decode_note(path, &raw, tree.revision(path, raw.as_bytes()))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveLinkEntry {
    pub path: String,
    pub side: usize,
    pub moved_note: bool,
    pub changes: usize,
    pub warnings: usize,
    pub truncated: bool,
    pub examples: Vec<String>,
    pub notices: Vec<String>,
}

#[derive(Default)]
pub struct MoveLinks {
    pub planned_moves: [usize; 2],
    pub scanned: usize,
    pub skipped: usize,
    pub changes: usize,
    pub warnings: usize,
    pub entries: Vec<MoveLinkEntry>,
    pub omitted: usize,
}

fn examples(mut values: Vec<String>) -> Vec<String> {
    values.truncate(4);
    for value in &mut values {
        if value.len() > 1024 {
            value.truncate(value.floor_char_boundary(1024));
            value.push('…');
            value.shrink_to_fit();
        }
    }
    values.shrink_to_fit();
    values
}

impl MoveLinks {
    pub(super) fn record(
        &mut self,
        side: usize,
        path: &str,
        moved_note: bool,
        details: Vec<String>,
        warnings: Vec<String>,
    ) {
        self.scanned += 1;
        self.changes += details.len();
        self.warnings += warnings.len();
        if details.is_empty() && warnings.is_empty() {
            return;
        }
        if self.entries.len() >= 2048 {
            self.omitted += 1;
            return;
        }
        self.entries.push(MoveLinkEntry {
            path: path.to_owned(),
            side,
            moved_note,
            changes: details.len(),
            warnings: warnings.len(),
            truncated: details.len() > 4
                || warnings.len() > 4
                || details.iter().chain(&warnings).any(|s| s.len() > 1024),
            examples: examples(details),
            notices: examples(warnings),
        });
    }
}

impl Pair {
    pub fn has_planned_moves(&self) -> bool {
        self.rows.iter().any(|r| r.staged_move && r.selected()) && !self.move_blocked()
    }

    /// Model the selected transfers on each receiving side, resolving the
    /// projected note text against the tree before and after the batch.
    pub fn inspect_plan_links(&self, progress: &Progress) -> Result<MoveLinks> {
        if !self.has_planned_moves() {
            return Err("Выберите перенос и проверьте копирование".into());
        }
        let trees = self.checked_trees(progress)?;
        let mut report = MoveLinks::default();
        for (side, tree) in trees.iter().enumerate() {
            let moves: BTreeMap<_, _> = self
                .rows
                .iter()
                .filter(|r| r.selected() && r.staged_move)
                .filter_map(Row::movement)
                .filter(|h| h.source != side)
                .map(|h| (h.old_path.clone(), h.new_path.clone()))
                .collect();
            if moves.is_empty() {
                continue;
            }
            report.planned_moves[side] = moves.len();
            let original: BTreeMap<_, _> = moves
                .iter()
                .map(|(old, new)| (new.clone(), old.clone()))
                .collect();
            let mut next = tree.clone();
            let mut inputs = BTreeMap::new();
            for row in self.rows.iter().filter(|r| r.selected()) {
                progress.check()?;
                if row.deleting() {
                    if row.attachment() {
                        next.assets.remove(row.path());
                    } else {
                        next.paths.remove(row.path());
                    }
                    continue;
                }
                next.index_folders(row.path());
                if row.attachment() {
                    next.assets.insert(row.path.clone());
                } else {
                    next.paths.insert(row.path.clone());
                    inputs.insert(row.path(), (row, row.source()));
                }
                if let Some(copy) = row.kept() {
                    if self.scope.excludes(copy)
                        || tree.paths.contains(copy)
                        || tree.assets.contains(copy)
                    {
                        return Err("Проверьте путь конфликтной копии".into());
                    }
                    next.index_folders(copy);
                    if row.attachment() {
                        next.assets.insert(copy.to_owned());
                    } else {
                        next.paths.insert(copy.to_owned());
                        inputs.insert(copy, (row, Some(1)));
                    }
                }
            }
            let blocked = drafts(tree)?;
            let mut inspect = tree.project_move_links(&next, moves);
            for (i, path) in next.paths.iter().enumerate() {
                progress.check()?;
                if self.scope.excludes(path) {
                    continue;
                }
                progress.update(Phase::Comparing, i, next.paths.len(), path);
                if !blocked.is_empty() && blocked.contains(&hash(path.as_bytes())) {
                    report.skipped += 1;
                    continue;
                }
                let candidate = match inputs.get(path.as_str()).copied() {
                    Some((row, Some(source))) => {
                        let read = read_for_preview(&trees[source], row.path());
                        if let Ok(n) = &read
                            && row.copies[source].as_ref().is_none_or(|s| s.rev != n.rev)
                        {
                            return Err("Содержимое изменилось. Обновите список".into());
                        }
                        read
                    }
                    Some((row, None)) => {
                        let raw = row.merged().ok_or("Нет результата объединения")?;
                        if raw.len() > 2 * 1024 * 1024 {
                            report.skipped += 1;
                            continue;
                        }
                        Vault::decode_note(path, raw, tree.revision(path, raw.as_bytes()))
                    }
                    None => read_for_preview(tree, path),
                };
                let Ok(mut note) = candidate else {
                    report.skipped += 1;
                    continue;
                };
                // The resolver rebases links inside a moved note from its
                // original directory. A conflict copy uses its final path.
                note.path = original.get(path).unwrap_or(path).clone();
                let sender = inputs.get(path.as_str()).and_then(|(row, source)| {
                    let source = (*source)?;
                    (source != side && row.path() == note.path).then_some(&trees[source])
                });
                let (_, details, warnings) = inspect(&note, sender);
                report.record(side, path, original.contains_key(path), details, warnings);
            }
        }
        progress.check()?;
        Ok(report)
    }

    /// Compare the receiving tree with a projection of this one move. Do not
    /// read excluded files or feed proposed edits back into the transfer plan.
    pub fn inspect_move(&self, index: usize, progress: &Progress) -> Result<MoveLinks> {
        let hint = self
            .rows
            .get(index)
            .and_then(Row::movement)
            .ok_or("Нет переноса")?;
        let source = Vault::open_interruptible(&self.roots[hint.source], || progress.check())?;
        let tree = Vault::open_interruptible(&self.roots[1 - hint.source], || progress.check())?;
        if source.root != self.roots[hint.source]
            || tree.root != self.roots[1 - hint.source]
            || Scope::load(&source, &tree)? != self.scope
        {
            return Err("Папки или исключения изменились. Обновите список".into());
        }
        let check = || -> Result<()> {
            for path in [&hint.old_path, &hint.new_path] {
                if hint.copied && path == &hint.new_path {
                    let expected = self.rows[index].copies[1 - hint.source]
                        .as_ref()
                        .ok_or("Нет исходной версии")?;
                    for v in [&source, &tree] {
                        if has_draft(v, path)?
                            || scan_stamp(v, path, Some(progress))?.is_none_or(|stamp| {
                                stamp.digest != expected.digest || stamp.length != expected.length
                            })
                        {
                            return Err("Новая копия изменилась. Обновите список".into());
                        }
                    }
                    continue;
                }
                let row = self
                    .rows
                    .iter()
                    .find(|r| &r.path == path)
                    .ok_or("Нет строки")?;
                for (side, v) in [(hint.source, &source), (1 - hint.source, &tree)] {
                    if has_draft(v, path)?
                        || scan_stamp(v, path, Some(progress))? != row.copies[side]
                    {
                        return Err("Перенос изменился. Обновите список".into());
                    }
                }
            }
            Ok(())
        };
        check()?;
        let blocked = drafts(&tree)?;
        let mut next = tree.clone();
        next.index_folders(&hint.new_path);
        let attachment = media::supported(&hint.old_path);
        if attachment {
            next.assets.remove(&hint.old_path);
            next.assets.insert(hint.new_path.clone());
        } else {
            next.paths.remove(&hint.old_path);
            next.paths.insert(hint.new_path.clone());
        }
        let mut report = MoveLinks::default();
        let mut inspect = tree.project_move_links(
            &next,
            BTreeMap::from([(hint.old_path.clone(), hint.new_path.clone())]),
        );
        // An attachment can be referenced by notes but is never a note itself.
        let paths = (!attachment).then_some(&hint.old_path).into_iter().chain(
            tree.paths
                .iter()
                .filter(|p| *p != &hint.old_path && *p != &hint.new_path),
        );
        for (i, path) in paths.enumerate() {
            progress.check()?;
            if self.scope.excludes(path) {
                continue;
            }
            progress.update(Phase::Comparing, i, tree.paths.len(), path);
            if !blocked.is_empty() && blocked.contains(&hash(path.as_bytes())) {
                report.skipped += 1;
                continue;
            }
            let Ok(note) = read_for_preview(&tree, path) else {
                report.skipped += 1;
                continue;
            };
            let (_, details, warnings) = inspect(&note, None);
            report.record(
                1 - hint.source,
                path,
                path == &hint.old_path,
                details,
                warnings,
            );
        }
        check()?;
        progress.check()?;
        Ok(report)
    }
}
