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
    folds: BTreeSet<String>,
    created: bool,
    times: Vec<Option<std::time::SystemTime>>,
}
impl TreeDates {
    pub fn changed(&self, v: &Vault) -> bool {
        let mut scan = super::index::Scan::default();
        !v.visible_paths(&self.folds)
            .filter(|p| !p.ends_with('/'))
            .map(|p| scan.time(&v.root, p, self.created))
            .eq(self.times.iter().copied())
    }
}
impl Vault {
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
            return Some(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned());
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
        use TreeOrder::*;
        let dates = !matches!(order, Name | Reverse);
        let created = matches!(order, CreatedNewest | CreatedOldest);
        let newest = matches!(order, CreatedNewest | ModifiedNewest);
        let mut scan = super::index::Scan::default();
        let mut times = HashMap::new();
        let mut watch = dates.then(|| TreeDates {
            folds: folds.clone(),
            created,
            times: Vec::new(),
        });
        let mut paths = Vec::new();
        for path in self.visible_paths(folds) {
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
                let name = name_order(x, y);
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
