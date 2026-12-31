type UndoChanges = (Vec<(String, String)>, BTreeSet<String>);

use super::*;
use serde::Deserialize;
mod dependencies;
mod names;
pub use dependencies::DocumentLink;
use names::Names;
mod tree;
pub use tree::TreeCopyPlan;
mod publication;
mod targets;
pub use targets::{MoveBlock, MoveConflict};
mod history_paths;
mod recovery_links;
pub use recovery_links::RecoveryLinks;
pub fn relocated(path: &str, old: &str, new: &str) -> Option<String> {
    path.strip_prefix(old)
        .filter(|tail| tail.is_empty() || old.ends_with('/'))
        .map(|tail| format!("{new}{tail}"))
}

#[derive(Debug)]
pub enum RenameFailure {
    /// No transaction journal or destination has been written.
    Rejected(String),
    /// The transaction may have started. Consult recovery before retrying.
    Transaction(String),
}

impl RenameFailure {
    pub fn into_message(self) -> String {
        match self {
            Self::Rejected(message) | Self::Transaction(message) => message,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LinkPolicy {
    Once,
    Always,
    Skip,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Change {
    path: String,
    rev: String,
    before: String,
    after: String,
    count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    published: Option<[u64; 3]>,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct RenamePlan {
    from: String,
    to: String,
    rev: String,
    raw: String,
    #[serde(default)]
    tree: Option<tree::Snapshot>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    batch: std::collections::BTreeMap<String, String>,
    edits: Vec<Change>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dependencies: Vec<DocumentLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    matches: Vec<(String, bool, bool)>,
    warnings: Vec<String>,
    details: Vec<String>,
}
impl RenamePlan {
    pub fn batch_moves(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.batch
            .iter()
            .map(|(from, to)| (from.as_str(), to.as_str()))
    }
    pub fn moves(&self) -> Vec<(String, String)> {
        if self.batch.is_empty() {
            vec![(self.from.clone(), self.to.clone())]
        } else {
            self.batch
                .iter()
                .map(|(a, b)| (a.clone(), b.clone()))
                .collect()
        }
    }
    // Batch roots never overlap. A directory key includes the trailing slash.
    fn batch_root(&self, path: &str) -> Option<(&str, &str)> {
        let pair = self.batch.get_key_value(path).or_else(|| {
            path.match_indices('/')
                .find_map(|(i, _)| self.batch.get_key_value(&path[..=i]))
        })?;
        Some((pair.0.as_str(), pair.1.as_str()))
    }
    pub(super) fn remap(&self, path: &str) -> Option<String> {
        if self.batch.is_empty() {
            relocated(path, &self.from, &self.to)
        } else {
            self.batch_root(path)
                .and_then(|(from, to)| relocated(path, from, to))
        }
    }
    pub fn from(&self) -> &str {
        &self.from
    }
    pub fn to(&self) -> &str {
        &self.to
    }
    pub fn count(&self) -> usize {
        self.edits.iter().map(|e| e.count).sum()
    }
    pub fn files(&self) -> impl ExactSizeIterator<Item = (&str, usize)> {
        self.edits.iter().map(|e| (e.path.as_str(), e.count))
    }
    /// Both names are needed for inactive panes that can skip several moves.
    pub fn rewritten_paths(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for edit in &self.edits {
            paths.insert(edit.path.clone());
            if let Some(after) = self.remap(&edit.path) {
                paths.insert(after);
            }
        }
        paths
    }
    /// Exact link-rewrite revisions at the original path, including BOM and line endings.
    pub fn link_change(&self, index: usize) -> Option<(&str, &str, &str)> {
        let edit = self.edits.get(index)?;
        Some((&edit.path, &edit.before, &edit.after))
    }
    pub fn details(&self) -> &[String] {
        &self.details
    }
    pub fn document_links(&self) -> &[DocumentLink] {
        &self.dependencies
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    fn target(&self) -> &str {
        self.edits
            .iter()
            .find(|e| e.path == self.from)
            .map_or(&self.raw, |e| &e.after)
    }
}

pub(super) fn relative(from: &str, to: &str) -> String {
    let mut parent = from.split('/').collect::<Vec<_>>();
    parent.pop();
    let parts = to.split('/').collect::<Vec<_>>();
    let common = parent
        .iter()
        .zip(&parts)
        .take_while(|(a, b)| a == b)
        .count();
    format!(
        "{}{}",
        "../".repeat(parent.len() - common),
        parts[common..].join("/")
    )
}
pub(super) fn address(from: &str, to: &str, old: &str, wiki: bool) -> String {
    let mut next = if wiki && !old.starts_with('.') {
        to.to_owned()
    } else {
        relative(from, to)
    };
    if old.starts_with("./") && !next.starts_with("../") {
        next.insert_str(0, "./")
    }
    if to.ends_with(".md") && !old.to_ascii_lowercase().ends_with(".md") {
        next.truncate(next.len() - 3)
    }
    if !wiki || old.contains("%20") {
        next = next
            .replace('%', "%25")
            .replace(' ', "%20")
            .replace('(', "%28")
            .replace(')', "%29");
    }
    next
}
enum LinkMode<'a> {
    Move,
    Recovery,
    Incoming(&'a Vault),
}

impl Vault {
    pub fn plan_note_rename(&self, from: &str, to: &str, rev: &str) -> Result<RenamePlan> {
        let plan = self.plan_rename(from, to)?;
        if !self.paths.contains(from) || plan.rev != rev {
            return Err("Содержимое изменилось. Повторите переименование".into());
        }
        Ok(plan)
    }
    pub fn plan_rename(&self, from: &str, to: &str) -> Result<RenamePlan> {
        if !self.paths.contains(from) {
            return self.plan_tree(from, to);
        }
        let source = self.read(from)?;
        let dest = self.destination(to)?;
        let current = self.checked(from)?;
        if from == to
            || tree::destination_taken(&current, &dest)?
            || to.contains(['#', '[', ']', '^', '%'])
        {
            return Err("Имя занято или содержит специальные символы".into());
        }
        let mut next = self.clone();
        next.paths.remove(from);
        next.index_folders(to);
        next.paths.insert(to.into());
        let plan = RenamePlan {
            batch: Default::default(),
            // The copy-and-remove path for notes cannot distinguish two aliases
            // of the same file. Move it in place using the tree journal.
            tree: tree::case_change(&current, &dest)
                .then(|| self.snapshot_tree(from))
                .transpose()?,
            from: from.into(),
            to: to.into(),
            rev: source.rev.clone(),
            raw: source.encoded(&source.text)?,
            edits: vec![],
            dependencies: Default::default(),
            matches: vec![],
            warnings: vec![],
            details: vec![],
        };
        self.link_plan(next, plan)
    }
    fn link_plan(&self, next: Self, mut plan: RenamePlan) -> Result<RenamePlan> {
        let names = (Names::new(self, Some(&plan)), Names::projected(self, &next));
        for path in &self.paths {
            let n = self.read(path).map_err(|e| format!("{path} · {e}"))?;
            let (after, count) =
                self.rewrite_selected_links(&next, &n, &mut plan, &names, LinkMode::Move, |_| true);
            if count != 0 {
                plan.edits.push(Change {
                    path: path.clone(),
                    rev: n.rev.clone(),
                    before: n.encoded(&n.text)?,
                    after: n.encoded(&after)?,
                    count,
                    published: None,
                });
            }
        }
        self.review_document_links(&next, &mut plan, &names)?;
        plan.collect_matches(self, &next, &names);
        Ok(plan)
    }

    // Use a single shared mapping throughout a projection, without cloning
    // every path for each note. Only observations leave the scratch plan.
    pub(super) fn project_move_links<'a>(
        &'a self,
        next: &'a Self,
        moves: std::collections::BTreeMap<String, String>,
    ) -> impl FnMut(&Note, Option<&Vault>) -> (String, Vec<String>, Vec<String>) + 'a {
        let mut scratch = RenamePlan {
            from: String::new(),
            to: String::new(),
            rev: String::new(),
            raw: String::new(),
            batch: moves,
            tree: None,
            edits: vec![],
            dependencies: vec![],
            matches: vec![],
            warnings: vec![],
            details: vec![],
        };
        let names = (
            Names::new(self, Some(&scratch)),
            Names::projected(self, next),
        );
        move |note, sender| {
            let mode = sender.map_or(LinkMode::Move, LinkMode::Incoming);
            let (text, _) =
                self.rewrite_selected_links(next, note, &mut scratch, &names, mode, |_| true);
            (
                text,
                std::mem::take(&mut scratch.details),
                std::mem::take(&mut scratch.warnings),
            )
        }
    }

    fn rewrite_selected_links(
        &self,
        next: &Self,
        n: &Note,
        plan: &mut RenamePlan,
        names: &(Names<'_>, Names<'_>),
        mode: LinkMode<'_>,
        mut include_line: impl FnMut(std::ops::Range<usize>) -> bool,
    ) -> (String, usize) {
        let recovering = matches!(mode, LinkMode::Recovery);
        let remapped = plan.remap(&n.path);
        let moved = remapped.is_some();
        let new_parent = remapped.as_deref().unwrap_or(&n.path);
        let visible = references::mask_code(&n.text);
        let defined = crate::defined_links::Defined::parse(&n.text);
        if defined.addresses.len() != defined.definitions.len() {
            plan.warnings.push(format!(
                "{} · проверьте определения Markdown со сложными адресами",
                n.path
            ));
        }
        let mut links = defined
            .merge(&n.text, &visible, true)
            .into_iter()
            .peekable();
        let mut offset = 0;
        let mut output = String::new();
        let mut yaml = n.text.starts_with("---\n");
        let mut count = 0;
        for (row, (line, mask)) in n
            .text
            .split_inclusive('\n')
            .zip(visible.split_inclusive('\n'))
            .enumerate()
        {
            let line_start = offset;
            offset += line.len();
            while links.next_if(|(r, ..)| r.start < line_start).is_some() {}
            let mut cursor = 0;
            if yaml {
                if row > 0 && matches!(line.trim_end(), "---" | "...") {
                    yaml = false
                }
            } else if include_line(line_start..offset)
                && !mask.trim().is_empty()
                && !line.starts_with("    ")
                && !line.starts_with('\t')
            {
                while let Some((range, pos, raw)) = links.next_if(|(r, ..)| r.start < offset) {
                    if range.end > offset || pos < line_start + cursor || pos + raw.len() > offset {
                        continue;
                    }
                    let start = pos - line_start;
                    let wiki = n.text[range].starts_with("[[");
                    let old = references::path_part(raw);
                    if old.is_empty() || old.contains(':') {
                        continue;
                    }
                    let note = names.0.note(self, &n.path, old);
                    let attachment = names.0.attachment(self, &n.path, old);
                    if let Some(Err((witness, affected))) = &attachment {
                        let after = names.1.attachment(next, new_parent, old);
                        // Never pick a winner when the original embed was
                        // ambiguous, even if the move leaves exactly one file.
                        if *affected
                            || moved
                            || !matches!(after, Some(Err((same, false))) if same == *witness)
                            || note.as_ref().is_some_and(|p| plan.remap(p).is_some())
                        {
                            names.0.review(witness);
                            if let Some(Err((other, _))) = after {
                                names.1.review(other);
                            }
                            plan.warnings.push(format!(
                                "{}:{} · неоднозначное вложение · {old} · {witness}",
                                n.path,
                                row + 1
                            ));
                        }
                        continue;
                    }
                    // A projected sync batch may move an attachment while
                    // the Markdown note containing its embed stays in place.
                    let moving_asset = attachment
                        .as_ref()
                        .and_then(|a| a.as_ref().ok())
                        .is_some_and(|path| plan.remap(path).is_some());
                    let (resolved, is_attachment) = match (note, attachment) {
                        (Some(path), None) => (path, false),
                        (None, Some(Ok(path))) => (path, true),
                        (note, Some(Ok(asset)))
                            if moved
                                || moving_asset
                                || plan.tree.is_some()
                                || note.as_ref() == Some(&plan.from)
                                || note.as_ref().is_some_and(|p| plan.batch.contains_key(p)) =>
                        {
                            names.0.review(&asset);
                            if let Some(path) = &note {
                                names.0.review(path);
                            }
                            plan.warnings.push(format!(
                                "{}:{} · неоднозначно · {old} · {asset}",
                                n.path,
                                row + 1
                            ));
                            continue;
                        }
                        (None, None) if !recovering && !old.starts_with('/') => {
                            // A dangling link may start opening a different document
                            // merely because a file or its referring folder moved.
                            let note = names.1.note(next, new_parent, old);
                            let asset = names.1.attachment(next, new_parent, old);
                            // An incoming note may already use the moved name. Only
                            // suppress a new-target warning for a unique matching
                            // destination confirmed in the sender's own tree.
                            if let LinkMode::Incoming(sender) = mode
                                && let Some(target) = &note
                                && asset.is_none()
                                && names.1.conflict(target).is_none()
                                && sender.resolve(&n.path, old).as_ref() == Some(target)
                                && sender.attachment_target(&n.path, old).is_none()
                            {
                                continue;
                            }
                            if let Some(path) = &note
                                && !references::qualified(old, path)
                                && names.1.conflict(path).is_some()
                            {
                                names.1.review(path);
                            }
                            if let Some(Err((path, _))) = &asset {
                                names.1.review(path);
                            }
                            if let Some(path) = note.as_deref().or_else(|| {
                                asset.as_ref().map(|r| match r {
                                    Ok(path) => path.as_str(),
                                    Err((path, _)) => *path,
                                })
                            }) {
                                plan.warnings.push(format!(
                                    "{}:{} · у ссылки без цели появится совпадение · {old} → {path}",
                                    n.path, row + 1
                                ));
                            }
                            continue;
                        }
                        _ => {
                            if recovering && !old.starts_with('/') {
                                plan.warnings.push(format!(
                                    "{}:{} · исходная цель не найдена · {old}",
                                    n.path,
                                    row + 1
                                ));
                            }
                            continue;
                        }
                    };
                    let mapped = plan.remap(&resolved);
                    let target = mapped.as_ref().unwrap_or(&resolved);
                    let rebase = (moved || mapped.is_some())
                        && !wiki
                        && relative(&n.path, &resolved) != relative(new_parent, target);
                    let conflict = (!is_attachment && !references::qualified(old, &resolved))
                        .then(|| names.0.conflict(&resolved))
                        .flatten();
                    let duplicate_after = names.1.conflict(target).is_some();
                    let retains_target = |link: &str| {
                        // A short name that becomes ambiguous must be qualified
                        // even if the resolver would still choose the same file.
                        if duplicate_after && !references::qualified(link, target) {
                            return false;
                        }
                        let md = names.1.note(next, new_parent, link);
                        let asset = names.1.attachment(next, new_parent, link);
                        if is_attachment {
                            md.is_none()
                                && asset.as_ref().and_then(|a| a.as_ref().ok()) == Some(target)
                        } else {
                            asset.is_none() && md.as_ref() == Some(target)
                        }
                    };
                    if let Some((other, affected)) = conflict {
                        if affected
                            || names.1.conflict(&resolved).is_some_and(|(_, added)| added)
                            || moved
                            || rebase
                            || names.1.note(next, new_parent, old).as_ref() != Some(target)
                            || names.1.attachment(next, new_parent, old).is_some()
                        {
                            names.0.review(&resolved);
                            plan.warnings.push(format!(
                                "{}:{} · неоднозначно · {old} · {resolved} / {other}",
                                n.path,
                                row + 1
                            ));
                        }
                        continue;
                    }
                    // A case-only move still updates the spelling in the file
                    // so the link remains portable to case-sensitive systems.
                    let respell =
                        mapped.is_some() && resolved.to_lowercase() == target.to_lowercase();
                    if !rebase && !respell && retains_target(old) {
                        continue;
                    }
                    if let Some(Err((witness, _))) = names.1.attachment(next, new_parent, old) {
                        names.1.review(witness);
                    }
                    if duplicate_after && !references::qualified(old, &resolved) {
                        names.1.review(target);
                    }
                    let mut replacement = address(new_parent, target, old, wiki);
                    if !retains_target(&replacement) {
                        replacement = address(new_parent, target, &format!("./{old}"), wiki);
                    }
                    if !retains_target(&replacement) {
                        plan.warnings
                            .push(format!("{}:{} · проверить · {old}", n.path, row + 1));
                        continue;
                    }
                    if replacement == old {
                        continue;
                    }
                    if recovering
                        && (replacement.contains(['[', ']', '|', '<', '>', '\\', '#'])
                            || replacement.contains("%%")
                            || replacement.contains(char::is_control))
                    {
                        plan.warnings.push(format!(
                            "{}:{} · специальные символы в новом адресе · {old}",
                            n.path,
                            row + 1
                        ));
                        continue;
                    }
                    plan.details.push(format!(
                        "{}:{}   {} → {}",
                        n.path,
                        row + 1,
                        old,
                        replacement
                    ));
                    output.push_str(&line[cursor..start]);
                    output.push_str(&replacement);
                    cursor = start + old.len();
                    count += 1;
                }
            }
            output.push_str(&line[cursor..]);
        }
        (output, count)
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
enum Phase {
    Prepared,
    Created,
    Complete,
    Reverting,
    Undone,
}
#[derive(Serialize, Deserialize)]
struct Journal {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    prior_paths: history_paths::Hints,
    plan: RenamePlan,
    phase: Phase,
    skipped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy_key: Option<[u64; 3]>,
}

impl Journal {
    // Prepared is durable before the first transfer. A tree may have moved
    // partially, but neither path has started rewriting Markdown links.
    fn discard_unstarted_links(&mut self) {
        if self.phase == Phase::Prepared {
            self.plan.edits.clear();
            self.plan.details.clear();
        }
    }

    fn reverse_moves(&self) -> Vec<(String, String)> {
        if self.phase == Phase::Prepared && self.plan.tree.is_none() {
            return Vec::new();
        }
        self.plan
            .moves()
            .into_iter()
            .map(|(from, to)| (to, from))
            .collect()
    }
}

impl Vault {
    pub(super) fn rename_dir(&self) -> Result<PathBuf> {
        self.state_dir("rename", &self.root)
    }
    pub(super) fn write_state(&self, file: &str, data: &[u8]) -> Result<()> {
        let dir = self.rename_dir()?;
        fs::create_dir_all(&dir).map_err(err)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(err)?;
        write_bytes(&mut tmp, data)?;
        sync_file(tmp.as_file())?;
        if fs::read(tmp.path()).map_err(err)? != data {
            return Err("Ошибка записи журнала".into());
        }
        tmp.persist(dir.join(file)).map_err(err)?;
        Ok(())
    }
    pub fn auto_links(&self) -> Result<bool> {
        let path = self.rename_dir()?.join("links");
        if !path.try_exists().map_err(err)? {
            return Ok(false);
        }
        if !path.symlink_metadata().map_err(err)?.is_file() {
            return Err("Недоступная настройка".into());
        }
        Ok(fs::read(path).map_err(err)? == b"always")
    }
    pub fn set_auto_links(&self, auto: bool) -> Result<()> {
        self.write_state("links", if auto { b"always" } else { b"ask" })
    }
    pub fn ask_about_links(&self) -> Result<()> {
        self.write_state("links", b"ask")
    }
    fn journal(&self, j: &Journal) -> Result<()> {
        let data = serde_json::to_string(j).map_err(err)?;
        let digest = self.revision("rename", data.as_bytes());
        self.write_state(
            "last.json",
            &serde_json::to_vec(&(digest, data)).map_err(err)?,
        )
    }
    fn last_rename(&self) -> Result<Option<Journal>> {
        Ok(self.rename_snapshot()?.map(|(_, j)| j))
    }
    fn rename_snapshot(&self) -> Result<Option<(String, Journal)>> {
        let file = self.rename_dir()?.join("last.json");
        if !file.try_exists().map_err(err)? {
            return Ok(None);
        }
        if !file.symlink_metadata().map_err(err)?.is_file() {
            return Err("Недоступный журнал".into());
        }
        let (digest, data): (String, String) =
            serde_json::from_slice(&fs::read(file).map_err(err)?).map_err(err)?;
        if self.revision("rename", data.as_bytes()) != digest {
            return Err("Повреждён журнал переименования".into());
        }
        let mut journal: Journal = serde_json::from_str(&data).map_err(err)?;
        let revision = self.recover_link_progress(&mut journal, digest)?;
        Ok(Some((revision, journal)))
    }

    pub(crate) fn move_head(&self) -> Result<Option<(String, bool)>> {
        match self.rename_snapshot()? {
            None => Ok(None),
            Some((revision, j)) if matches!(j.phase, Phase::Complete | Phase::Undone) => {
                Ok(Some((revision, j.phase == Phase::Complete)))
            }
            _ => Err("Сначала отмените прерванное перемещение".into()),
        }
    }

    pub fn rename_undo_plan(&self) -> Result<UndoPlan> {
        let (revision, j) = self.rename_snapshot()?.ok_or("Нет переименований")?;
        self.rename_restore(revision, j)
    }

    pub fn interrupted_rename(&self) -> Result<Option<UndoPlan>> {
        self.rename_snapshot()?
            .filter(|(_, j)| !matches!(j.phase, Phase::Complete | Phase::Undone))
            .map(|(revision, j)| self.rename_restore(revision, j))
            .transpose()
    }

    fn reverse_snapshot(
        &self,
        revision: String,
        j: &Journal,
    ) -> Result<(String, Vec<(String, String)>)> {
        if j.phase != Phase::Prepared || j.plan.tree.is_none() {
            return Ok((revision, j.reverse_moves()));
        }
        let moves = self.prepared_moves(j)?;
        // The on-disk journal may not change between two transfers. Bind the
        // review to the actual subset before giving it to the UI or CLI.
        let data = serde_json::to_vec(&(revision, &moves)).map_err(err)?;
        Ok((self.revision("prepared-moves", &data), moves))
    }

    fn rename_restore(&self, revision: String, mut j: Journal) -> Result<UndoPlan> {
        let state = match j.phase {
            Phase::Complete => UndoState::Complete,
            Phase::Undone => UndoState::Undone,
            _ => UndoState::Interrupted,
        };
        let (revision, moves) = self.reverse_snapshot(revision, &j)?;
        j.discard_unstarted_links();
        let mut p = j.plan;
        if moves.is_empty() {
            p.warnings.push("Перенос не подтверждён. Отмена закроет запись журнала без изменения файлов и ссылок.".into());
        } else if j.phase == Phase::Prepared {
            p.warnings.push(
                "Показаны только перенесённые объекты. Обновление ссылок ещё не началось.".into(),
            );
        }
        let files = std::mem::take(&mut p.edits)
            .into_iter()
            .map(|e| UndoFile {
                path: p.remap(&e.path).unwrap_or(e.path),
                published: Some(e.after),
                original: Some(e.before),
            })
            .collect();
        Ok(UndoPlan {
            revision,
            state,
            source: p.from,
            destination: p.to,
            skipped_links: j.skipped,
            moves,
            files,
            warnings: p.warnings,
            details: p.details,
        })
    }

    pub fn rename_report(&self) -> Result<Vec<String>> {
        let j = self.last_rename()?.ok_or("Нет переименований")?;
        let label = match j.phase {
            Phase::Prepared | Phase::Created | Phase::Reverting => "Операция прервана",
            Phase::Complete if j.skipped => "Переименовано без обновления ссылок",
            Phase::Complete => "Переименовано",
            Phase::Undone => "Отменено",
        };
        let p = j.plan;
        let mut lines: Vec<_> = p
            .moves()
            .into_iter()
            .map(|(from, to)| format!("{label} · {from} → {to}"))
            .collect();
        if j.skipped && !p.details.is_empty() {
            lines.push("Ссылки оставлены без изменений. Предлагались замены".into())
        }
        lines.extend(p.details);
        lines.extend(p.warnings);
        Ok(lines)
    }
    pub fn pending_rename(&self) -> Result<bool> {
        Ok(self.last_rename()?.is_some_and(|j| {
            matches!(j.phase, Phase::Created | Phase::Reverting | Phase::Prepared)
        }))
    }
    pub fn apply_rename(&mut self, plan: RenamePlan, policy: LinkPolicy) -> Result<()> {
        match self.apply_rename_report(plan, policy)? {
            Some(warning) => Err(warning),
            None => Ok(()),
        }
    }

    /// The transaction must finish before changing the preference. A warning
    /// here means the move succeeded but persisting the preference failed.
    pub fn apply_rename_report(
        &mut self,
        plan: RenamePlan,
        policy: LinkPolicy,
    ) -> Result<Option<String>> {
        self.apply_reviewed_rename(plan, policy)
            .map_err(RenameFailure::into_message)
    }

    pub fn apply_reviewed_rename(
        &mut self,
        plan: RenamePlan,
        policy: LinkPolicy,
    ) -> std::result::Result<Option<String>, RenameFailure> {
        self.apply_guarded_rename(plan, policy, |_, _| Ok(()))
    }

    pub(crate) fn apply_guarded_rename(
        &mut self,
        plan: RenamePlan,
        policy: LinkPolicy,
        guard: impl FnOnce(&Vault, &RenamePlan) -> Result<()>,
    ) -> std::result::Result<Option<String>, RenameFailure> {
        let _lock = self
            .rename_dir()
            .and_then(|dir| Self::writer(&dir))
            .map_err(RenameFailure::Rejected)?;
        guard(self, &plan).map_err(RenameFailure::Rejected)?;
        let mut journal_started = false;
        self.apply_rename_locked(plan, policy, &mut journal_started)
            .map_err(|message| {
                if journal_started {
                    RenameFailure::Transaction(message)
                } else {
                    RenameFailure::Rejected(message)
                }
            })?;
        if policy == LinkPolicy::Always
            && let Err(e) = self.set_auto_links(true)
        {
            return Ok(Some(format!(
                "Перемещение выполнено. Настройка не сохранена · {e}"
            )));
        }
        Ok(None)
    }

    fn apply_rename_locked(
        &mut self,
        mut plan: RenamePlan,
        policy: LinkPolicy,
        journal_started: &mut bool,
    ) -> Result<()> {
        if self.pending_composition()? {
            return Err("Сначала отмените прерванную компоновку".into());
        }
        let prior_paths = self.previous_paths()?;
        // Empty directories are visible in the tree but cannot change link resolution.
        // plan_rename validates the destination directory again below.
        if self
            .rescan(&[])?
            .is_some_and(|next| !self.same_files(&next))
            || self.rebuild_plan(&plan)? != plan
        {
            return Err("План устарел. Проверьте изменения файлов и составьте новый план".into());
        }
        // Read-only references are compared above, but never needed to undo writes.
        plan.dependencies = Vec::new();
        plan.matches = Vec::new();
        if policy == LinkPolicy::Skip {
            plan.edits.clear()
        }
        if plan.tree.is_some() {
            return self.apply_tree(plan, policy, prior_paths, journal_started);
        }
        let mut claims = Claims::new();
        self.claim_rename(&plan, true, false, &mut claims)?;
        if self.changed(&plan.from, &plan.rev)
            || plan.edits.iter().any(|e| self.changed(&e.path, &e.rev))
        {
            return Err("План устарел. Проверьте изменения файлов и составьте новый план".into());
        }
        let source = self.checked(&plan.from)?;
        access::preflight(&source, &self.destination(&plan.to)?)?;
        for edit in plan.edits.iter().filter(|e| e.path != plan.from) {
            let path = self.checked(&edit.path)?;
            access::preflight(&path, &path).map_err(|e| format!("{e} · {}", edit.path))?;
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
        match self.create_guarded(&j.plan.to, j.plan.target(), Some(&source), |path| {
            let lock = NoteLock::acquire(path)?;
            Ok((lock.key()?, lock))
        }) {
            Ok((key, lock)) => {
                j.copy_key = Some(key);
                claims.insert(j.plan.to.clone(), lock);
            }
            Err(e) => {
                j.phase = Phase::Undone;
                self.journal(&j)?;
                return Err(e);
            }
        }
        #[cfg(test)]
        trash::interrupt("rename-created");
        j.phase = Phase::Created;
        let result = self.finish_rename(&mut j, &mut claims);
        if let Err(e) = result {
            return match self.rollback(&mut j, &mut claims) {
                Ok(_) => Err(format!("{e} · изменения отменены")),
                Err(reason) => Err(format!(
                    "{e} · проверьте журнал, откат остановлен · {reason}"
                )),
            };
        }
        Ok(())
    }
    fn claim_rename(
        &self,
        p: &RenamePlan,
        present: bool,
        created: bool,
        claims: &mut Claims,
    ) -> Result<()> {
        let mut paths: BTreeSet<_> = p
            .edits
            .iter()
            .filter(|e| e.path != p.from)
            .map(|e| &e.path)
            .collect();
        if present {
            paths.insert(&p.from);
        }
        if created {
            paths.insert(&p.to);
        }
        self.claim_notes(paths, claims)
    }
    // A link written early in a large operation can change before the last
    // save finishes. Verify the exact bytes (including BOM and line endings)
    // and keep Windows handles until the journal records the result.
    fn pin_rename_links(
        &self,
        plan: &RenamePlan,
        claims: &Claims,
        forward: bool,
    ) -> Result<Vec<fs::File>> {
        #[cfg(windows)]
        let mut pinned = Vec::with_capacity(plan.edits.len());
        #[cfg(not(windows))]
        let pinned = Vec::new();
        for edit in &plan.edits {
            // Single-file rename protects the recreated note separately.
            if plan.tree.is_none() && edit.path == plan.from {
                continue;
            }
            let relocated = forward.then(|| plan.remap(&edit.path)).flatten();
            let path = relocated.as_deref().unwrap_or(&edit.path);
            let expected = if forward { &edit.after } else { &edit.before };
            let file =
                access::pinned_copy(&self.checked(path)?).map_err(|e| format!("{e} · {path}"))?;
            claims
                .get(&edit.path)
                .ok_or("Нет блокировки заметки")?
                .verify_file(&file)
                .map_err(|e| format!("{e} · {path}"))?;
            if !access::matches_bytes(&file, expected.as_bytes())? {
                return Err(format!("Ссылка изменена извне · {path}"));
            }
            #[cfg(windows)]
            pinned.push(file);
        }
        Ok(pinned)
    }

    fn finish_rename(&mut self, j: &mut Journal, claims: &mut Claims) -> Result<()> {
        self.publish_rename_links(j, claims)?;
        let p = &j.plan;
        #[cfg(test)]
        trash::interrupt("rename-links");
        let _links = self.pin_rename_links(p, claims, true)?;
        let _source = Self::writer(&self.history_dir(&p.from)?)?;
        let _target = Self::writer(&self.history_dir(&p.to)?)?;
        let destination = access::pinned_copy(&self.checked(&p.to)?)?;
        claims
            .get(&p.to)
            .ok_or("Нет блокировки назначения")?
            .verify_file(&destination)?;
        if !access::matches_bytes(&destination, p.target().as_bytes())? {
            return Err("Новый файл изменился".into());
        }
        self.detach_locked(&p.from, &p.rev, take_claim(claims, &p.from)?)?;
        #[cfg(test)]
        trash::interrupt("rename-moved");
        j.phase = Phase::Complete;
        self.journal(j)
    }
    pub fn undo_rename(&mut self) -> Result<(String, String)> {
        self.undo_moves()?
            .into_iter()
            .next()
            .ok_or_else(|| "Подготовка отменена без перемещения файлов".into())
    }
    pub fn undo_moves(&mut self) -> Result<Vec<(String, String)>> {
        self.undo_moves_checked(None)
    }
    pub fn undo_moves_checked(&mut self, expected: Option<&str>) -> Result<Vec<(String, String)>> {
        self.undo_moves_with_changes(expected)
            .map(|(moves, _)| moves)
    }
    pub fn undo_moves_with_changes(&mut self, expected: Option<&str>) -> Result<UndoChanges> {
        self.undo_moves_guarded(expected, |_| Ok(()))
    }

    /// Check editor ownership against the same locked journal that rollback
    /// consumes. An interrupted move may already have the original path open.
    pub fn undo_moves_guarded(
        &mut self,
        expected: Option<&str>,
        guard: impl FnOnce(&[(String, String)]) -> Result<()>,
    ) -> Result<UndoChanges> {
        self.undo_moves_reviewed(expected, |_, moves| guard(moves))
    }

    pub(crate) fn undo_moves_reviewed(
        &mut self,
        expected: Option<&str>,
        guard: impl FnOnce(&Vault, &[(String, String)]) -> Result<()>,
    ) -> Result<UndoChanges> {
        let _lock = Self::writer(&self.rename_dir()?)?;
        if self.pending_composition()? {
            return Err("Сначала отмените прерванную компоновку".into());
        }
        let (revision, mut j) = self.rename_snapshot()?.ok_or("Нет переименований")?;
        let (revision, moves) = self.reverse_snapshot(revision, &j)?;
        if expected.is_some_and(|r| r != revision) {
            return Err("Журнал переименования изменился. Откройте его заново".into());
        }
        if j.phase == Phase::Undone {
            return Err("Переименование уже отменено".into());
        }
        j.discard_unstarted_links();
        guard(self, &moves)?;
        let changes = j.plan.rewritten_paths();
        if j.plan.tree.is_some() {
            self.rollback_tree(&mut j, &moves)?;
        } else {
            self.rollback(&mut j, &mut Claims::new())?;
        }
        Ok((moves, changes))
    }
    fn rollback(&mut self, j: &mut Journal, claims: &mut Claims) -> Result<(String, String)> {
        let p = &j.plan;
        debug_assert!(p.tree.is_none());
        let old = self.destination(&p.from)?;
        let new = self.destination(&p.to)?;
        let present = old.try_exists().map_err(err)?;
        let created = new.try_exists().map_err(err)?;
        if j.phase == Phase::Prepared {
            // No confirmed copy, so there is no ownership of the destination
            // or of any planned link replacement. Never infer it from bytes.
            if !present {
                return Err("Исходный файл отсутствует".into());
            }
            let original = access::pinned_copy(&self.checked(&p.from)?)?;
            if !access::matches_bytes(&original, p.raw.as_bytes())? {
                return Err(format!("Исходная заметка изменилась · {}", p.from));
            }
            j.phase = Phase::Undone;
            self.journal(j)?;
            if created {
                return Err(
                    "Операция отменена. Создание копии не подтверждено, оба файла сохранены".into(),
                );
            }
            return Ok((p.from.clone(), p.from.clone()));
        }
        self.claim_rename(p, present, created, claims)?;
        let complete = j.phase == Phase::Complete;
        if present && (complete || self.changed(&p.from, &p.rev)) {
            return Err(format!("Исходное имя занято · {}", p.from));
        }
        if created
            && let Some(key) = j.copy_key
            && claims
                .get(&p.to)
                .ok_or("Нет блокировки назначения")?
                .key()?
                != key
        {
            return Err(format!("Копия заменена другим процессом · {}", p.to));
        }
        let target_rev = self.revision(&p.to, p.target().as_bytes());
        if (created && self.changed(&p.to, &target_rev)) || (complete && !created) {
            return Err(format!("Новая версия изменена · {}", p.to));
        }
        let mut restore = vec![];
        for e in p.edits.iter().filter(|e| e.path != p.from) {
            let rev = self.revision(&e.path, e.after.as_bytes());
            if !self.changed(&e.path, &rev) {
                e.verify_publication(claims)?;
                restore.push((e, rev))
            } else if complete || self.changed(&e.path, &e.rev) {
                return Err(format!("Ссылка изменена извне · {}", e.path));
            }
        }
        j.phase = Phase::Reverting;
        self.journal(j)?;
        if !present {
            let source = created.then(|| self.checked(&p.to)).transpose()?;
            let lock =
                self.create_guarded(&p.from, &p.raw, source.as_deref(), NoteLock::acquire)?;
            claims.insert(p.from.clone(), lock);
        }
        for (e, rev) in restore {
            self.save_claimed(
                &e.path,
                &rev,
                &normalized(&e.before),
                claims.get_mut(&e.path).ok_or("Нет блокировки заметки")?,
            )?;
        }
        let _links = self.pin_rename_links(p, claims, false)?;
        if created {
            let _guard = Self::writer(&self.history_dir(&p.to)?)?;
            let restored = access::pinned_copy(&self.checked(&p.from)?)?;
            claims
                .get(&p.from)
                .ok_or("Нет блокировки исходной заметки")?
                .verify_file(&restored)?;
            if self.revision(&p.from, p.raw.as_bytes()) != p.rev
                || !access::matches_bytes(&restored, p.raw.as_bytes())?
            {
                return Err("Исходный путь изменился".into());
            }
            self.detach_locked(&p.to, &target_rev, take_claim(claims, &p.to)?)?;
        }
        j.phase = Phase::Undone;
        self.journal(j)?;
        Ok((p.to.clone(), p.from.clone()))
    }
}
fn normalized(raw: &str) -> String {
    raw.strip_prefix('\u{feff}')
        .unwrap_or(raw)
        .replace("\r\n", "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save_prepared(v: &Vault, plan: RenamePlan) {
        v.journal(&Journal {
            prior_paths: Default::default(),
            plan,
            phase: Phase::Prepared,
            link_run: None,
            copy_key: None,
            skipped: false,
        })
        .unwrap();
    }

    #[test]
    fn prepared_note_never_reverts_a_matching_external_link() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::write(root.join("Old.md"), "body").unwrap();
        fs::write(root.join("Index.md"), "[[Old]]").unwrap();
        let mut v = Vault::open(root).unwrap();
        let plan = v.plan_rename("Old.md", "New.md").unwrap();
        let after = plan.link_change(0).unwrap().2.to_owned();
        save_prepared(&v, plan);
        // An external writer happened to choose the proposed replacement.
        fs::write(root.join("Index.md"), &after).unwrap();
        let preview = v.rename_undo_plan().unwrap();
        assert!(preview.moves.is_empty() && preview.files.is_empty());
        let (moves, changes) = v.undo_moves_with_changes(Some(&preview.revision)).unwrap();
        assert!(moves.is_empty() && changes.is_empty());
        assert_eq!(fs::read_to_string(root.join("Index.md")).unwrap(), after);
        assert!(root.join("Old.md").exists());
        assert!(!root.join("New.md").exists());
        assert!(!v.pending_rename().unwrap());
    }

    #[test]
    fn prepared_batch_tracks_actual_roots_and_preserves_unrelated_destinations() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir(root.join("New")).unwrap();
        for name in ["A.md", "B.md"] {
            fs::write(root.join(name), name).unwrap();
        }
        fs::write(root.join("Index.md"), "[A](A.md) [B](B.md)").unwrap();
        let mut v = Vault::open(root).unwrap();
        v.restricted_inputs = true;
        let files = ["A.md", "B.md"].into_iter().map(String::from).collect();
        let plan = v.plan_move_files(&files, "New/").unwrap();
        save_prepared(&v, plan);
        let empty = v.rename_undo_plan().unwrap();
        assert!(empty.moves.is_empty());
        fs::rename(root.join("A.md"), root.join("New/A.md")).unwrap();
        fs::write(root.join("New/B.md"), "another writer").unwrap();
        fs::write(root.join("Index.md"), "external change").unwrap();
        assert!(v.undo_moves_checked(Some(&empty.revision)).is_err());
        assert!(root.join("New/A.md").exists());
        let preview = v.interrupted_rename().unwrap().unwrap();
        assert!(preview.files.is_empty());
        assert_eq!(
            preview.moves,
            vec![(String::from("New/A.md"), String::from("A.md"))]
        );
        assert_eq!(
            v.undo_moves_checked(Some(&preview.revision)).unwrap(),
            preview.moves
        );
        assert!(v.restricted_inputs);
        assert_eq!(fs::read_to_string(root.join("A.md")).unwrap(), "A.md");
        assert_eq!(
            fs::read_to_string(root.join("New/B.md")).unwrap(),
            "another writer"
        );
        assert_eq!(
            fs::read_to_string(root.join("Index.md")).unwrap(),
            "external change"
        );
    }

    #[test]
    fn interrupted_tree() {
        if let Some(dir) = std::env::var_os("CK_TREE_CHILD") {
            let mut v = Vault::open(Path::new(&dir)).unwrap();
            let p = v.plan_rename("A/", "B").unwrap();
            v.apply_rename(p, LinkPolicy::Once).unwrap();
            panic!("fault injection missed")
        }
        for phase in ["tree-moved", "tree-links"] {
            let d = tempfile::tempdir().unwrap();
            let r = d.path();
            fs::create_dir(r.join("A")).unwrap();
            fs::write(r.join("A/a.png"), [0, 1, 255]).unwrap();
            for name in ["index.md", "home.md"] {
                fs::write(r.join(name), "![[A/a.png]]").unwrap();
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "rename::tests::interrupted_tree"])
                .env("CK_TREE_CHILD", r)
                .env("CK_TEST_INTERRUPT", phase)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(53));
            let mut v = Vault::open(r).unwrap();
            assert!(v.pending_rename().unwrap());
            v.undo_rename().unwrap();
            assert!(!v.pending_rename().unwrap());
            assert_eq!(fs::read(r.join("A/a.png")).unwrap(), [0, 1, 255]);
            for name in ["index.md", "home.md"] {
                assert_eq!(v.read(name).unwrap().text, "![[A/a.png]]")
            }
        }
    }
    #[test]
    fn interrupted_batch() {
        if let Some(dir) = std::env::var_os("CK_BATCH_CHILD") {
            let mut v = Vault::open(Path::new(&dir)).unwrap();
            let files = ["A.md", "B.md", "C.png"]
                .into_iter()
                .map(String::from)
                .collect();
            let p = v.plan_move_files(&files, "New/").unwrap();
            v.apply_rename(p, LinkPolicy::Once).unwrap();
            v.undo_moves().unwrap();
            panic!("fault injection missed")
        }
        for phase in ["tree-moved", "tree-links", "tree-restored"] {
            let d = tempfile::tempdir().unwrap();
            let r = d.path();
            fs::create_dir(r.join("New")).unwrap();
            let originals = [
                ("A.md", "[index](Index.md)"),
                ("B.md", "[index](Index.md)"),
                ("Index.md", "[A](A.md) [B](B.md) ![](C.png)"),
                ("C.png", "bytes"),
            ];
            for (file, text) in originals {
                fs::write(r.join(file), text).unwrap()
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "rename::tests::interrupted_batch"])
                .env("CK_BATCH_CHILD", r)
                .env("CK_TEST_INTERRUPT", phase)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(53));
            let mut v = Vault::open(r).unwrap();
            assert!(v.pending_rename().unwrap());
            assert_eq!(
                r.join("New").read_dir().unwrap().count(),
                match phase {
                    "tree-moved" => 1,
                    "tree-restored" => 2,
                    _ => 3,
                }
            );
            v.undo_moves().unwrap();
            assert!(!v.pending_rename().unwrap());
            assert_eq!(r.join("New").read_dir().unwrap().count(), 0);
            for (file, text) in originals {
                assert_eq!(fs::read_to_string(r.join(file)).unwrap(), text)
            }
        }
    }
    #[test]
    fn interrupted_case_change() {
        if let Some(dir) = std::env::var_os("CK_CASE_CHILD") {
            let mut v = Vault::open(Path::new(&dir)).unwrap();
            let p = v.plan_rename("Папка/", "папка").unwrap();
            v.apply_rename(p, LinkPolicy::Once).unwrap();
            v.undo_rename().unwrap();
            panic!("fault injection missed")
        }
        for phase in ["tree-moved", "tree-links", "tree-restored"] {
            let d = tempfile::tempdir().unwrap();
            let r = d.path();
            fs::create_dir(r.join("Папка")).unwrap();
            fs::write(r.join("Папка/Note.md"), "[[Папка/Note]]").unwrap();
            fs::write(r.join("Index.md"), "[[Папка/Note|название]]").unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "rename::tests::interrupted_case_change"])
                .env("CK_CASE_CHILD", r)
                .env("CK_TEST_INTERRUPT", phase)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(53));
            let mut v = Vault::open(r).unwrap();
            assert!(v.pending_rename().unwrap());
            assert_eq!(v.contains_note("Папка/Note.md"), phase == "tree-restored");
            v.undo_rename().unwrap();
            assert!(!v.pending_rename().unwrap());
            assert_eq!(v.read("Index.md").unwrap().text, "[[Папка/Note|название]]");
            assert_eq!(v.read("Папка/Note.md").unwrap().text, "[[Папка/Note]]");
            assert!(!v.contains_note("папка/Note.md"));
        }
    }
    #[test]
    fn interrupted_rename() {
        if let Some(dir) = std::env::var_os("CK_RENAME_CHILD") {
            let mut v = Vault::open(Path::new(&dir)).unwrap();
            let p = v.plan_rename("a.md", "b.md").unwrap();
            v.apply_rename(p, LinkPolicy::Once).unwrap();
            panic!("fault injection missed")
        }
        for phase in ["rename-created", "rename-links", "rename-moved"] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("a.md"), "body").unwrap();
            fs::write(dir.path().join("index.md"), "[[a]]").unwrap();
            let exit = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "rename::tests::interrupted_rename"])
                .env("CK_RENAME_CHILD", dir.path())
                .env("CK_TEST_INTERRUPT", phase)
                .status()
                .unwrap();
            assert_eq!(exit.code(), Some(53));
            let mut v = Vault::open(dir.path()).unwrap();
            assert!(v.pending_rename().unwrap());
            if phase == "rename-created" {
                assert!(v.undo_rename().is_err());
                assert!(!v.pending_rename().unwrap());
                assert_eq!(v.read("index.md").unwrap().text, "[[a]]");
                assert_eq!(v.read("a.md").unwrap().text, v.read("b.md").unwrap().text);
                continue;
            }
            assert_eq!(v.read("index.md").unwrap().text, "[[b]]");
            v.undo_rename().unwrap();
            assert!(!v.pending_rename().unwrap());
            assert_eq!(v.read("index.md").unwrap().text, "[[a]]");
            assert_eq!(v.read("a.md").unwrap().text, "body");
            assert!(!dir.path().join("b.md").exists())
        }
    }
}
