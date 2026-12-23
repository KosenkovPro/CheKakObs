//! Two local Markdown trees. Plan first, revalidate before each write.
use super::*;
use std::collections::BTreeMap;

#[derive(Default, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Base {
    common: BTreeMap<String, String>,
    pending: BTreeSet<String>,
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
    choice: Option<usize>,
    keep: Option<String>,
}
impl Row {
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn conflict(&self) -> bool {
        self.conflict
    }
    pub fn issue(&self) -> Option<&str> {
        self.issue.as_deref()
    }
    pub fn available(&self, i: usize) -> bool {
        i < 2 && self.issue.is_none() && (self.known || self.copies[i].is_some())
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
pub struct Pair {
    roots: [PathBuf; 2],
    dir: PathBuf,
    old: Base,
    next: Base,
    rows: Vec<Row>,
    equal: usize,
}

fn drafts(v: &Vault) -> Result<BTreeSet<String>> {
    // A corrupt draft still reserves its note. Never ignore it due to a JSON parse error.
    let dir = v.state_dir("drafts", &v.root)?;
    let mut keys = BTreeSet::new();
    if dir.try_exists().map_err(err)? {
        for entry in fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let name = entry.file_name();
            if let Some((key, _)) = name.to_string_lossy().split_once('-')
                && entry.path().extension().is_some_and(|ext| ext == "json")
            {
                keys.insert(key.to_owned());
            }
        }
    }
    Ok(keys)
}
fn inspect(v: &Vault, path: &str) -> Result<Option<(Stamp, String)>> {
    v.validate_note_path(path)?;
    if !v.paths.contains(path) {
        let mut dest = v.root.clone();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            dest.push(part);
            match dest.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Ok(m)
                    if parts.peek().is_some()
                        && m.is_dir()
                        && dest.canonicalize().map_err(err)? == dest => {}
                _ => return Err("Путь занят или недоступен".into()),
            }
        }
        return Err("Обновите список файлов".into());
    }
    let n = v.read(path)?;
    let raw = n.encoded(&n.text)?;
    if v.revision(path, raw.as_bytes()) != n.rev {
        return Err("Неподдерживаемая кодировка".into());
    }
    Ok(Some((
        Stamp {
            digest: hash(raw.as_bytes()),
            rev: n.rev,
            length: raw.len(),
        },
        raw,
    )))
}
fn stamp(v: &Vault, path: &str) -> Result<Option<Stamp>> {
    Ok(inspect(v, path)?.map(|(s, _)| s))
}
fn digest(s: &Option<Stamp>) -> Option<&String> {
    s.as_ref().map(|s| &s.digest)
}

impl Vault {
    pub fn pair(&self, other: &Path) -> Result<Pair> {
        let local = Vault::open(&self.root)?;
        let peer = Vault::open(other)?;
        if local.root != self.root
            || peer.root.starts_with(&local.root)
            || local.root.starts_with(&peer.root)
        {
            return Err("Выберите две отдельные папки".into());
        }
        let roots = [local.root.clone(), peer.root.clone()];
        let mut keys = roots
            .each_ref()
            .map(|p| hash(p.as_os_str().as_encoded_bytes()));
        keys.sort();
        let key = keys.join("-");
        let dir = local.state_dir("pairs", Path::new(&key))?;
        if dir != peer.state_dir("pairs", Path::new(&key))? {
            return Err("Недоступен профиль".into());
        }
        let old: Base = preferences::read(&dir)?;
        let mut next = old.clone();
        next.pending.clear();
        let mut rows = Vec::new();
        let mut equal = 0;
        let mut blocked = drafts(&local)?;
        blocked.extend(drafts(&peer)?);
        let all: BTreeSet<_> = local
            .paths
            .iter()
            .chain(&peer.paths)
            .chain(old.common.keys())
            .chain(&old.pending)
            .collect();
        let mut names = BTreeSet::new();
        let mut ambiguous = BTreeSet::new();
        for path in &all {
            let lower = path.to_lowercase();
            if !names.insert(lower.clone()) {
                ambiguous.insert(lower);
            }
        }
        for path in all {
            let mut row = Row {
                path: path.clone(),
                copies: [None, None],
                issue: None,
                known: old.common.contains_key(path),
                choice: None,
                keep: None,
                conflict: false,
            };
            let result = (|| -> Result<_> {
                if ambiguous.contains(&path.to_lowercase()) {
                    return Err("Разный регистр пути".into());
                }
                if blocked.contains(&hash(path.as_bytes())) {
                    return Err("Есть черновик".into());
                }
                Ok([stamp(&local, path)?, stamp(&peer, path)?])
            })();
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
            let source = if old.pending.contains(path) {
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
        rows.sort_by_key(|r| (!r.conflict, r.issue.is_some(), r.choice.is_some()));
        Ok(Pair {
            roots,
            dir,
            old,
            next,
            rows,
            equal,
        })
    }
}
impl Pair {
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
            row.choice = source;
            row.keep = None
        }
    }
    pub fn keep_both(&mut self, index: usize) -> Result<()> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if !row.conflict || row.copies.iter().any(Option::is_none) {
            return Err("Нет двух версий".into());
        }
        let stem = &row.path[..row.path.len() - 3];
        let name = format!("{stem} (конфликт).md");
        if self
            .rows
            .iter()
            .any(|r| r.path.to_lowercase() == name.to_lowercase())
            || self.next.common.contains_key(&name)
        {
            return Err(format!("Имя занято · {name}"));
        }
        let row = &mut self.rows[index];
        row.choice = Some(0);
        row.keep = Some(name);
        Ok(())
    }
    pub fn can_apply(&self) -> bool {
        self.old != self.next || self.rows.iter().any(|r| r.choice.is_some())
    }
    pub fn compare(&self, index: usize) -> Result<[Option<String>; 2]> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if row.issue.is_some() {
            return Err("Недоступно".into());
        }
        let mut values = [None, None];
        for (i, root) in self.roots.iter().enumerate() {
            let v = Vault::open(root)?;
            if v.root != *root {
                return Err("Папка изменилась".into());
            }
            values[i] = Self::verified(&v, row, i)?;
        }
        Ok(values)
    }
    fn verified(v: &Vault, row: &Row, i: usize) -> Result<Option<String>> {
        let now = inspect(v, &row.path)?;
        if now.as_ref().map(|s| &s.0) != row.copies[i].as_ref() {
            return Err(format!("Изменение после просмотра · {}", row.path));
        }
        Ok(now.map(|s| s.1))
    }
    pub fn apply(&self) -> Result<usize> {
        self.run(|_| Ok(()))
    }
    fn run(&self, mut after: impl FnMut(usize) -> Result<()>) -> Result<usize> {
        if !self.can_apply() {
            return Ok(0);
        }
        let _guard = Vault::writer(&self.dir.join("operation"))?;
        let mut trees = [Vault::open(&self.roots[0])?, Vault::open(&self.roots[1])?];
        let current = trees[0].pair(&self.roots[1])?;
        if current.roots != self.roots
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
        let mut journal = self.next.clone();
        journal.pending.extend(
            self.rows
                .iter()
                .filter(|r| r.choice.is_some())
                .map(|r| r.path.clone()),
        );
        for name in self.rows.iter().filter_map(Row::kept) {
            for v in &trees {
                if inspect(v, name)?.is_some() || drafts(v)?.contains(&hash(name.as_bytes())) {
                    return Err(format!("Имя занято · {name}"));
                }
            }
            journal.pending.insert(name.into());
        }
        if journal != self.old {
            preferences::store(&self.dir, &self.old, &journal)?
        }
        let mut completed = 0;
        let mut next = self.next.clone();
        for row in &self.rows {
            let Some(from) = row.choice else { continue };
            let to = 1 - from;
            let path = &row.path;
            for v in &trees {
                if drafts(v)?.contains(&hash(path.as_bytes()))
                    || v.root.canonicalize().map_err(err)? != v.root
                {
                    return Err(format!("Проверьте папку и черновики · {path}"));
                }
            }
            if let Some(name) = row.kept() {
                let other = Self::verified(&trees[to], row, to)?.ok_or("Нет второй версии")?;
                for v in &mut trees {
                    if drafts(v)?.contains(&hash(name.as_bytes())) {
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
            if digest(&stamp(dest, path)?) != digest(&row.copies[from]) {
                return Err(format!("Проверьте результат · {path}"));
            }
            Self::verified(&trees[from], row, from)?;
            next.pending.remove(path);
            if let Some(d) = digest(&row.copies[from]) {
                next.common.insert(path.clone(), d.clone());
            } else {
                next.common.remove(path);
            }
            completed += 1;
            after(completed)?;
        }
        if next != journal {
            preferences::store(&self.dir, &journal, &next)?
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
