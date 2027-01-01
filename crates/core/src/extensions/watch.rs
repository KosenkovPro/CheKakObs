//! Convert OS notifications to vault-relative changes. No document reads.
//! A destination is checked component by component before it can enter the
//! journal. A vanished source must already belong to the visible index.
use super::Event;
use crate::Vault;
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

pub struct Scope {
    root: PathBuf,
    known: BTreeSet<String>,
}

pub struct Change {
    pub event: Event,
    pub path: String,
    pub previous: Option<String>,
}

impl Vault {
    pub fn extension_watch(&self) -> Scope {
        Scope {
            root: self.root.clone(),
            known: self
                .paths
                .iter()
                .chain(&self.canvases)
                .chain(&self.assets)
                .chain(&self.other_files)
                .chain(&self.folders)
                .cloned()
                .collect(),
        }
    }
}

impl Scope {
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn relative(&self, absolute: &Path) -> Option<String> {
        let relative = absolute.strip_prefix(&self.root).ok()?;
        let text = relative.to_str()?;
        if text.is_empty()
            || text.len() > 4096
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return None;
        }
        let name = crate::file_paths::disk_relative(relative)?;
        if name.split('/').any(|s| {
            s.starts_with('.') || s.is_empty() || s.ends_with(['.', ' ']) || s.contains(':')
        }) || name.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')
        }) {
            return None;
        }
        Some(name)
    }

    fn destination(&self, absolute: &Path) -> Option<String> {
        let mut name = self.relative(absolute)?;
        let mut path = self.root.clone();
        let mut directory = false;
        for part in name.split('/') {
            path.push(part);
            let meta = path.symlink_metadata().ok()?;
            if !meta.is_dir() && !meta.is_file() {
                return None;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return None;
                }
            }
            directory = meta.is_dir();
        }
        if path.canonicalize().ok()? != path {
            return None;
        }
        if directory {
            name.push('/');
        }
        Some(name)
    }

    fn forget(&mut self, source: &Path) -> Option<String> {
        let mut name = self.relative(source)?;
        if self.known.remove(&name) {
            return Some(name);
        }
        name.push('/');
        self.known.remove(&name).then_some(name)
    }

    fn relocate_children(&mut self, old: &str, new: Option<&str>) {
        if !old.ends_with('/') {
            return;
        }
        let children = self
            .known
            .range(old.to_owned()..)
            .take_while(|p| p.starts_with(old))
            .cloned()
            .collect::<Vec<_>>();
        for child in children {
            self.known.remove(&child);
            if let Some(prefix) = new {
                self.known
                    .insert(format!("{prefix}{}", &child[old.len()..]));
            }
        }
    }

    pub fn remove(&mut self, source: &Path) -> Option<Change> {
        let path = self.forget(source)?;
        self.relocate_children(&path, None);
        Some(Change {
            event: Event::VaultDelete,
            path,
            previous: None,
        })
    }

    pub fn write(&mut self, target: &Path, created: bool) -> Option<Change> {
        let path = self.destination(target)?;
        let fresh = self.known.insert(path.clone());
        if path.ends_with('/') && !(created && fresh) {
            return None;
        }
        let event = if created && fresh {
            Event::VaultCreate
        } else {
            Event::VaultModify
        };
        Some(Change {
            event,
            path,
            previous: None,
        })
    }

    pub fn rename(&mut self, source: &Path, target: &Path) -> Option<Change> {
        let Some(path) = self.destination(target) else {
            return self.remove(source);
        };
        let previous = self.forget(source);
        let fresh = self.known.insert(path.clone());
        if let Some(old) = previous {
            self.relocate_children(&old, Some(&path));
            Some(Change {
                event: Event::VaultRename,
                path,
                previous: Some(old),
            })
        } else {
            // An atomic replacement moves a temporary hidden file over a
            // known destination. The temporary path is never emitted.
            let event = if fresh {
                Event::VaultCreate
            } else {
                Event::VaultModify
            };
            Some(Change {
                event,
                path,
                previous: None,
            })
        }
    }
}
