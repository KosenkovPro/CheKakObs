//! Link lookup is separate from filesystem identity. Only indexed spellings
//! may leave this module, including when a link was typed with different case.
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    ops::{Deref, DerefMut},
    sync::{Arc, OnceLock},
};

pub(crate) fn key(name: &str) -> Cow<'_, str> {
    if cfg!(windows) {
        Cow::Owned(name.to_lowercase())
    } else {
        Cow::Borrowed(name)
    }
}

#[derive(Default)]
pub(super) struct Lookup {
    names: HashMap<String, Vec<Arc<str>>>,
    // None means there is more than one spelling in a case-sensitive directory.
    paths: HashMap<String, Option<Arc<str>>>,
}

#[derive(Clone, Default)]
pub(super) struct IndexedPaths {
    paths: Arc<BTreeSet<String>>,
    // Clones made before the first link lookup share the same initialization.
    lookup: Arc<OnceLock<Arc<Lookup>>>,
}

impl IndexedPaths {
    pub(super) fn index(&self) -> &Arc<Lookup> {
        self.lookup.get_or_init(|| {
            let mut index = Lookup::default();
            for path in self.paths.iter() {
                let name = path.rsplit('/').next().unwrap();
                let value = Arc::<str>::from(path.as_str());
                index
                    .names
                    .entry(key(name).into_owned())
                    .or_default()
                    .push(value.clone());
                if cfg!(windows) {
                    index
                        .paths
                        .entry(key(path).into_owned())
                        .and_modify(|p| *p = None)
                        .or_insert(Some(value));
                }
            }
            Arc::new(index)
        })
    }

    pub(super) fn candidates(&self, name: &str) -> &[Arc<str>] {
        self.index().candidates(name)
    }

    pub(super) fn lookup(&self, path: &str) -> Option<String> {
        if let Some(exact) = self.paths.get(path) {
            return Some(exact.clone());
        }
        if !cfg!(windows) {
            return None;
        }
        self.index().alternate(path).map(str::to_owned)
    }
}

impl Lookup {
    pub(super) fn candidates(&self, name: &str) -> &[Arc<str>] {
        self.names
            .get(key(name).as_ref())
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn alternate(&self, path: &str) -> Option<&str> {
        self.paths.get(key(path).as_ref())?.as_deref()
    }

    pub(super) fn short(&self, name: &str) -> Option<&str> {
        let options = self.candidates(name);
        let selected = options
            .iter()
            .find(|p| p.rsplit('/').next() == Some(name))
            .or_else(|| options.first())?;
        Some(selected.as_ref())
    }
}

impl From<BTreeSet<String>> for IndexedPaths {
    fn from(paths: BTreeSet<String>) -> Self {
        Self {
            paths: Arc::new(paths),
            lookup: Arc::default(),
        }
    }
}

impl Deref for IndexedPaths {
    type Target = BTreeSet<String>;
    fn deref(&self) -> &Self::Target {
        &self.paths
    }
}

impl DerefMut for IndexedPaths {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // Includes projected changes for rename and sync, not just disk rescans.
        if let Some(cache) = Arc::get_mut(&mut self.lookup) {
            cache.take();
        } else {
            self.lookup = Arc::default();
        }
        Arc::make_mut(&mut self.paths)
    }
}

impl PartialEq for IndexedPaths {
    fn eq(&self, other: &Self) -> bool {
        self.paths == other.paths
    }
}

impl<'a> IntoIterator for &'a IndexedPaths {
    type Item = &'a String;
    type IntoIter = std::collections::btree_set::Iter<'a, String>;
    fn into_iter(self) -> Self::IntoIter {
        self.paths.iter()
    }
}

impl IntoIterator for IndexedPaths {
    type Item = String;
    type IntoIter = std::collections::btree_set::IntoIter<String>;
    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.paths).into_iter()
    }
}
