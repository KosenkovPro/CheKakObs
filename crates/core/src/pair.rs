//! Two local Markdown trees with optional media. Plan first, revalidate before each write.
use super::*;
mod activity;
pub(crate) mod media;
pub use activity::{Batch, Entry, History};
mod markdown;
mod merge;
mod progress;
pub use media::supported as attachment_path;
pub use merge::Merge;
pub use progress::{Phase, Progress, Status};
use std::collections::BTreeMap;

#[derive(Default, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Base {
    common: BTreeMap<String, String>,
    pending: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    transfers: BTreeMap<String, Transfer>,
}

// A retry is only proposed if a verified source has the intended bytes and
// the destination is still in its pre-write state. No file contents are logged.
#[derive(Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Transfer {
    expected: String,
    // Root order is canonical, independent of which vault opens the pair.
    before: [Option<String>; 2],
}
impl Transfer {
    fn new(expected: String, copies: &[Option<Stamp>; 2], reversed: bool) -> Self {
        let mut before = copies.each_ref().map(|s| s.as_ref().map(|v| v.rev.clone()));
        if reversed {
            before.swap(0, 1);
        }
        Self { expected, before }
    }
    fn source(&self, copies: &[Option<Stamp>; 2], reversed: bool) -> Option<usize> {
        (0..2).find(|&i| {
            let other = 1 - i;
            digest(&copies[i]) == Some(&self.expected)
                && copies[other].as_ref().map(|s| &s.rev)
                    == self.before[if reversed { i } else { other }].as_ref()
        })
    }
}
impl Base {
    fn prune_transfers(&mut self) {
        self.transfers.retain(|path, _| self.pending.contains(path));
    }
}
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    digest: String,
    rev: String,
    length: usize,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    path: String,
    copies: [Option<Stamp>; 2],
    issue: Option<String>,
    conflict: bool,
    known: bool,
    interrupted: bool,
    resume_from: Option<usize>,
    choice: Option<usize>,
    keep: Option<String>,
    merged: Option<String>,
}
impl Row {
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn attachment(&self) -> bool {
        media::supported(&self.path)
    }
    pub fn selected(&self) -> bool {
        self.choice.is_some() || self.merged.is_some()
    }
    pub fn merged(&self) -> Option<&str> {
        self.merged.as_deref()
    }
    pub fn transfer_bytes(&self) -> u64 {
        if let Some(data) = &self.merged {
            return 2 * data.len() as u64;
        }
        let Some(i) = self.choice else { return 0 };
        let size = |n: usize| self.copies[n].as_ref().map_or(0, |s| s.length as u64);
        size(i)
            + if self.keep.is_some() {
                2 * size(1 - i)
            } else {
                0
            }
    }
    pub fn interrupted(&self) -> bool {
        self.interrupted
    }
    pub fn resume_from(&self) -> Option<usize> {
        self.resume_from
    }
    pub fn conflict(&self) -> bool {
        self.conflict
    }
    pub fn issue(&self) -> Option<&str> {
        self.issue.as_deref()
    }
    pub fn available(&self, i: usize) -> bool {
        i < 2
            && self.issue.is_none()
            && ((self.known && !self.attachment()) || self.copies[i].is_some())
    }
    pub fn source(&self) -> Option<usize> {
        self.choice
    }
    pub fn sizes(&self) -> [Option<usize>; 2] {
        self.copies.each_ref().map(|s| s.as_ref().map(|n| n.length))
    }
    pub fn kept(&self) -> Option<&str> {
        self.keep.as_deref()
    }
    pub fn deleting(&self) -> bool {
        self.choice.is_some_and(|i| self.copies[i].is_none())
    }
    pub fn action(&self) -> &str {
        if self.merged.is_some() {
            return "Объединить в обеих папках";
        }
        if self.keep.is_some() {
            return "Сохранить обе";
        }
        if let Some(reason) = self.issue() {
            return reason;
        }
        match (self.choice, self.deleting()) {
            (None, _) => "Пропустить",
            (Some(0), true) => "В корзину второй папки",
            (Some(_), true) => "В местную корзину",
            (Some(0), false) => "Местная → вторая",
            (Some(_), false) => "Вторая → местная",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Pdf,
    Audio,
    Video,
}

#[derive(Default, Clone, PartialEq, Eq, Debug, Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Selection {
    pub excluded: String,
    pub disabled: BTreeSet<MediaKind>,
}
impl Selection {
    pub fn is_empty(&self) -> bool {
        self.excluded.is_empty() && self.disabled.is_empty()
    }
    pub fn folders(&self) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        if self.excluded.len() > 16384 {
            return Err("Список исключений синхронизации длиннее 16 КиБ".into());
        }
        if self.excluded.trim().is_empty() {
            return Ok(names);
        }
        for item in self.excluded.split('|') {
            let path = item.trim().strip_suffix('/').unwrap_or(item.trim());
            if path.contains(['\\', ':'])
                || path.chars().any(char::is_control)
                || path.split('/').any(|p| {
                    p.is_empty() || p.starts_with('.') || p.trim() != p || p.ends_with('.')
                })
            {
                return Err(
                    "Укажите пути папок через / без точек и пустых частей. Разделитель папок — |"
                        .into(),
                );
            }
            names.insert(path.to_lowercase());
        }
        Ok(names)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    folders: BTreeSet<String>,
    disabled: BTreeSet<MediaKind>,
}
impl Scope {
    fn load(a: &Vault, b: &Vault) -> Result<Self> {
        let left = a.workspace()?.pair_selection;
        let right = b.workspace()?.pair_selection;
        let mut folders = left.folders()?;
        folders.extend(right.folders()?);
        Ok(Self {
            folders,
            disabled: left.disabled.union(&right.disabled).copied().collect(),
        })
    }
    fn excludes(&self, path: &str) -> bool {
        if media::category(path).is_some_and(|kind| self.disabled.contains(&kind)) {
            return true;
        }
        if self.folders.is_empty() {
            return false;
        }
        let lower = path.to_lowercase();
        lower
            .match_indices('/')
            .any(|(i, _)| self.folders.contains(&lower[..i]))
    }
}

pub struct Pair {
    reversed: bool,
    scope: Scope,
    excluded: usize,
    roots: [PathBuf; 2],
    dir: PathBuf,
    old: Base,
    next: Base,
    rows: Vec<Row>,
    equal: usize,
    attachments: bool,
}

fn drafts(v: &Vault) -> Result<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    visit_drafts(v, |key| {
        keys.insert(key.to_owned());
        false
    })?;
    Ok(keys)
}
pub(crate) fn has_draft(v: &Vault, path: &str) -> Result<bool> {
    let wanted = hash(path.as_bytes());
    visit_drafts(v, |key| key == wanted)
}
fn visit_drafts(v: &Vault, mut matches: impl FnMut(&str) -> bool) -> Result<bool> {
    // A corrupt draft still reserves its note. Never ignore it due to a JSON parse error.
    let dir = v.state_dir("drafts", &v.root)?;
    if dir.try_exists().map_err(err)? {
        for entry in fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let name = entry.file_name();
            if let Some((key, _)) = name.to_string_lossy().split_once('-')
                && entry.path().extension().is_some_and(|ext| ext == "json")
            {
                if matches(key) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}
fn ensure_missing(v: &Vault, path: &str) -> Result<()> {
    let mut dest = v.root.clone();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        dest.push(part);
        match dest.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Ok(m)
                if parts.peek().is_some()
                    && m.is_dir()
                    && dest.canonicalize().map_err(err)? == dest => {}
            _ => return Err("Путь занят или недоступен".into()),
        }
    }
    Err("Обновите список файлов".into())
}
fn stamp(v: &Vault, path: &str) -> Result<Option<Stamp>> {
    scan_stamp(v, path, None)
}
fn scan_stamp(v: &Vault, path: &str, progress: Option<&Progress>) -> Result<Option<Stamp>> {
    if media::supported(path) {
        return media::stamp(v, path);
    }
    Ok(markdown::inspect(v, path, v.paths.contains(path), false, progress)?.map(|(s, _)| s))
}
fn digest(s: &Option<Stamp>) -> Option<&String> {
    s.as_ref().map(|s| &s.digest)
}

impl Vault {
    pub fn pair(&self, other: &Path) -> Result<Pair> {
        self.pair_with_attachments(other, false)
    }
    pub fn pair_with_attachments(&self, other: &Path, attachments: bool) -> Result<Pair> {
        self.scan_pair(other, attachments, &Progress::default())
    }
    pub fn scan_pair(&self, other: &Path, attachments: bool, progress: &Progress) -> Result<Pair> {
        let local = Vault::open_interruptible(&self.root, || progress.check())?;
        if local.root != self.root {
            return Err("Местная папка изменилась".into());
        }
        let peer = Vault::open_interruptible(other, || progress.check())?;
        Self::compare_opened(&local, &peer, attachments, progress)
    }
    fn compare_opened(
        local: &Vault,
        peer: &Vault,
        attachments: bool,
        progress: &Progress,
    ) -> Result<Pair> {
        progress.check()?;
        if peer.root.starts_with(&local.root) || local.root.starts_with(&peer.root) {
            return Err("Выберите две отдельные папки".into());
        }
        let roots = [local.root.clone(), peer.root.clone()];
        let mut keys = roots
            .each_ref()
            .map(|p| hash(p.as_os_str().as_encoded_bytes()));
        let reversed = keys[0] > keys[1];
        keys.sort();
        let key = keys.join("-");
        let dir = local.state_dir("pairs", Path::new(&key))?;
        if dir != peer.state_dir("pairs", Path::new(&key))? {
            return Err("Недоступен профиль".into());
        }
        let old: Base = preferences::read(&dir)?;
        let mut next = old.clone();
        let scope = Scope::load(local, peer)?;
        let mut excluded = 0;
        next.pending
            .retain(|p| (!attachments && media::supported(p)) || scope.excludes(p));
        let mut rows = Vec::new();
        let mut equal = 0;
        let mut blocked = drafts(local)?;
        blocked.extend(drafts(peer)?);
        let all: BTreeSet<_> = local
            .paths
            .iter()
            .chain(&peer.paths)
            .chain(
                local
                    .assets
                    .iter()
                    .chain(&peer.assets)
                    .filter(|p| attachments && media::supported(p)),
            )
            .chain(old.common.keys())
            .chain(&old.pending)
            .filter(|p| attachments || !media::supported(p))
            .collect();
        let mut names = BTreeSet::new();
        let mut ambiguous = BTreeSet::new();
        for path in &all {
            progress.check()?;
            let lower = path.to_lowercase();
            if !names.insert(lower.clone()) {
                ambiguous.insert(lower);
            }
        }
        let total = all.len();
        for (i, path) in all.into_iter().enumerate() {
            progress.check()?;
            if scope.excludes(path) {
                excluded += 1;
                continue;
            }
            progress.update(Phase::Comparing, i, total, path);
            let mut row = Row {
                path: path.clone(),
                copies: [None, None],
                issue: None,
                known: old.common.contains_key(path),
                interrupted: old.pending.contains(path),
                resume_from: None,
                choice: None,
                keep: None,
                merged: None,
                conflict: false,
            };
            let result = (|| -> Result<_> {
                if ambiguous.contains(&path.to_lowercase()) {
                    return Err("Разный регистр пути".into());
                }
                if !blocked.is_empty() && blocked.contains(&hash(path.as_bytes())) {
                    return Err("Есть черновик".into());
                }
                Ok([
                    scan_stamp(local, path, Some(progress))?,
                    scan_stamp(peer, path, Some(progress))?,
                ])
            })();
            progress.check()?;
            let copies = match result {
                Ok(c) => c,
                Err(e) => {
                    row.issue = Some(e);
                    if old.pending.contains(path) {
                        next.pending.insert(path.clone());
                    }
                    rows.push(row);
                    continue;
                }
            };
            let a = digest(&copies[0]);
            let b = digest(&copies[1]);
            if a == b {
                if let Some(d) = a {
                    next.common.insert(path.clone(), d.clone());
                    equal += 1
                } else {
                    next.common.remove(path);
                }
                continue;
            }
            let base = old.common.get(path);
            let source = if row.interrupted {
                row.resume_from = old
                    .transfers
                    .get(path)
                    .and_then(|t| t.source(&copies, reversed));
                next.pending.insert(path.clone());
                None
            } else if a == base {
                Some(1)
            } else if b == base {
                Some(0)
            } else {
                None
            };
            row.conflict = source.is_none();
            // A missing file never propagates automatically.
            row.choice = source.filter(|&i| copies[i].is_some());
            row.copies = copies;
            rows.push(row);
        }
        progress.update(Phase::Comparing, total, total, "");
        progress.check()?;
        next.prune_transfers();
        rows.sort_by_key(|r| {
            (
                !r.interrupted,
                !r.conflict,
                r.issue.is_some(),
                r.choice.is_some(),
            )
        });
        Ok(Pair {
            reversed,
            scope,
            excluded,
            roots,
            dir,
            old,
            next,
            rows,
            equal,
            attachments,
        })
    }
}
impl Pair {
    pub fn reconciled(&self) -> usize {
        self.old.pending.len() - self.next.pending.len()
    }
    pub fn deferred(&self) -> usize {
        self.next.pending.len() - self.rows.iter().filter(|r| r.interrupted).count()
    }
    pub fn select_retries(&mut self) -> usize {
        let mut count = 0;
        for row in &mut self.rows {
            if !row.selected()
                && let Some(i) = row.resume_from
            {
                row.choice = Some(i);
                count += 1;
            }
        }
        count
    }
    pub fn excluded(&self) -> usize {
        self.excluded
    }
    pub fn excluded_folders(&self) -> usize {
        self.scope.folders.len()
    }
    pub fn disabled_media(&self) -> &BTreeSet<MediaKind> {
        &self.scope.disabled
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn equal(&self) -> usize {
        self.equal
    }
    pub fn peer(&self) -> &Path {
        &self.roots[1]
    }
    pub fn choose(&mut self, index: usize, source: Option<usize>) {
        if let Some(row) = self.rows.get_mut(index)
            && row.issue.is_none()
            && source.is_none_or(|i| row.available(i))
        {
            row.merged = None;
            row.choice = source;
            row.keep = None
        }
    }
    pub fn keep_both(&mut self, index: usize) -> Result<()> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if !row.conflict || row.copies.iter().any(Option::is_none) {
            return Err("Нет двух версий".into());
        }
        let (stem, ext) = row.path.rsplit_once('.').ok_or("Нет расширения")?;
        let name = format!("{stem} (конфликт).{ext}");
        if self
            .rows
            .iter()
            .any(|r| r.path.to_lowercase() == name.to_lowercase())
            || self.next.common.contains_key(&name)
        {
            return Err(format!("Имя занято · {name}"));
        }
        let row = &mut self.rows[index];
        row.merged = None;
        row.choice = Some(0);
        row.keep = Some(name);
        Ok(())
    }
    pub fn can_apply(&self) -> bool {
        self.old != self.next || self.rows.iter().any(Row::selected)
    }
    pub fn compare(&self, index: usize) -> Result<[Option<String>; 2]> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if row.issue.is_some() {
            return Err("Недоступно".into());
        }
        if row.attachment() {
            return Ok(row.copies.each_ref().map(|copy| {
                copy.as_ref()
                    .map(|s| format!("Вложение · {} Б\nBLAKE3\n{}", s.length, s.digest))
            }));
        }
        let mut values = [None, None];
        for (i, root) in self.roots.iter().enumerate() {
            if root.canonicalize().map_err(err)? != *root || !root.is_dir() {
                return Err("Папка изменилась".into());
            }
            let v = Vault {
                root: root.clone(),
                ..Vault::default()
            };
            values[i] = Self::verified_at(&v, row, i, row.copies[i].is_some())?;
        }
        Ok(values)
    }
    fn verified(v: &Vault, row: &Row, i: usize) -> Result<Option<String>> {
        Self::verified_at(v, row, i, v.paths.contains(&row.path))
    }
    fn verified_at(v: &Vault, row: &Row, i: usize, present: bool) -> Result<Option<String>> {
        let now = markdown::inspect(v, &row.path, present, true, None)?;
        if now.as_ref().map(|s| &s.0) != row.copies[i].as_ref() {
            return Err(format!("Изменение после просмотра · {}", row.path));
        }
        Ok(now.map(|s| s.1))
    }
    pub fn apply(&self) -> Result<usize> {
        self.apply_with_progress(&Progress::default())
    }
    pub fn apply_with_progress(&self, progress: &Progress) -> Result<usize> {
        self.execute(progress, |_| Ok(()))
    }
    #[cfg(test)]
    fn run(&self, after: impl FnMut(usize) -> Result<()>) -> Result<usize> {
        self.execute(&Progress::default(), after)
    }
    fn execute(
        &self,
        progress: &Progress,
        mut after: impl FnMut(usize) -> Result<()>,
    ) -> Result<usize> {
        progress.check()?;
        if !self.can_apply() {
            return Ok(0);
        }
        let _guard = Vault::writer(&self.dir.join("operation"))?;
        let mut trees = [
            Vault::open_interruptible(&self.roots[0], || progress.check())?,
            Vault::open_interruptible(&self.roots[1], || progress.check())?,
        ];
        if trees[0].root != self.roots[0] || trees[1].root != self.roots[1] {
            return Err("Папки изменились после просмотра".into());
        }
        let current = Vault::compare_opened(&trees[0], &trees[1], self.attachments, progress)?;
        if current.scope != self.scope
            || current.roots != self.roots
            || current.dir != self.dir
            || current.old != self.old
            || current.next != self.next
            || current.rows.len() != self.rows.len()
            || current
                .rows
                .iter()
                .zip(&self.rows)
                .any(|(a, b)| a.path != b.path || a.issue != b.issue || a.copies != b.copies)
        {
            return Err("Папки изменились после просмотра. Обновите список".into());
        }
        let total = self.rows.iter().filter(|r| r.selected()).count();
        progress.update(Phase::Preparing, 0, total, "");
        let mut journal = self.next.clone();
        for row in self.rows.iter().filter(|r| r.selected()) {
            progress.check()?;
            journal.pending.insert(row.path.clone());
            journal.transfers.remove(&row.path);
            if let Some(name) = row.kept() {
                // Both copies of the alternate version must exist before
                // replacing the primary. Never offer a blind primary retry.
                let expected = digest(&row.copies[1]).ok_or("Нет второй версии")?.clone();
                journal.transfers.insert(
                    name.to_owned(),
                    Transfer::new(expected, &[None, None], self.reversed),
                );
            } else {
                let target = row
                    .merged()
                    .map(|data| hash(data.as_bytes()))
                    .or_else(|| row.choice.and_then(|i| digest(&row.copies[i]).cloned()));
                if let Some(expected) = target {
                    journal.transfers.insert(
                        row.path.clone(),
                        Transfer::new(expected, &row.copies, self.reversed),
                    );
                }
            }
        }
        for name in self.rows.iter().filter_map(Row::kept) {
            progress.check()?;
            for v in &trees {
                if stamp(v, name)?.is_some() || has_draft(v, name)? {
                    return Err(format!("Имя занято · {name}"));
                }
            }
            journal.pending.insert(name.into());
        }
        progress.check()?;
        if journal != self.old {
            preferences::store(&self.dir, &self.old, &journal)?
        }
        let mut completed = 0;
        // Unprocessed actions retain their recovery records on a controlled stop.
        let mut next = journal.clone();
        for row in self.rows.iter().filter(|row| row.selected()) {
            if progress.stopping() {
                break;
            }
            progress.update(Phase::Writing, completed, total, &row.path);
            if let Some(data) = row.merged() {
                let result = Self::write_merge(&trees, row, data)?;
                next.pending.remove(&row.path);
                next.common.insert(row.path.clone(), result);
                completed += 1;
                after(completed)?;
                continue;
            }
            let Some(from) = row.choice else { continue };
            let to = 1 - from;
            let path = &row.path;
            for v in &trees {
                if has_draft(v, path)? || v.root.canonicalize().map_err(err)? != v.root {
                    return Err(format!("Проверьте папку и черновики · {path}"));
                }
            }
            if row.attachment() {
                media::apply(&mut trees, row, from)?;
                if let Some(name) = row.kept() {
                    next.common.insert(
                        name.into(),
                        digest(&row.copies[to]).ok_or("Нет копии")?.clone(),
                    );
                    next.pending.remove(name);
                }
            } else {
                if let Some(name) = row.kept() {
                    let other = Self::verified(&trees[to], row, to)?.ok_or("Нет второй версии")?;
                    for v in &mut trees {
                        if has_draft(v, name)? {
                            return Err(format!("Есть черновик · {name}"));
                        }
                        v.create(name, &other)?;
                    }
                    next.common.insert(name.into(), hash(other.as_bytes()));
                }
                Self::verified(&trees[to], row, to)?;
                let raw = Self::verified(&trees[from], row, from)?;
                let dest = &mut trees[to];
                match (raw, &row.copies[to]) {
                    (Some(data), Some(old)) => {
                        dest.save_checked(path, &old.rev, |_| Ok(data))?;
                    }
                    (Some(data), None) => {
                        for (n, _) in path.match_indices('/') {
                            let folder = &path[..n];
                            if !dest.folders.contains(&path[..=n]) {
                                dest.create_folder(folder)?
                            }
                        }
                        dest.create(path, &data)?;
                    }
                    (None, Some(old)) => dest.trash(path, &old.rev)?,
                    (None, None) => return Err("Нет файла".into()),
                }
                Self::verified(&trees[from], row, from)?;
                if let Some(name) = row.kept() {
                    next.pending.remove(name);
                }
            }
            if digest(&stamp(&trees[to], path)?) != digest(&row.copies[from]) {
                return Err(format!("Проверьте результат · {path}"));
            }
            next.pending.remove(path);
            if let Some(d) = digest(&row.copies[from]) {
                next.common.insert(path.clone(), d.clone());
            } else {
                next.common.remove(path);
            }
            completed += 1;
            after(completed)?;
        }
        progress.update(Phase::Finishing, completed, total, "");
        next.prune_transfers();
        if next != journal {
            preferences::store(&self.dir, &journal, &next)?
        }
        if completed < total {
            return progress.interrupted();
        }
        Ok(completed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (tempfile::TempDir, Vault, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("A");
        let b = temp.path().join("B");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        (temp, Vault::open(&a).unwrap(), b)
    }
    #[test]
    fn roundtrip_and_history() {
        let (_t, a, b) = sample();
        fs::create_dir(a.root.join("dir")).unwrap();
        let raw = "\u{feff}---\r\nid: 007\r\n---\r\nA\r\n";
        fs::write(a.root.join("dir/One.md"), raw).unwrap();
        fs::write(b.join("Two.md"), "B").unwrap();
        fs::write(b.join(".hidden.md"), "secret").unwrap();
        let p = a.pair(&b).unwrap();
        assert_eq!(p.rows().len(), 2);
        assert_eq!(p.apply(), Ok(2));
        assert_eq!(fs::read_to_string(b.join("dir/One.md")).unwrap(), raw);
        assert_eq!(fs::read_to_string(a.root.join("Two.md")).unwrap(), "B");
        assert!(!a.root.join(".hidden.md").exists());
        let reverse = Vault::open(&b).unwrap().pair(&a.root).unwrap();
        assert_eq!(reverse.equal(), 2);
        assert!(!reverse.can_apply());
        assert_eq!(reverse.apply(), Ok(0));
        fs::write(b.join("Two.md"), "New").unwrap();
        let p = a.pair(&b).unwrap();
        assert_eq!(p.rows()[0].source(), Some(1));
        assert_eq!(p.apply(), Ok(1));
        let local = Vault::open(&a.root).unwrap();
        let history = local.history("Two.md").unwrap();
        assert_eq!(local.snapshot_text("Two.md", &history[0]).unwrap(), "B");
        assert!(p.apply().is_err());
    }
    #[test]
    fn deletion_requires_choice_and_is_recoverable() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("One.md"), "A").unwrap();
        a.pair(&b).unwrap().apply().unwrap();
        fs::remove_file(b.join("One.md")).unwrap();
        let mut p = a.pair(&b).unwrap();
        assert!(!p.rows()[0].conflict());
        assert!(!p.can_apply());
        p.choose(0, Some(1));
        assert!(p.rows()[0].deleting());
        assert_eq!(p.apply(), Ok(1));
        let mut local = Vault::open(&a.root).unwrap();
        assert!(!a.root.join("One.md").exists());
        local.undelete(&local.deleted().unwrap()[0]).unwrap();
        assert_eq!(a.pair(&b).unwrap().apply(), Ok(1));
        fs::write(a.root.join("One.md"), "edited").unwrap();
        fs::remove_file(b.join("One.md")).unwrap();
        let mut p = a.pair(&b).unwrap();
        assert!(p.rows()[0].conflict());
        assert!(!p.can_apply());
        p.choose(0, Some(0));
        assert_eq!(p.apply(), Ok(1));
        assert_eq!(fs::read_to_string(b.join("One.md")).unwrap(), "edited");
    }
    #[test]
    fn concurrent_change_and_conflict_copy() {
        let (_t, a, b) = sample();
        for dir in [&a.root, &b] {
            fs::write(dir.join("One.md"), "start").unwrap()
        }
        let p = a.pair(&b).unwrap();
        assert!(p.can_apply());
        p.apply().unwrap();
        fs::write(a.root.join("One.md"), "left").unwrap();
        let stale = a.pair(&b).unwrap();
        fs::write(b.join("One.md"), "right").unwrap();
        assert!(stale.apply().is_err());
        let mut p = a.pair(&b).unwrap();
        assert!(p.rows()[0].conflict());
        assert_eq!(
            p.compare(0).unwrap(),
            [Some("left".into()), Some("right".into())]
        );
        assert!(!p.can_apply());
        p.keep_both(0).unwrap();
        assert_eq!(p.apply(), Ok(1));
        for dir in [&a.root, &b] {
            assert_eq!(fs::read_to_string(dir.join("One.md")).unwrap(), "left");
            assert_eq!(
                fs::read_to_string(dir.join("One (конфликт).md")).unwrap(),
                "right"
            );
        }
        assert!(!a.pair(&b).unwrap().can_apply());
    }
    #[test]
    fn missing_copy_and_partial_write() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("Only.md"), "unique").unwrap();
        let mut p = a.pair(&b).unwrap();
        p.choose(0, Some(1));
        assert_eq!(p.rows()[0].source(), Some(0));
        WRITE_LIMIT.set(3);
        let result = p.apply();
        WRITE_LIMIT.set(usize::MAX);
        assert!(result.is_err());
        assert!(!b.join("Only.md").exists());
        assert_eq!(p.apply(), Ok(1));
        for n in ["2.md", "3.md"] {
            fs::write(a.root.join(n), "one").unwrap()
        }
        let p = a.pair(&b).unwrap();
        assert!(
            p.run(|_| {
                fs::write(a.root.join("3.md"), "two").unwrap();
                Ok(())
            })
            .is_err()
        );
        assert!(!b.join("3.md").exists());
        assert!(a.pair(&b).unwrap().rows()[0].conflict());
    }
    #[test]
    fn interruption_and_retry() {
        let (_t, a, b) = sample();
        for name in ["1.md", "2.md"] {
            fs::write(a.root.join(name), name).unwrap()
        }
        let p = a.pair(&b).unwrap();
        assert!(p.run(|_| Err("interrupted".into())).is_err());
        assert!(b.join("1.md").exists() && !b.join("2.md").exists());
        let mut retry = Vault::open(&a.root).unwrap().pair(&b).unwrap();
        assert_eq!(retry.equal(), 1);
        assert!(retry.rows()[0].conflict());
        retry.choose(0, Some(0));
        assert_eq!(retry.apply(), Ok(1));
        assert!(!a.pair(&b).unwrap().can_apply());
    }
    #[test]
    fn guard_drafts_unsupported_and_nested() {
        let (_t, mut a, b) = sample();
        assert!(a.pair(&a.root).is_err());
        fs::create_dir(a.root.join("dir")).unwrap();
        assert!(a.pair(&a.root.join("dir")).is_err());
        fs::write(b.join("Bad.md"), [255, 0]).unwrap();
        a.create("Draft.md", "A").unwrap();
        let p = a.pair(&b).unwrap();
        let mut slot = None;
        a.checkpoint("Draft.md", "B", &mut slot).unwrap();
        assert!(p.apply().is_err());
        let p = a.pair(&b).unwrap();
        assert_eq!(p.rows().len(), 2);
        assert!(p.rows().iter().all(|r| r.issue().is_some()));
        assert!(!p.can_apply());
        assert!(!b.join("Draft.md").exists() && !a.root.join("Bad.md").exists());
    }
}
