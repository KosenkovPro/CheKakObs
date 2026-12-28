use super::*;
use serde::Deserialize;
mod tree;
mod recovery_links;
mod history_paths;
pub use recovery_links::RecoveryLinks;
pub fn relocated(path: &str, old: &str, new: &str) -> Option<String> {
    path.strip_prefix(old)
        .filter(|tail| tail.is_empty() || old.ends_with('/'))
        .map(|tail| format!("{new}{tail}"))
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
    /// Exact link-rewrite revisions at the original path, including BOM and line endings.
    pub fn link_change(&self, index: usize) -> Option<(&str, &str, &str)> {
        let edit = self.edits.get(index)?;
        Some((&edit.path, &edit.before, &edit.after))
    }
    pub fn details(&self) -> &[String] {
        &self.details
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
            warnings: vec![],
            details: vec![],
        };
        self.link_plan(next, plan)
    }
    fn link_plan(&self, next: Self, mut plan: RenamePlan) -> Result<RenamePlan> {
        for path in &self.paths {
            let n = self.read(path).map_err(|e| format!("{path} · {e}"))?;
            let (after, count) = self.rewrite_links(&next, &n, &mut plan);
            if count != 0 {
                plan.edits.push(Change {
                    path: path.clone(),
                    rev: n.rev.clone(),
                    before: n.encoded(&n.text)?,
                    after: n.encoded(&after)?,
                    count,
                });
            }
        }
        for path in self.canvases.iter().chain(&self.bases) {
            let raw = fs::read_to_string(self.checked_entry(path)?).map_err(err)?;
            if self.canvases.contains(path)
                && let Ok(json) =
                    serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}'))
            {
                let mut found = 0;
                let mut samples = Vec::new();
                let after = plan.remap(path).unwrap_or_else(|| path.clone());
                for (i, node) in json["nodes"].as_array().into_iter().flatten().enumerate() {
                    let mut record = |target: &str| {
                        found += 1;
                        if samples.len() < 3 {
                            let name = node["id"]
                                .as_str()
                                .map(|s| s.chars().take(40).collect::<String>())
                                .unwrap_or_else(|| (i + 1).to_string());
                            let label = target.chars().take(100).collect::<String>();
                            samples.push(format!("{name} → {label}"));
                        }
                    };
                    if node["type"] == "file"
                        && let Some(file) = node["file"].as_str()
                        && plan.remap(file).is_some()
                    {
                        record(file);
                    } else if node["type"] == "text"
                        && let Some(text) = node["text"].as_str()
                    {
                        for (_, _, link) in crate::defined_links::occurrences(text) {
                            let old = references::path_part(link);
                            if old.is_empty() || old.contains(':') || old.starts_with("//") {
                                continue;
                            }
                            let current = self.resolve(path, old);
                            if current.as_ref().is_some_and(|p| plan.remap(p).is_some())
                                || current != next.resolve(&after, old)
                                || self
                                    .attachment_target(path, old)
                                    .and_then(|v| v.ok())
                                    .is_some_and(|p| plan.remap(&p).is_some())
                            {
                                record(link)
                            }
                        }
                    }
                }
                if found > 0 {
                    plan.warnings.push(format!("{path} · Проверьте ссылки в Canvas ({found}). Карточки останутся без изменений · {}",samples.join(", ")));
                    continue;
                }
            }
            if raw.contains(&plan.from) || plan.batch.keys().any(|from| raw.contains(from)) {
                plan.warnings
                    .push(format!("{path} · Canvas или Bases останется без изменений"))
            }
        }
        Ok(plan)
    }

    fn rewrite_links(&self, next: &Self, n: &Note, plan: &mut RenamePlan) -> (String, usize) {
        self.rewrite_selected_links(next, n, plan, false, |_| true)
    }

    fn rewrite_selected_links(
        &self,
        next: &Self,
        n: &Note,
        plan: &mut RenamePlan,
        recovering: bool,
        mut include_line: impl FnMut(std::ops::Range<usize>) -> bool,
    ) -> (String, usize) {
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
                    let note = self.resolve(&n.path, old);
                    let attachment = self.attachment_target(&n.path, old);
                    let (resolved, is_attachment) = match (note, attachment) {
                        (Some(path), None) => (path, false),
                        (None, Some(Ok(path))) if moved || plan.tree.is_some() => (path, true),
                        (note, Some(_))
                            if moved
                                || plan.tree.is_some()
                                || note.as_ref() == Some(&plan.from) =>
                        {
                            plan.warnings.push(format!(
                                "{}:{} · неоднозначно · {old}",
                                n.path,
                                row + 1
                            ));
                            continue;
                        }
                        _ => {
                            if recovering && !old.starts_with('/') {
                                plan.warnings.push(format!(
                                    "{}:{} · исходная цель не найдена · {old}", n.path, row + 1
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
                    let retains_target = |link: &str| {
                        let md = next.resolve(new_parent, link);
                        let asset = next.attachment_target(new_parent, link);
                        if is_attachment {
                            md.is_none()
                                && asset.as_ref().and_then(|a| a.as_ref().ok()) == Some(target)
                        } else {
                            asset.is_none() && md.as_ref() == Some(target)
                        }
                    };
                    if !rebase && retains_target(old) {
                        continue;
                    }
                    if !old.contains('/')
                        && self
                            .paths
                            .iter()
                            .filter(|p| p.rsplit('/').next() == resolved.rsplit('/').next())
                            .take(2)
                            .count()
                            > 1
                    {
                        plan.warnings.push(format!(
                            "{}:{} · неоднозначно · {old}",
                            n.path,
                            row + 1
                        ));
                        continue;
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
                    if recovering && (replacement.contains(['[', ']', '|', '<', '>', '\\', '#'])
                        || replacement.contains("%%")
                        || replacement.contains(char::is_control))
                    {
                        plan.warnings.push(format!(
                            "{}:{} · специальные символы в новом адресе · {old}", n.path, row + 1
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
        Ok(Some((digest, serde_json::from_str(&data).map_err(err)?)))
    }

    pub fn rename_undo_plan(&self) -> Result<UndoPlan> {
        let (revision, j) = self.rename_snapshot()?.ok_or("Нет переименований")?;
        Ok(Self::rename_restore(revision, j))
    }

    pub fn interrupted_rename(&self) -> Result<Option<UndoPlan>> {
        Ok(self
            .rename_snapshot()?
            .filter(|(_, j)| !matches!(j.phase, Phase::Complete | Phase::Undone))
            .map(|(revision, j)| Self::rename_restore(revision, j)))
    }

    fn rename_restore(revision: String, j: Journal) -> UndoPlan {
        let state = match j.phase {
            Phase::Complete => UndoState::Complete,
            Phase::Undone => UndoState::Undone,
            _ => UndoState::Interrupted,
        };
        let mut p = j.plan;
        let moves = p.moves().into_iter().map(|(a, b)| (b, a)).collect();
        let files = std::mem::take(&mut p.edits)
            .into_iter()
            .map(|e| UndoFile {
                path: p.remap(&e.path).unwrap_or(e.path),
                published: Some(e.after),
                original: Some(e.before),
            })
            .collect();
        UndoPlan {
            revision,
            state,
            source: p.from,
            destination: p.to,
            skipped_links: j.skipped,
            moves,
            files,
            warnings: p.warnings,
            details: p.details,
        }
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
        let _lock = Self::writer(&self.rename_dir()?)?;
        self.apply_rename_locked(plan, policy)?;
        if policy == LinkPolicy::Always
            && let Err(e) = self.set_auto_links(true)
        {
            return Ok(Some(format!(
                "Перемещение выполнено. Настройка не сохранена · {e}"
            )));
        }
        Ok(None)
    }

    fn apply_rename_locked(&mut self, mut plan: RenamePlan, policy: LinkPolicy) -> Result<()> {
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
            return Err("План устарел. Повторите F2".into());
        }
        if policy == LinkPolicy::Skip {
            plan.edits.clear()
        }
        if plan.tree.is_some() {
            return self.apply_tree(plan, policy, prior_paths);
        }
        let mut claims = Claims::new();
        self.claim_rename(&plan, true, false, &mut claims)?;
        if self.changed(&plan.from, &plan.rev)
            || plan.edits.iter().any(|e| self.changed(&e.path, &e.rev))
        {
            return Err("План устарел. Повторите F2".into());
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
            skipped: policy == LinkPolicy::Skip,
        };
        self.journal(&j)?;
        match self.create_guarded(
            &j.plan.to,
            j.plan.target(),
            Some(&source),
            NoteLock::acquire,
        ) {
            Ok(lock) => {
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
    fn finish_rename(&mut self, j: &mut Journal, claims: &mut Claims) -> Result<()> {
        self.journal(j)?;
        let p = &j.plan;
        for edit in p.edits.iter().filter(|e| e.path != p.from) {
            self.save_claimed(
                &edit.path,
                &edit.rev,
                &normalized(&edit.after),
                claims.get_mut(&edit.path).ok_or("Нет блокировки заметки")?,
            )?;
        }
        #[cfg(test)]
        trash::interrupt("rename-links");
        let _source = Self::writer(&self.history_dir(&p.from)?)?;
        let _target = Self::writer(&self.history_dir(&p.to)?)?;
        if self.changed(&p.to, &self.revision(&p.to, p.target().as_bytes())) {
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
            .ok_or_else(|| "Нет переименований".into())
    }
    pub fn undo_moves(&mut self) -> Result<Vec<(String, String)>> {
        self.undo_moves_checked(None)
    }
    pub fn undo_moves_checked(&mut self, expected: Option<&str>) -> Result<Vec<(String, String)>> {
        let _lock = Self::writer(&self.rename_dir()?)?;
        if self.pending_composition()? {
            return Err("Сначала отмените прерванную компоновку".into());
        }
        let (revision, mut j) = self.rename_snapshot()?.ok_or("Нет переименований")?;
        if expected.is_some_and(|r| r != revision) {
            return Err("Журнал переименования изменился. Откройте его заново".into());
        }
        if j.phase == Phase::Undone {
            return Err("Переименование уже отменено".into());
        }
        let moves = j
            .plan
            .moves()
            .into_iter()
            .map(|(from, to)| (to, from))
            .collect();
        self.rollback(&mut j, &mut Claims::new())?;
        Ok(moves)
    }
    fn rollback(&mut self, j: &mut Journal, claims: &mut Claims) -> Result<(String, String)> {
        let p = &j.plan;
        if p.tree.is_some() {
            return self.rollback_tree(j);
        }
        let old = self.destination(&p.from)?;
        let new = self.destination(&p.to)?;
        let present = old.try_exists().map_err(err)?;
        let created = new.try_exists().map_err(err)?;
        self.claim_rename(p, present, created, claims)?;
        let complete = j.phase == Phase::Complete;
        if present && (complete || self.changed(&p.from, &p.rev)) {
            return Err(format!("Исходное имя занято · {}", p.from));
        }
        let target_rev = self.revision(&p.to, p.target().as_bytes());
        if (created && self.changed(&p.to, &target_rev)) || (complete && !created) {
            return Err(format!("Новая версия изменена · {}", p.to));
        }
        if j.phase == Phase::Prepared {
            if !present {
                return Err("Исходный файл отсутствует".into());
            }
            if created {
                // An external writer could have won the race to create the destination.
                // No link has been changed in this phase. Keep both names intact.
                j.phase = Phase::Undone;
                self.journal(j)?;
                return Err(
                    "Операция отменена. Создание копии не подтверждено, оба файла сохранены".into(),
                );
            }
        }
        let mut restore = vec![];
        for e in p.edits.iter().filter(|e| e.path != p.from) {
            let rev = self.revision(&e.path, e.after.as_bytes());
            if !self.changed(&e.path, &rev) {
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
        if created {
            let _guard = Self::writer(&self.history_dir(&p.to)?)?;
            if self.changed(&p.from, &p.rev) {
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
