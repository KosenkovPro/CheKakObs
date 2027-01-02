use super::*;
mod stage;
use stage::CopyStage;

pub struct TreeCopyPlan {
    root: PathBuf,
    sources: Vec<String>,
    prefix: String,
    destination: String,
    snapshot: Snapshot,
    revision: String,
    bytes: u64,
    files: usize,
}

fn inventory(v: &Vault, roots: &[String], cancelled: &dyn Fn() -> bool) -> Result<(Snapshot, u64)> {
    let mut snapshot = Snapshot::new();
    let mut bytes = 0u64;
    for root in roots {
        let files = v.snapshot_with(
            root,
            |p| {
                let f = access::pinned_copy(p)?;
                bytes = bytes
                    .checked_add(f.metadata().map_err(err)?.len())
                    .ok_or("Слишком большой объём")?;
                Ok(f)
            },
            cancelled,
        )?;
        for (tail, digest) in files {
            snapshot.insert(format!("{root}{tail}"), digest);
        }
    }
    Ok((snapshot, bytes))
}

fn parent(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    path.rfind('/').map_or("", |n| &path[..=n])
}

pub(super) fn reserved(v: &Vault, cancelled: &dyn Fn() -> bool) -> Result<BTreeSet<String>> {
    let drafts = v.draft_listing(cancelled)?;
    if drafts.skipped != 0 {
        return Err("Не удалось проверить все черновики".into());
    }
    Ok(v.missing
        .iter()
        .chain(drafts.entries.iter().map(|d| &d.path))
        .map(|p| crate::pair::path_key(p))
        .collect())
}

fn occupied(names: &BTreeSet<String>, dest: &str) -> bool {
    let key = crate::pair::path_key(&format!("{dest}/"));
    names
        .range(key.clone()..)
        .next()
        .is_some_and(|s| s.starts_with(&key))
}

impl TreeCopyPlan {
    pub fn review(
        v: &Vault,
        paths: &BTreeSet<String>,
        lang: UiLanguage,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        let mut sources = Vec::new();
        for path in paths {
            v.validate_entry_path(path.strip_suffix('/').unwrap_or(path))?;
            if !sources
                .last()
                .is_some_and(|p: &String| p.ends_with('/') && path.starts_with(p))
            {
                sources.push(path.clone());
            }
        }
        let first = sources.first().ok_or("Нет выделения")?;
        let mut folder = parent(first);
        let (prefix, stem) = if sources.len() == 1 {
            if !v.folders.contains(first) {
                return Err("Выберите папку или несколько объектов".into());
            }
            (
                first.clone(),
                format!(
                    "{} — {}",
                    first.trim_end_matches('/'),
                    lang.text("копия", "copy")
                ),
            )
        } else {
            for path in &sources {
                while !path.starts_with(folder) {
                    folder = parent(folder);
                }
            }
            (
                folder.to_owned(),
                format!("{folder}{}", lang.text("Копия", "Copy")),
            )
        };
        let names = reserved(v, &cancelled)?;
        let mut free = None;
        for i in 1..=10000 {
            let name = format!("{stem} {i}");
            if !v.entry_destination(&name)?.try_exists().map_err(err)? && !occupied(&names, &name) {
                free = Some(name);
                break;
            }
        }
        let destination = free.ok_or("Нет свободного имени папки")?;
        let (snapshot, bytes) = inventory(v, &sources, &cancelled)?;
        let revision = v.revision(&destination, &serde_json::to_vec(&snapshot).map_err(err)?);
        let plan = Self {
            root: v.root.clone(),
            sources,
            prefix,
            destination,
            files: snapshot.values().filter(|s| !s.is_empty()).count(),
            snapshot,
            revision,
            bytes,
        };
        plan.check_names(v, &cancelled)?;
        Ok(plan)
    }

    fn check_names(&self, v: &Vault, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let reservations = reserved(v, cancelled)?;
        if occupied(&reservations, &self.destination) {
            return Err("Папка зарезервирована для восстановления".into());
        }
        for (original, relative, digest) in self.entries() {
            if cancelled() {
                return Err("Просмотр закрыт".into());
            }
            let path = format!("{}/{}", self.destination, relative);
            if path.len() > 4096
                || !path
                    .trim_end_matches('/')
                    .split('/')
                    .all(crate::new_vault::windows_name)
            {
                return Err(format!("Недопустимый путь Windows · {path}"));
            }
            if !digest.is_empty() && path.to_ascii_lowercase().ends_with(".md") {
                for file in [original, path.as_str()] {
                    if reservations.contains(&crate::pair::path_key(file))
                        || v.legacy_draft_exists(file)?
                    {
                        return Err(format!("Сначала проверьте черновик · {file}"));
                    }
                }
            }
        }
        Ok(())
    }
    pub fn destination(&self) -> &str {
        &self.destination
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn files(&self) -> usize {
        self.files
    }
    pub fn entries(&self) -> impl ExactSizeIterator<Item = (&str, &str, &str)> {
        self.snapshot
            .iter()
            .map(|(path, digest)| (path.as_str(), &path[self.prefix.len()..], digest.as_str()))
    }
    pub fn sources(&self) -> &[String] {
        &self.sources
    }

    pub fn commit(&self, v: &mut Vault) -> Result<String> {
        if v.root != self.root {
            return Err("Хранилище изменилось".into());
        }
        let dest = v.entry_destination(&self.destination)?;
        let prefix = format!("{}/", self.destination);
        if dest.try_exists().map_err(err)? || v.missing.iter().any(|p| p.starts_with(&prefix)) {
            return Err("Имя копии занято".into());
        }
        let mut stage = CopyStage::new(dest.parent().ok_or("Нет папки")?)?;
        let mut held = Vec::new();
        let mut expected = std::collections::BTreeMap::new();
        for (path, digest) in &self.snapshot {
            let tail = path
                .strip_prefix(&self.prefix)
                .ok_or("Изменился путь")?
                .trim_end_matches('/');
            if tail.is_empty() {
                continue;
            }
            v.validate_entry_path(&format!("{prefix}{tail}"))?;
            let out = stage.path().join(tail);
            let dir = if digest.is_empty() {
                out.as_path()
            } else {
                out.parent().ok_or("Нет папки")?
            };
            for ancestor in dir
                .ancestors()
                .take_while(|p| *p != stage.path())
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                if expected.insert(ancestor.to_owned(), None).is_none() {
                    stage.create_directory(ancestor)?;
                }
                if ancestor.canonicalize().map_err(err)? != ancestor {
                    return Err("Изменилась папка копии".into());
                }
            }
            if digest.is_empty() {
                continue;
            }
            expected.insert(out.clone(), Some((path, digest)));
            let mut input = access::pinned_copy(&v.canonical_file(path)?)?;
            stage.copy(&out, &mut input, digest)?;
            held.push(input);
        }
        if inventory(v, &self.sources, &|| false)?.0 != self.snapshot {
            return Err("Состав или содержимое выделения изменились".into());
        }
        for item in walkdir::WalkDir::new(stage.path())
            .follow_root_links(false)
            .min_depth(1)
        {
            let item = item.map_err(err)?;
            let entry = expected
                .remove(item.path())
                .ok_or("Состав копии изменился")?;
            if item.path_is_symlink()
                || item.file_type().is_dir() != entry.is_none()
                || item.path().canonicalize().map_err(err)? != item.path()
            {
                return Err("Состав копии изменился".into());
            }
            if let Some((path, digest)) = entry
                && !stage.matches(item.path(), digest)?
            {
                return Err(format!("Содержимое изменилось · {path}"));
            }
        }
        if !expected.is_empty() || v.entry_destination(&self.destination)? != dest {
            return Err("Папка изменилась".into());
        }
        self.check_names(v, &|| false)?;
        stage.publish(&dest)?;
        v.refresh_move()
            .map_err(|e| format!("Копия создана · {prefix} · обновите дерево · {e}"))?;
        Ok(prefix)
    }
}

impl Vault {
    pub(crate) fn check_folder_reservations(
        &self,
        name: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<()> {
        if occupied(&reserved(self, cancel)?, name.trim_end_matches('/')) {
            return Err("В папке есть черновики или отсутствующие заметки".into());
        }
        Ok(())
    }

    pub(crate) fn check_restored_folder(&self, name: &str, files: &Snapshot) -> Result<()> {
        self.check_folder_reservations(name, &|| false)?;
        for (tail, digest) in files {
            if !digest.is_empty() && tail.to_ascii_lowercase().ends_with(".md") {
                let path = format!("{name}/{tail}");
                if self.legacy_draft_exists(&path)? {
                    return Err(format!("Сначала проверьте архивный черновик · {path}"));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn copy_trashed_folder(
        &self,
        root: &Path,
        name: &str,
        files: &Snapshot,
        confirm: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let dest = self.entry_destination(name)?;
        let mut stage = CopyStage::new(dest.parent().ok_or("Нет папки")?)?;
        for (tail, digest) in files {
            if tail.is_empty() {
                continue;
            }
            let relative = tail.trim_end_matches('/');
            self.validate_entry_path(&format!("{name}/{relative}"))?;
            let out = stage.path().join(relative);
            if out
                .parent()
                .ok_or("Нет папки")?
                .canonicalize()
                .map_err(err)?
                != out.parent().unwrap()
            {
                return Err("Изменился путь копии".into());
            }
            if digest.is_empty() {
                stage.create_directory(&out)?;
            } else {
                let mut file = access::pinned_copy(&root.join(relative))?;
                stage.copy(&out, &mut file, digest)?;
            }
        }
        let mut remaining = files.clone();
        for entry in walkdir::WalkDir::new(stage.path()).follow_root_links(false) {
            let entry = entry.map_err(err)?;
            let path = entry.path();
            let mut relative =
                crate::file_paths::disk_relative(path.strip_prefix(stage.path()).map_err(err)?)
                    .ok_or("Имя файла")?;
            if entry.file_type().is_dir() && !relative.is_empty() {
                relative.push('/');
            }
            let digest = remaining
                .remove(&relative)
                .ok_or("Состав копии изменился")?;
            if entry.path_is_symlink()
                || path.canonicalize().map_err(err)? != path
                || (digest.is_empty() && !access::plain_directory(path)?)
                || (!digest.is_empty()
                    && (!entry.file_type().is_file() || !stage.matches(path, &digest)?))
            {
                return Err("Копия папки изменилась".into());
            }
        }
        self.check_folder_reservations(name, &|| false)?;
        if !remaining.is_empty() || self.entry_destination(name)? != dest {
            return Err("Состав копии изменился".into());
        }
        confirm()?;
        self.check_restored_folder(name, files)?;
        stage.publish(&dest)
    }
}
