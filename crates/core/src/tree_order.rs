use super::Vault;
use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TreeOrder {
    #[default]
    Name,
    Reverse,
    ModifiedNewest,
    ModifiedOldest,
    CreatedNewest,
    CreatedOldest,
}

/// Optional timestamps describe the filesystem entry without reading file contents.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerMetadata {
    pub bytes: Option<u64>,
    pub created_ms: Option<i64>,
    pub modified_ms: Option<i64>,
}

impl ExplorerMetadata {
    pub fn lines(&self, lang: crate::UiLanguage) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(size) = self.bytes {
            lines.push(format!("{size} {}", lang.text("Б", "B")));
        }
        for (label, time) in [
            (lang.text("Создано", "Created"), self.created_ms),
            (lang.text("Изменено", "Modified"), self.modified_ms),
        ] {
            if let Some(t) = time.and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok()) {
                let local = t
                    .to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%Y-%m-%d %H:%M:%S")
                    .to_string();
                lines.push(format!("{label} · {local}"));
            }
        }
        lines
    }
}

impl TreeOrder {
    pub fn label_in(self, lang: crate::UiLanguage) -> &'static str {
        use crate::SearchOrder;
        match self {
            Self::Name => SearchOrder::Name,
            Self::Reverse => SearchOrder::NameDescending,
            Self::ModifiedNewest => SearchOrder::ModifiedNewest,
            Self::ModifiedOldest => SearchOrder::ModifiedOldest,
            Self::CreatedNewest => SearchOrder::CreatedNewest,
            Self::CreatedOldest => SearchOrder::CreatedOldest,
        }
        .label_in(lang)
    }
}

/// Selecting files never includes the folder rows themselves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FolderScope {
    Children,
    Subtree,
}

/// Compare decimal runs without parsing integers or allocating lowercase keys.
/// Defer leading-zero and case ties until the rest of the name is compared.
fn name_order(x: &str, y: &str) -> Ordering {
    let mut left = x.chars().flat_map(char::to_lowercase).peekable();
    let mut right = y.chars().flat_map(char::to_lowercase).peekable();
    let mut padding = Ordering::Equal;
    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (Some(a), Some(b)) if a.is_ascii_digit() && b.is_ascii_digit() => {
                let mut zeros = [0usize; 2];
                for (i, chars) in [&mut left, &mut right].into_iter().enumerate() {
                    while chars.next_if_eq(&'0').is_some() {
                        zeros[i] += 1;
                    }
                }
                padding = padding.then(zeros[0].cmp(&zeros[1]));
                let mut digits = Ordering::Equal;
                loop {
                    match (
                        left.next_if(char::is_ascii_digit),
                        right.next_if(char::is_ascii_digit),
                    ) {
                        (Some(a), Some(b)) => digits = digits.then(a.cmp(&b)),
                        (None, Some(_)) => return Ordering::Less,
                        (Some(_), None) => return Ordering::Greater,
                        (None, None) => break,
                    }
                }
                if !digits.is_eq() {
                    return digits;
                }
            }
            (None, None) => return padding.then_with(|| x.cmp(y)),
            (a, b) if a != b => return a.cmp(&b),
            _ => {
                left.next();
                right.next();
            }
        }
    }
}

/// A date watch belongs to one immutable tree snapshot. The owner checks
/// vault identity before using it. Hidden branches need no metadata lookups.
pub struct TreeDates {
    show_other_files: bool,
    folds: BTreeSet<String>,
    created: bool,
    times: Vec<Option<std::time::SystemTime>>,
}
impl TreeDates {
    pub fn changed(&self, v: &Vault) -> bool {
        let mut scan = super::index::Scan::default();
        !v.explorer_paths(&self.folds, self.show_other_files)
            .filter(|p| !p.ends_with('/'))
            .map(|p| scan.time(&v.root, p, self.created))
            .eq(self.times.iter().copied())
    }
}
impl Vault {
    pub fn is_other_file(&self, path: &str) -> bool {
        self.other_files.contains(path)
    }

    pub fn expand_explorer_path(
        &self,
        path: &str,
        folds: &mut BTreeSet<String>,
        show_other_files: bool,
    ) -> super::Result<()> {
        if show_other_files && self.other_files.contains(path) {
            for (i, _) in path.match_indices('/') {
                folds.remove(&path[..=i]);
            }
            return Ok(());
        }
        self.expand_tree_path(path, folds)
    }

    fn explorer_paths<'a>(
        &'a self,
        folds: &'a BTreeSet<String>,
        show_other_files: bool,
    ) -> impl Iterator<Item = &'a String> {
        let others = show_other_files
            .then_some(&self.other_files)
            .into_iter()
            .flatten();
        self.visible_paths(folds).chain(others.filter(move |path| {
            !path
                .match_indices('/')
                .any(|(i, _)| folds.contains(&path[..=i]))
        }))
    }

    pub fn explorer_folder_files(
        &self,
        folder: &str,
        notes_only: bool,
        show_other_files: bool,
    ) -> BTreeSet<String> {
        self.files_in_scope(folder, FolderScope::Children, notes_only, show_other_files)
    }

    pub fn files_in_scope(
        &self,
        folder: &str,
        scope: FolderScope,
        notes_only: bool,
        show_other_files: bool,
    ) -> BTreeSet<String> {
        let mut files = BTreeSet::new();
        if !folder.ends_with('/') || !self.folders.contains(folder) {
            return files;
        }
        let mut collect = |index: &BTreeSet<String>| {
            files.extend(
                index
                    .range(folder.to_owned()..)
                    .take_while(|path| path.starts_with(folder))
                    .filter(|path| {
                        scope == FolderScope::Subtree || !path[folder.len()..].contains('/')
                    })
                    .cloned(),
            );
        };
        collect(&self.paths);
        if !notes_only {
            collect(&self.assets);
            collect(&self.canvases);
            if show_other_files {
                collect(&self.other_files);
            }
        }
        files
    }

    /// Resolve a current explorer row for a native file-manager request.
    /// A copied absolute path or a previously indexed name is insufficient.
    pub fn explorer_target(&self, path: &str) -> super::Result<std::path::PathBuf> {
        self.explorer_entry(path).map(|(target, _)| target)
    }

    pub fn explorer_metadata(&self, path: &str) -> super::Result<ExplorerMetadata> {
        let (_, meta) = self.explorer_entry(path)?;
        let millis = |t: std::io::Result<std::time::SystemTime>| {
            t.ok()
                .and_then(|v| jiff::Timestamp::try_from(v).ok())
                .map(|v| v.as_millisecond())
        };
        Ok(ExplorerMetadata {
            bytes: meta.is_file().then_some(meta.len()),
            created_ms: millis(meta.created()),
            modified_ms: millis(meta.modified()),
        })
    }

    fn explorer_entry(&self, path: &str) -> super::Result<(std::path::PathBuf, std::fs::Metadata)> {
        let unavailable = "Объект изменился. Обновите дерево файлов";
        let mut last = None;
        let folder = self.folders.contains(path);
        if !(folder
            || self.other_files.contains(path)
            || self.paths.contains(path)
            || self.canvases.contains(path)
            || self.assets.contains(path))
            || folder != path.ends_with('/')
            || self.root.canonicalize().map_err(super::err)? != self.root
        {
            return Err(unavailable.into());
        }
        let mut target = self.root.clone();
        let name = path.strip_suffix('/').unwrap_or(path);
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            if part.is_empty()
                || part.starts_with('.')
                || part.contains(['\\', '\0'])
                || !matches!(
                    std::path::Path::new(part).components().next(),
                    Some(std::path::Component::Normal(_))
                )
            {
                return Err(unavailable.into());
            }
            target.push(part);
            let meta = target.symlink_metadata().map_err(super::err)?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const REPARSE_POINT: u32 = 0x400;
                if meta.file_attributes() & REPARSE_POINT != 0 {
                    return Err(unavailable.into());
                }
            }
            if folder || parts.peek().is_some() {
                if !meta.is_dir() {
                    return Err(unavailable.into());
                }
            } else if !meta.is_file() {
                return Err(unavailable.into());
            }
            last = Some(meta);
        }
        if !target.starts_with(&self.root) || target.canonicalize().map_err(super::err)? != target {
            return Err(unavailable.into());
        }
        Ok((target, last.ok_or(unavailable)?))
    }

    /// Anchor to the exact folder even when the remaining search ignores case.
    pub fn folder_query(&self, folder: &str) -> Option<String> {
        if !self.folders.contains(folder) || folder.contains(['\n', '\r']) {
            return None;
        }
        let prefix = regex::escape(folder).replace('/', r"\/");
        Some(format!(r"path:/\A(?-i:{prefix})/ "))
    }

    /// Render indexed paths from this snapshot. No filesystem access is
    /// needed to copy text, and a clipboard path never authorizes a file open.
    pub fn tree_absolute_path(&self, path: &str) -> Option<String> {
        if !(self.folders.contains(path)
            || self.other_files.contains(path)
            || self.paths.contains(path)
            || self.assets.contains(path)
            || self.canvases.contains(path)
            || self.bases.contains(path))
        {
            return None;
        }
        let mut full = self.root.clone();
        for part in path.trim_end_matches('/').split('/') {
            if part.is_empty() || part == "." || part == ".." {
                return None;
            }
            full.push(part);
        }
        if !full.starts_with(&self.root) || !full.is_absolute() {
            return None;
        }
        let text = full.to_str()?;
        if text.contains(['\n', '\r']) {
            return None;
        }
        #[cfg(windows)]
        {
            if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
                return Some(format!(r"\\{unc}"));
            }
            Some(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
        }
        #[cfg(not(windows))]
        Some(text.to_owned())
    }

    pub fn all_folder_paths(&self) -> &BTreeSet<String> {
        &self.folders
    }

    pub fn ordered_tree(
        &self,
        folds: &BTreeSet<String>,
        order: TreeOrder,
        cancelled: impl Fn() -> bool,
    ) -> Vec<String> {
        self.tree_with_dates(folds, order, cancelled).0
    }

    pub fn tree_with_dates(
        &self,
        folds: &BTreeSet<String>,
        order: TreeOrder,
        cancelled: impl Fn() -> bool,
    ) -> (Vec<String>, Option<TreeDates>) {
        self.explorer_with_dates(folds, order, false, cancelled)
    }

    pub fn explorer_with_dates(
        &self,
        folds: &BTreeSet<String>,
        order: TreeOrder,
        show_other_files: bool,
        cancelled: impl Fn() -> bool,
    ) -> (Vec<String>, Option<TreeDates>) {
        use TreeOrder::*;
        let dates = !matches!(order, Name | Reverse);
        let created = matches!(order, CreatedNewest | CreatedOldest);
        let newest = matches!(order, CreatedNewest | ModifiedNewest);
        let mut scan = super::index::Scan::default();
        let mut times = HashMap::new();
        let mut watch = dates.then(|| TreeDates {
            show_other_files,
            folds: folds.clone(),
            created,
            times: Vec::new(),
        });
        // Store only decomposed component keys. Each visible ancestor
        // also has its own row. Never change paths used for file access.
        use unicode_normalization::{UnicodeNormalization, is_nfc};
        let mut normalized = HashMap::new();
        let mut paths = Vec::new();
        for path in self.explorer_paths(folds, show_other_files) {
            if cancelled() {
                return (Vec::new(), None);
            }
            if let Some(watch) = &mut watch
                && !path.ends_with('/')
            {
                let stamp = scan.time(&self.root, path, created);
                watch.times.push(stamp);
                if let Some(time) = stamp {
                    times.insert(path.as_str(), time);
                }
            }
            if let Some(part) = path.trim_end_matches('/').rsplit('/').next()
                && !part.is_ascii()
                && !is_nfc(part)
            {
                normalized
                    .entry(part)
                    .or_insert_with(|| part.nfc().collect::<String>());
            }
            paths.push(path.as_str());
        }
        drop(scan);
        // Compare siblings at the first differing component. A folder's
        // descendants always travel with it, even when sorting newest first.
        paths.sort_unstable_by(|a, b| {
            let mut left = a.split('/').peekable();
            let mut right = b.split('/').peekable();
            loop {
                let (Some(x), Some(y)) = (left.next(), right.next()) else {
                    return a.len().cmp(&b.len());
                };
                if x == y {
                    continue;
                }
                if x.is_empty() || y.is_empty() {
                    return x.cmp(y);
                }
                let folder = left.peek().is_some();
                let other = right.peek().is_some();
                if folder != other {
                    return other.cmp(&folder);
                }
                if !folder && dates {
                    let by_time = match (times.get(a), times.get(b)) {
                        (Some(t), Some(u)) => {
                            if newest {
                                u.cmp(t)
                            } else {
                                t.cmp(u)
                            }
                        }
                        (None, Some(_)) => Ordering::Greater,
                        (Some(_), None) => Ordering::Less,
                        _ => Ordering::Equal,
                    };
                    if !by_time.is_eq() {
                        return by_time;
                    }
                }
                let name = if normalized.is_empty() {
                    name_order(x, y)
                } else {
                    let nx = normalized.get(x).map(String::as_str).unwrap_or(x);
                    let ny = normalized.get(y).map(String::as_str).unwrap_or(y);
                    name_order(nx, ny).then_with(|| x.cmp(y))
                };
                return if order == Reverse {
                    name.reverse()
                } else {
                    name
                };
            }
        });
        (paths.into_iter().map(str::to_owned).collect(), watch)
    }
}

#[test]
fn explorer_details_are_read_only_and_bound_to_indexed_rows() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Папка");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("A.md");
    let bytes = b"\xef\xbb\xbf# A\r\n";
    std::fs::write(&path, bytes).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let row = "Папка/A.md";
    let info = vault.explorer_metadata(row).unwrap();
    assert_eq!(info.bytes, Some(bytes.len() as u64));
    assert_eq!(vault.explorer_metadata("Папка/").unwrap().bytes, None);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(vault.explorer_metadata("Папка/../Папка/A.md").is_err());
    std::fs::rename(&path, folder.join("B.md")).unwrap();
    assert!(vault.explorer_metadata(row).is_err());
    assert!(vault.explorer_metadata("Папка/B.md").is_err());
}
