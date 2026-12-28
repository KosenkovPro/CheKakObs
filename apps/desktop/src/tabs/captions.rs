use super::*;
use std::collections::HashMap;

/// Same path in multiple groups is one document. Distinct paths with the
/// same filename need enough parent components to tell them apart, even
/// when one document is not currently visible in a narrow stack.
#[derive(Default)]
pub(crate) struct Captions {
    paths: Vec<String>,
    qualified: HashMap<String, String>,
}

impl Captions {
    fn from_paths(paths: Vec<String>) -> Self {
        let mut files = paths.iter().map(String::as_str).collect::<Vec<_>>();
        files.sort_unstable_by(|a, b| a.rsplit('/').cmp(b.rsplit('/')));
        files.dedup();
        let mut qualified = HashMap::new();
        // In reversed component order, only the immediate neighbours can
        // have a longer common suffix than any other entry in the list.
        let mut left = 0;
        for (i, &path) in files.iter().enumerate() {
            let right = files.get(i + 1).map_or(0, |next| {
                path.rsplit('/')
                    .zip(next.rsplit('/'))
                    .take_while(|(a, b)| a == b)
                    .count()
            });
            let common = left.max(right);
            left = right;
            if common == 0 {
                continue;
            }
            let start = path
                .rmatch_indices('/')
                .nth(common)
                .map(|(i, _)| i + 1)
                .unwrap_or(0);
            let name = if path.split('/').count() == common {
                format!("/{path}")
            } else {
                path[start..].to_owned()
            };
            qualified.insert(path.to_owned(), name);
        }
        Self { paths, qualified }
    }

    pub(crate) fn full<'a>(&'a self, path: &'a str) -> &'a str {
        self.qualified
            .get(path)
            .map(String::as_str)
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path))
    }

    pub(crate) fn title<'a>(&'a self, path: &'a str) -> &'a str {
        let title = self.full(path);
        title.strip_suffix(".md").unwrap_or(title)
    }

    pub(crate) fn stem<'a>(&'a self, path: &'a str) -> &'a str {
        let title = self.full(path);
        title
            .rsplit_once('.')
            .filter(|(_, ext)| !ext.contains('/'))
            .map_or(title, |(stem, _)| stem)
    }
}

impl Desk {
    pub(crate) fn tab_captions(&self) -> Arc<Captions> {
        let notes = self.tabs.iter().map(|t| t.n.path.as_str());
        let files = self
            .boards
            .iter()
            .map(|t| t.path.as_str())
            .chain(self.bases.iter().map(|t| t.path.as_str()))
            .chain(self.pdf.tabs.iter().map(|t| t.path.as_str()));
        let splits = self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
            .flat_map(|p| p.state.file_slots.iter().map(|(path, _)| path.as_str()));
        let paths = notes.chain(files).chain(splits);
        let cached = &self.labels.captions;
        if paths.clone().eq(cached.paths.iter().map(String::as_str)) {
            return cached.clone();
        }
        Arc::new(Captions::from_paths(paths.map(str::to_owned).collect()))
    }
}
