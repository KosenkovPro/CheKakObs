//! Link lookup is separate from filesystem identity. Only indexed spellings
//! may leave this module, including when a link was typed with different case.
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    ops::{Deref, DerefMut},
    sync::{Arc, OnceLock},
};

/// Normalize only native separators. On Unix a literal backslash belongs
/// to the filename and must never manufacture a second vault path.
pub(crate) fn disk_relative(path: &std::path::Path) -> Option<String> {
    let name = path.to_str()?;
    #[cfg(unix)]
    if name.contains('\\') {
        return None;
    }
    Some(name.replace(std::path::MAIN_SEPARATOR, "/"))
}

pub(crate) fn key(name: &str) -> Cow<'_, str> {
    use unicode_normalization::UnicodeNormalization;
    // A link may have been typed on another OS or copied from a volume that
    // normalizes Unicode differently. Never use this spelling for file I/O.
    if name.is_ascii() {
        if name.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(name.to_ascii_lowercase())
        } else {
            Cow::Borrowed(name)
        }
    } else {
        Cow::Owned(
            name.nfc()
                .collect::<String>()
                .to_lowercase()
                .nfc()
                .collect(),
        )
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
                index
                    .paths
                    .entry(key(path).into_owned())
                    .and_modify(|p| *p = None)
                    .or_insert(Some(value));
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

// Navigation, graph construction and the move planner must agree about
// relative addresses, literal percent sequences and directory traversal.
impl IndexedPaths {
    pub(super) fn resolve_with(
        &self,
        from: &str,
        link: &str,
        short: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        if link.starts_with('#') && self.contains(from) {
            return Some(from.into());
        }
        let target = crate::references::path_part(link);
        if target.is_empty() {
            return None;
        }
        // Literal percent sequences in wiki names may also identify real files.
        self.resolve_path(from, target, &short).or_else(|| {
            if !target.contains('%') {
                return None;
            }
            let decoded = percent_encoding::percent_decode_str(target)
                .decode_utf8()
                .ok()?;
            if decoded == target {
                return None;
            }
            self.resolve_path(from, &decoded, &short)
        })
    }
    fn resolve_path(
        &self,
        from: &str,
        raw: &str,
        short: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let name = if raw.to_lowercase().ends_with(".md") {
            raw.to_owned()
        } else {
            format!("{raw}.md")
        };
        let mut dir = from.split('/').collect::<Vec<_>>();
        dir.pop();
        for part in name.split('/') {
            match part {
                ".." => {
                    dir.pop()?;
                }
                "." => {}
                s => dir.push(s),
            }
        }
        let local = dir.join("/");
        if let Some(path) = self.lookup(&local).or_else(|| self.lookup(&name)) {
            return Some(path);
        }
        if name.contains('/') {
            return None;
        }
        short(&name)
    }
    pub(super) fn indexed_file_with<E>(
        &self,
        canvases: &Self,
        from: &str,
        name: &str,
        require_dot: bool,
        short: impl Fn(&str) -> Option<std::result::Result<String, E>>,
    ) -> Option<std::result::Result<String, E>> {
        let find = |name: &str| {
            if require_dot && !name.contains('.') {
                return None;
            }
            self.locate_attachment(canvases, from, name, &short)
        };
        find(name).or_else(|| {
            if !name.contains('%') {
                return None;
            }
            let decoded = percent_encoding::percent_decode_str(name)
                .decode_utf8()
                .ok()?;
            (decoded != name).then(|| find(&decoded)).flatten()
        })
    }

    fn locate_attachment<E>(
        &self,
        canvases: &Self,
        from: &str,
        name: &str,
        short: impl Fn(&str) -> Option<std::result::Result<String, E>>,
    ) -> Option<std::result::Result<String, E>> {
        if name.contains([':', '\\', '\0']) || name.starts_with('/') {
            return None;
        }
        if name.contains('/') {
            let mut parts = from.split('/').collect::<Vec<_>>();
            parts.pop();
            for component in name.split('/') {
                match component {
                    ".." => {
                        parts.pop()?;
                    }
                    "." => {}
                    _ => parts.push(component),
                }
            }
            let local = parts.join("/");
            let indexed = |path: &str| self.lookup(path).or_else(|| canvases.lookup(path));
            return indexed(&local).or_else(|| indexed(name)).map(Ok);
        }
        short(name)
    }
}
