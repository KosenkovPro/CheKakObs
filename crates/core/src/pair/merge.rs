//! Manual decisions with optional three-way suggestions from a verified archive.
use super::*;
use crate::comparison::BlockChoice;

fn side(peer: bool) -> BlockChoice {
    if peer {
        BlockChoice::Disk
    } else {
        BlockChoice::Local
    }
}

// None leaves the default local text in place without marking the block reviewed.
type Decisions = Vec<(usize, Option<BlockChoice>)>;

// Only decisions are kept in the current plan. Re-read both originals before
// restoring, since textual diff boundaries can change on a timed-out diff.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Staged {
    layout: [u8; 32],
    decisions: Vec<Option<BlockChoice>>,
    pending: PendingMerge,
    three_way: bool,
    token: [u8; 32],
}

impl Row {
    pub fn staged_token(&self) -> Option<&[u8; 32]> {
        self.staged.as_ref().map(|s| &s.token)
    }
    pub fn staged_counts(&self) -> Option<(usize, usize)> {
        let saved = self.staged.as_ref()?;
        Some((saved.decisions.len(), saved.pending.total()))
    }
    pub fn selected_pending_merge(&self) -> bool {
        self.selected()
            && self.issue().is_none()
            && self.staged_pending().is_some_and(|s| s.total() > 0)
    }
    pub fn staged_pending(&self) -> Option<&PendingMerge> {
        self.staged.as_ref().map(|saved| &saved.pending)
    }
}

/// Consequences of previewing undecided blocks with the local default.
/// Omissions are a subset, not an additional category.
#[derive(Clone, Default, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMerge {
    pub local_only: usize,
    pub peer_only: usize,
    pub uncertain: usize,
    pub omissions: usize,
}

impl PendingMerge {
    pub fn total(&self) -> usize {
        self.local_only + self.peer_only + self.uncertain
    }
}

pub struct Merge {
    layout: [u8; 32],
    baseline: Option<Vec<Option<BlockChoice>>>,
    reviewed: Vec<bool>,
    suggestions: Option<Vec<Option<bool>>>,
    undo: Vec<Decisions>,
    redo: Vec<Decisions>,
    revision: u64,
    path: String,
    copies: [Option<Stamp>; 2],
    local: Note,
    offset: usize,
    diff: comparison::Comparison,
    sections: Vec<std::ops::Range<usize>>,
}

impl Merge {
    pub fn layout(&self) -> &[u8; 32] {
        &self.layout
    }
    pub fn restored(&self) -> bool {
        self.baseline.is_some()
    }
    pub fn differs_from_plan(&self) -> bool {
        self.baseline.as_ref().is_some_and(|saved| {
            saved
                .iter()
                .enumerate()
                .any(|(i, pick)| *pick != self.choice(i))
        })
    }
    pub fn restore_plan(&mut self) {
        if let Some(saved) = &self.baseline {
            let decisions = saved
                .iter()
                .enumerate()
                .filter_map(|(i, &pick)| (pick != self.choice(i)).then_some((i, pick)))
                .collect();
            self.record(decisions);
        }
    }
    fn snapshot(&self) -> Staged {
        let mut digest = blake3::Hasher::new();
        digest.update(&self.layout);
        let decisions = (0..self.sections())
            .map(|i| {
                let choice = self.choice(i);
                digest.update(&[self.choice_code(i)]);
                choice
            })
            .collect();
        Staged {
            layout: self.layout,
            decisions,
            pending: self.pending_summary(),
            three_way: self.has_ancestor(),
            token: *digest.finalize().as_bytes(),
        }
    }
    pub fn sections(&self) -> usize {
        self.sections.len()
    }
    pub fn lines(&self) -> &[comparison::Line] {
        &self.diff.lines
    }
    pub fn section_lines(&self, section: Option<usize>) -> &[comparison::Line] {
        section
            .and_then(|i| self.sections.get(i))
            .map_or(self.lines(), |range| &self.lines()[range.clone()])
    }
    pub fn section_start(&self, section: usize) -> usize {
        self.sections.get(section).map_or(0, |range| {
            let context = self.lines()[range.clone()]
                .iter()
                .take_while(|line| line.block.is_none())
                .count();
            range.start + context
        })
    }
    pub fn choice(&self, block: usize) -> Option<BlockChoice> {
        if self.reviewed(block) {
            self.diff.choice(block)
        } else {
            None
        }
    }
    pub fn choice_code(&self, block: usize) -> u8 {
        match self.choice(block) {
            Some(BlockChoice::Local) => 0,
            Some(BlockChoice::Disk) => 1,
            None => 2,
            Some(BlockChoice::LocalThenDisk) => 3,
            Some(BlockChoice::DiskThenLocal) => 4,
            Some(BlockChoice::Inline) => 5,
        }
    }
    pub fn can_merge_line(&self, block: usize) -> bool {
        self.inline_preview(block).is_some()
    }
    pub fn inline_preview(&self, block: usize) -> Option<&str> {
        if !self.has_ancestor() {
            return None;
        }
        self.diff.inline_preview(block)
    }
    pub fn can_combine(&self, block: usize) -> bool {
        self.has_ancestor() && self.diff.can_combine(block)
    }
    pub fn chosen(&self, block: usize) -> bool {
        self.diff.from_disk(block)
    }
    /// True when choosing this side removes the entire fragment.
    pub fn empty_side(&self, block: usize, peer: bool) -> bool {
        self.diff
            .block_text(block, &self.local.text[self.offset..])
            .is_some_and(|(left, right)| {
                if peer {
                    left.is_empty()
                } else {
                    right.is_empty()
                }
            })
    }
    pub fn reviewed(&self, block: usize) -> bool {
        self.reviewed.get(block).copied().unwrap_or(false)
    }
    pub fn remaining(&self) -> usize {
        self.reviewed.iter().filter(|&&done| !done).count()
    }
    pub fn pending_summary(&self) -> PendingMerge {
        let mut summary = PendingMerge::default();
        for i in (0..self.sections()).filter(|&i| !self.reviewed(i)) {
            match self.suggested_peer(i) {
                Some(true) => summary.peer_only += 1,
                Some(false) => summary.local_only += 1,
                None => summary.uncertain += 1,
            }
            summary.omissions += usize::from(self.empty_side(i, false));
        }
        summary
    }
    pub fn next_pending(&self, start: usize) -> Option<usize> {
        self.next_matching(start, |_| true)
    }
    pub fn next_peer_edit(&self, start: usize) -> Option<usize> {
        self.next_matching(start, |i| self.suggested_peer(i) == Some(true))
    }
    pub fn next_uncertain(&self, start: usize) -> Option<usize> {
        self.next_matching(start, |i| self.suggested_peer(i).is_none())
    }
    pub fn next_omission(&self, start: usize) -> Option<usize> {
        self.next_matching(start, |i| self.empty_side(i, false))
    }
    fn next_matching(&self, start: usize, predicate: impl Fn(usize) -> bool) -> Option<usize> {
        let start = start.min(self.sections());
        (start..self.sections())
            .chain(0..start)
            .find(|&i| !self.reviewed(i) && predicate(i))
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    fn swap(&mut self, decisions: &mut Decisions) {
        for (i, pick) in decisions {
            let previous = self.choice(*i);
            self.reviewed[*i] = pick.is_some();
            self.diff.choose(*i, pick.unwrap_or(BlockChoice::Local));
            *pick = previous;
        }
        self.revision += 1;
    }
    fn record(&mut self, mut decisions: Decisions) {
        if decisions.is_empty() {
            return;
        }
        self.swap(&mut decisions);
        self.redo.clear();
        if self.undo.len() == 128 {
            self.undo.remove(0);
        }
        self.undo.push(decisions);
    }
    pub fn undo_choice(&mut self, redo: bool) -> Option<usize> {
        let mut decisions = if redo {
            self.redo.pop()?
        } else {
            self.undo.pop()?
        };
        let block = decisions[0].0;
        self.swap(&mut decisions);
        if redo {
            self.undo.push(decisions);
        } else {
            self.redo.push(decisions);
        }
        Some(block)
    }
    pub fn choose(&mut self, block: usize, peer: Option<bool>) {
        self.select(block, peer.map(side));
    }
    pub fn select(&mut self, block: usize, choice: Option<BlockChoice>) -> bool {
        if block >= self.sections()
            || (choice == Some(BlockChoice::Inline) && !self.can_merge_line(block))
            || (matches!(
                choice,
                Some(BlockChoice::LocalThenDisk | BlockChoice::DiskThenLocal)
            ) && !self.can_combine(block))
        {
            return false;
        }
        if self.choice(block) != choice {
            self.record(vec![(block, choice)]);
        }
        true
    }
    pub fn has_ancestor(&self) -> bool {
        self.suggestions.is_some()
    }
    pub fn suggested_peer(&self, block: usize) -> Option<bool> {
        self.suggestions.as_ref()?.get(block).copied().flatten()
    }
    pub fn auto_count(&self) -> usize {
        (0..self.sections())
            .filter(|&i| !self.reviewed(i) && self.suggested_peer(i).is_some())
            .count()
    }
    /// One reversible change to the review, never a write to either tree.
    pub fn choose_independent(&mut self) {
        let decisions = (0..self.sections())
            .filter(|&i| !self.reviewed(i))
            .filter_map(|i| Some((i, Some(side(self.suggested_peer(i)?)))))
            .collect();
        self.record(decisions);
    }
    pub fn choose_remaining(&mut self, peer: bool) {
        let decisions = (0..self.sections())
            .filter(|&i| !self.reviewed(i))
            .map(|i| (i, Some(side(peer))))
            .collect();
        self.record(decisions);
    }
    pub fn toggle(&mut self, block: usize) {
        self.choose(block, Some(!self.chosen(block)));
    }
    pub fn chosen_count(&self) -> usize {
        self.diff.chosen()
    }
    pub fn preview(&self) -> Result<String> {
        let body = self
            .diff
            .preview(&self.local.text[self.offset..])
            .ok_or("Не удалось собрать изменения")?;
        let text = format!("{}{body}", &self.local.text[..self.offset]);
        if properties::body(&text) != body
            || (self.offset == 0 && text.lines().next() == Some("---"))
            || text.starts_with('\u{feff}')
        {
            return Err("Выбор меняет границы YAML или BOM. Измените набор фрагментов".into());
        }
        self.local.encoded(&text)
    }
}

impl Pair {
    pub fn selected_pending(&self) -> PendingMerge {
        let mut sum = PendingMerge::default();
        // An unchanged result is staged as a side selection but can still
        // discard peer edits by default. Include those decisions too.
        for pending in self
            .rows()
            .iter()
            .filter(|row| row.selected())
            .filter_map(Row::staged_pending)
        {
            sum.local_only += pending.local_only;
            sum.peer_only += pending.peer_only;
            sum.uncertain += pending.uncertain;
            sum.omissions += pending.omissions;
        }
        sum
    }

    fn merge_ancestor(&self, row: &Row, local: &Note, offset: usize) -> Option<Note> {
        if row.interrupted || row.staged.as_ref().is_some_and(|s| !s.three_way) {
            return None;
        }
        let expected = self.old.common.get(&row.path)?;
        if row.copies.iter().any(|copy| digest(copy) == Some(expected)) {
            return None;
        }
        let raw = self.roots.iter().find_map(|root| {
            if root.canonicalize().ok()? != *root || !root.is_dir() {
                return None;
            }
            let mut vault = Vault {
                root: root.clone(),
                ..Vault::default()
            };
            vault.paths.insert(row.path.clone());
            vault.archived_pair_text(&row.path, expected)
        })?;
        if raw.lines().take(50_001).count() > 50_000 {
            return None;
        }
        let base = Vault::decode_note(&row.path, &raw, String::new()).ok()?;
        let body = properties::body(&base.text);
        if base.bom != local.bom
            || base.crlf != local.crlf
            || base.text[..base.text.len() - body.len()] != local.text[..offset]
            || (offset == 0 && body.lines().next() == Some("---"))
        {
            return None;
        }
        Some(base)
    }

    pub fn merge(&self, index: usize, values: &[Option<String>; 2]) -> Result<Merge> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if row.attachment() || row.issue.is_some() {
            return Err("Выберите заметку Markdown".into());
        }
        let read = |i: usize| -> Result<Note> {
            let raw = values[i].as_deref().ok_or("Нужны обе версии заметки")?;
            if raw.len() > 2_000_000 || raw.lines().take(50001).count() > 50000 {
                return Err("Для выбора фрагментов нужна заметка до 2 МБ и 50 000 строк".into());
            }
            if digest(&row.copies[i]) != Some(&hash(raw.as_bytes())) {
                return Err("Обновите сравнение".into());
            }
            Vault::decode_note(&row.path, raw, String::new())
        };
        let local = read(0)?;
        let peer = read(1)?;
        if local.bom != peer.bom || local.crlf != peer.crlf {
            return Err(
                "BOM или окончания строк различаются. Выберите целую версию или сохраните обе"
                    .into(),
            );
        }
        let a = properties::body(&local.text);
        let b = properties::body(&peer.text);
        let offset = local.text.len() - a.len();
        if local.text[..offset] != peer.text[..peer.text.len() - b.len()]
            || (offset == 0 && [a, b].iter().any(|s| s.lines().next() == Some("---")))
        {
            return Err(
                "Свойства YAML различаются или не закрыты. Выберите целую версию или сохраните обе"
                    .into(),
            );
        }
        let ancestor = self.merge_ancestor(row, &local, offset);
        let mut diff = match &ancestor {
            Some(base) => comparison::three_way(&base.text[offset..], b, a),
            None => comparison::compare(b, a),
        };
        let layout = diff.selection_identity(&row.path, &peer.text, &local.text);
        // Keep displayed line numbers aligned with the actual files, including YAML.
        let skip = local.text[..offset].lines().count();
        let mut sections: Vec<std::ops::Range<usize>> = Vec::new();
        for (i, line) in diff.lines.iter_mut().enumerate() {
            line.left = line.left.map(|n| n + skip);
            line.right = line.right.map(|n| n + skip);
            if let Some(block) = line.block {
                if block == sections.len() {
                    sections.push(i..i + 1);
                } else {
                    sections[block].end = i + 1;
                }
            }
        }
        // Keep up to three lines of unchanged context, without adjacent changes.
        for range in &mut sections {
            for _ in 0..3 {
                if range.start > 0 && diff.lines[range.start - 1].block.is_none() {
                    range.start -= 1;
                }
                if range.end < diff.lines.len() && diff.lines[range.end].block.is_none() {
                    range.end += 1;
                }
            }
        }
        let suggestions = ancestor.map(|_| {
            (0..sections.len())
                .map(|i| {
                    let pick = (!diff.pending(i)).then(|| diff.from_disk(i));
                    // All blocks start undecided, as in the two-way review.
                    diff.keep_local(i);
                    pick
                })
                .collect()
        });
        let mut merge = Merge {
            layout,
            suggestions,
            baseline: None,
            reviewed: vec![false; sections.len()],
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            sections,
            path: row.path.clone(),
            copies: row.copies.clone(),
            local,
            offset,
            diff,
        };
        if let Some(saved) = &row.staged {
            if saved.layout != layout || saved.decisions.len() != merge.sections() {
                return Err("Границы фрагментов изменились. Выбор в плане сохранён. Повторите сравнение или выберите «Пропустить» для сброса".into());
            }
            for (i, pick) in saved.decisions.iter().enumerate() {
                merge.reviewed[i] = pick.is_some();
                if let Some(choice) = pick
                    && !merge.diff.choose(i, *choice)
                {
                    return Err(
                        "Не удалось восстановить порядок вставок. Обновите сравнение".into(),
                    );
                }
            }
            let expected = row.merged().or_else(|| values.get(row.choice?)?.as_deref());
            if Some(merge.preview()?.as_str()) != expected {
                return Err(
                    "Не удалось восстановить итоговый текст. Выбор в плане сохранён".into(),
                );
            }
            merge.baseline = Some(saved.decisions.clone());
        }
        Ok(merge)
    }

    pub fn stage_merge(&mut self, index: usize, merge: &Merge) -> Result<()> {
        let row = self.rows.get_mut(index).ok_or("Нет строки")?;
        if row.path != merge.path
            || row.copies != merge.copies
            || row.issue.is_some()
            || row.attachment()
        {
            return Err("Обновите сравнение".into());
        }
        let data = merge.preview()?;
        let expected = hash(data.as_bytes());
        row.keep = None;
        row.paused = false;
        row.staged = Some(Box::new(merge.snapshot()));
        row.decision = Decision::Manual;
        row.choice = row.copies.iter().position(|c| digest(c) == Some(&expected));
        row.merged = row.choice.is_none().then_some(data);
        Ok(())
    }

    pub(super) fn write_merge(trees: &[Vault; 2], row: &Row, data: &str) -> Result<String> {
        let path = &row.path;
        let expected = hash(data.as_bytes());
        // Acquire both claims before publishing either half. write_document_guarded
        // moves each claim to the replacement, so the second pass protects the
        // newly merged local file as well as the original peer.
        let mut local = NoteLock::acquire(&trees[0].checked(path)?)?;
        let mut peer = NoteLock::acquire(&trees[1].checked(path)?)?;
        for i in 0..2 {
            let v = &trees[i];
            let old = row.copies[i].as_ref().ok_or("Нет версии")?;
            let (claim, other, digest, length) = if i == 0 {
                let prior = row.copies[1].as_ref().ok_or("Нет второй версии")?;
                (&mut local, &peer, &prior.digest, prior.length)
            } else {
                (&mut peer, &local, &expected, data.len())
            };
            let guard =
                markdown::Counterpart::open(&trees[1 - i], path, other, digest, length, i == 0)?;
            guard.verify(v)?;
            v.write_document_guarded(
                path,
                &old.rev,
                Some(claim),
                DocumentKind::Note,
                |_| Ok(data.to_owned()),
                |_| guard.verify(v),
            )?;
        }
        let first = media::hold_copy(&trees[0], path, &expected, data.len())?;
        let second = media::hold_copy(&trees[1], path, &expected, data.len())?;
        local.verify_file(&first)?;
        peer.verify_file(&second)?;
        Ok(expected)
    }
}
