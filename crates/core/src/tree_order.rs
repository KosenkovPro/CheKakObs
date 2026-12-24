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
                let name = x
                    .chars()
                    .flat_map(char::to_lowercase)
                    .cmp(y.chars().flat_map(char::to_lowercase))
                    .then_with(|| x.cmp(y));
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
