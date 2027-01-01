//! Compare the actual installation tree against the package inventory.
use super::notices::component;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
type Check<T> = Result<T, &'static str>;

#[derive(Default)]
pub(super) struct Contents {
    pub directories: usize,
    pub files: usize,
    pub extra_files: usize,
    pub extra_dirs: usize,
    pub extra_binaries: usize,
    pub complete: bool,
}

impl Contents {
    pub fn state(&self) -> Value {
        json!({"complete":self.complete,"directories":self.directories,"files":self.files,
            "extraFiles":self.extra_files,"extraDirectories":self.extra_dirs,
            "extraBinaries":self.extra_binaries})
    }
}

// Enumerate only the expected directories, pinned without following
// links. Neither open nor disclose the names of unrelated files.
#[derive(Default)]
pub(super) struct Folder<'a> {
    pub(super) children: BTreeMap<&'a str, Folder<'a>>,
    pub(super) files: BTreeSet<&'a str>,
}

impl<'a> Folder<'a> {
    pub(super) fn insert(&mut self, path: &'a str, budget: &mut usize) -> Check<()> {
        let mut current = self;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if !component(part) || current.files.contains(part) {
                return Err("invalid");
            }
            if parts.peek().is_none() {
                if current.children.contains_key(part) {
                    return Err("invalid");
                }
                current.files.insert(part);
                return Ok(());
            }
            if !current.children.contains_key(part) {
                *budget = budget.checked_sub(1).ok_or("size")?;
            }
            current = current.children.entry(part).or_default();
        }
        Err("invalid")
    }
}

impl Contents {
    pub(super) fn finish(&mut self) -> Check<()> {
        self.complete = true;
        if self.extra_files > 0 || self.extra_dirs > 0 {
            Err("contents")
        } else {
            Ok(())
        }
    }
}
