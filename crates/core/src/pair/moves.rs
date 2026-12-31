use super::*;

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveHint {
    pub old_path: String,
    pub new_path: String,
    /// Folder where the move was observed. As with Row::source, 0 is local.
    pub source: usize,
}

impl Row {
    pub fn movement(&self) -> Option<&MoveHint> {
        self.movement.as_ref()
    }
    pub fn staged_move(&self) -> bool {
        self.staged_move
    }
}

// Matched pairs are disjoint. Only suggest unambiguous, nonempty
// content present once on each side and once in the last shared baseline.
pub(super) fn detect(rows: &mut [Row], old: &Base, next: &Base, progress: &Progress) -> Result<()> {
    let mut baseline = BTreeMap::new();
    for digest in old.common.values() {
        *baseline.entry(digest).or_insert(0usize) += 1;
    }
    let mut candidates = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        progress.check()?;
        for (side, stamp) in row.copies.iter().enumerate() {
            let Some(stamp) = stamp else { continue };
            if stamp.length == 0 || baseline.get(&stamp.digest) != Some(&1) {
                continue;
            }
            let entry = candidates.entry(&stamp.digest).or_insert([None, None]);
            entry[side] = Some(if entry[side].is_none() { i } else { usize::MAX });
        }
    }
    // Equal rows have already been removed from the comparison. Reject a
    // newly shared duplicate even if it did not appear in the baseline.
    for (path, hash) in &next.common {
        if old.common.get(path) != Some(hash) {
            candidates.remove(hash);
        }
    }
    let pairs: Vec<_> = candidates
        .into_values()
        .filter_map(|sides| {
            let [Some(a), Some(b)] = sides else {
                return None;
            };
            if a >= rows.len() || b >= rows.len() || a == b {
                return None;
            }
            let source = usize::from(rows[a].known);
            let (from, to) = if source == 0 { (b, a) } else { (a, b) };
            let previous = &rows[from];
            let added = &rows[to];
            if !previous.known
                || added.known
                || previous.conflict
                || added.conflict
                || media::category(previous.path()) != media::category(added.path())
                || [previous, added]
                    .iter()
                    .any(|r| r.interrupted || r.issue.is_some())
                || previous.copies[source].is_some()
                || added.copies[1 - source].is_some()
                || old.common.get(&previous.path) != digest(&previous.copies[1 - source])
            {
                return None;
            }
            Some((from, to, source))
        })
        .collect();
    for (from, to, source) in pairs {
        progress.check()?;
        let hint = MoveHint {
            old_path: rows[from].path.clone(),
            new_path: rows[to].path.clone(),
            source,
        };
        rows[from].movement = Some(hint.clone());
        rows[to].movement = Some(hint);
        // Keep the execution order and the activity log identical.
        if from < to {
            rows.swap(from, to);
        }
    }
    Ok(())
}

impl Pair {
    pub fn stage_move(&mut self, index: usize) -> Result<()> {
        let hint = self
            .rows
            .get(index)
            .and_then(Row::movement)
            .cloned()
            .ok_or("Нет переноса")?;
        let old = self
            .rows
            .iter()
            .position(|r| r.path == hint.old_path)
            .ok_or("Нет старого пути")?;
        let new = self
            .rows
            .iter()
            .position(|r| r.path == hint.new_path)
            .ok_or("Нет нового пути")?;
        if new >= old
            || !self.rows[new].available(hint.source)
            || !self.rows[old].available(hint.source)
        {
            return Err("Обновите сравнение".into());
        }
        self.choose(new, Some(hint.source));
        self.choose(old, Some(hint.source));
        self.rows[old].staged_move = true;
        Ok(())
    }

    pub fn move_blocked(&self) -> bool {
        let mut copied = BTreeSet::new();
        for row in &self.rows {
            let Some(hint) = row.movement() else { continue };
            if !row.selected() {
                continue;
            }
            if row.path == hint.new_path && row.source() == Some(hint.source) {
                copied.insert(row.path.as_str());
            } else if row.staged_move && !copied.contains(hint.new_path.as_str()) {
                return true;
            }
        }
        false
    }

    pub(super) fn hold_copies(
        trees: &[Vault; 2],
        path: &str,
        expected: &Stamp,
    ) -> Result<[fs::File; 2]> {
        Ok([
            media::hold_copy(&trees[0], path, &expected.digest, expected.length)?,
            media::hold_copy(&trees[1], path, &expected.digest, expected.length)?,
        ])
    }

    pub(super) fn hold_move_destination(
        row: &Row,
        trees: &[Vault; 2],
    ) -> Result<Option<[fs::File; 2]>> {
        if !row.staged_move {
            return Ok(None);
        }
        let hint = row.movement().ok_or("Обновите сравнение")?;
        let expected = row.copies[1 - hint.source]
            .as_ref()
            .ok_or("Нет исходной версии")?;
        Self::hold_copies(trees, &hint.new_path, expected).map(Some)
    }
}
