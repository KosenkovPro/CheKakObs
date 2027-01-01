use super::*;
mod rename;
pub use rename::{CanvasReview, RenamePlan, nested_name};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

pub(crate) struct Tag {
    pub name: String,
    pub span: Range<usize>,
}

fn valid(name: &str) -> bool {
    static NAME: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[\pL\pM\pN\p{So}\p{Sk}\x{200D}_/-]+$").unwrap());
    name.len() <= 1024
        && NAME.is_match(name)
        && name.chars().any(|c| !c.is_numeric() && c != '/')
        && !name.split('/').any(str::is_empty)
}

pub fn tag_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag")
}

fn tag_name(value: &str) -> Option<&str> {
    let value = value.trim();
    let name = value.strip_prefix('#').unwrap_or(value);
    valid(name).then_some(name)
}

/// Same normalized spelling used for indexing YAML, without a leading hash.
pub fn property_tag<'a>(key: &str, value: &'a str) -> Option<&'a str> {
    if !tag_key(key) {
        return None;
    }
    tag_name(value)
}

pub(crate) fn occurrences(text: &str) -> Vec<Tag> {
    visible_tags(text, &references::mask_code(text))
}
pub(super) fn visible_tags(text: &str, visible: &str) -> Vec<Tag> {
    let mut found = Vec::new();
    let body = properties::body(text);
    let offset = text.len() - body.len();
    if offset > 0 {
        let mut add = |value: &str, span: Range<usize>| {
            if let Some(name) = tag_name(value) {
                found.push(Tag {
                    name: name.to_string(),
                    span,
                });
            }
        };
        if let Ok(fields) = properties::fields(text) {
            for field in fields.into_iter().filter(|f| tag_key(&f.key)) {
                for item in field.values {
                    add(&item.text, item.span);
                }
            }
        } else if let Some(fields) = properties::located_fields(text) {
            for field in fields.into_iter().filter(|f| tag_key(&f.name)) {
                for item in field.scalars {
                    if item.direct
                        && let Some(s) = item.text
                    {
                        add(&s, item.span);
                    }
                }
            }
        }
    }
    inline_tags(body, &visible[offset..], offset, &mut found);
    found
}

pub(super) fn inline_tags(body: &str, visible: &str, offset: usize, found: &mut Vec<Tag>) {
    if !visible.contains('#') {
        return;
    }
    let comments = crate::delimiters::comments(visible, 0);
    static TOKEN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?s)<!--.*?-->|\[\[[^\]\n]*\]\]|\]\([^\n)]*\)|(?:^|[\s(\[{>])(?P<tag>#[\pL\pM\pN\p{So}\p{Sk}\x{200D}_/-]+)"
    ).unwrap()
    });
    for cap in TOKEN.captures_iter(visible) {
        let Some(m) = cap.name("tag") else { continue };
        let next = comments.partition_point(|range| range.end <= m.start());
        if comments
            .get(next)
            .is_some_and(|range| range.start < m.end())
        {
            continue;
        }
        let name = &m.as_str()[1..];
        if valid(name) && body.get(m.range()) == Some(m.as_str()) {
            found.push(Tag {
                name: name.into(),
                span: offset + m.start()..offset + m.end(),
            });
        }
    }
}

pub(crate) fn matches(name: &str, term: &str) -> bool {
    name == term
        || name
            .strip_prefix(term)
            .is_some_and(|tail| tail.starts_with('/'))
}

#[derive(Default)]
pub struct Catalog {
    pub skipped: usize,
    exclusions: Arc<crate::Exclusions>,
    entries: BTreeMap<String, Entry>,
    documents: BTreeMap<Arc<str>, NoteTags>,
}
#[derive(Default)]
struct Entry {
    sources: BTreeSet<Arc<str>>,
    own: usize,
    branches: usize,
}
pub struct Row {
    pub key: String,
    pub name: String,
    pub count: usize,
    pub direct_count: usize,
    pub branch_count: usize,
    pub branch: bool,
    pub depth: usize,
}
#[derive(Default, PartialEq, Eq)]
pub struct NoteTags(BTreeMap<String, (String, bool, bool)>);
impl NoteTags {
    /// A parent introduced only by a nested tag is not a literal completion.
    pub(crate) fn direct_names(self) -> Vec<String> {
        self.0
            .into_values()
            .filter_map(|(name, direct, _)| direct.then_some(name))
            .collect()
    }

    /// Match an indexed tag without the leading hash, optionally including descendants.
    pub fn contains(&self, name: &str, descendants: bool) -> bool {
        self.0
            .get(&name.to_lowercase())
            .is_some_and(|(_, direct, nested)| *direct || (descendants && *nested))
    }

    pub fn parse(text: &str) -> Self {
        let mut names = Self::default();
        names.extend_text(text);
        names
    }

    pub(crate) fn extend_text(&mut self, text: &str) {
        for tag in occurrences(text) {
            let mut name = String::new();
            for component in tag.name.split('/') {
                if !name.is_empty() {
                    name.push('/');
                }
                name.push_str(component);
                let direct = name == tag.name;
                let entry = self
                    .0
                    .entry(name.to_lowercase())
                    .or_insert_with(|| (name.clone(), false, false));
                entry.1 |= direct;
                entry.2 |= !direct;
            }
        }
    }
}
impl Catalog {
    pub fn update(&mut self, path: &str, tags: NoteTags) -> bool {
        if self.exclusions.matches(path) {
            return false;
        }
        if self
            .documents
            .get(path)
            .map_or(tags.0.is_empty(), |previous| *previous == tags)
        {
            return false;
        }
        if let Some(old) = self.documents.remove(path) {
            for (key, (_, own, branch)) in old.0 {
                if let Some(entry) = self.entries.get_mut(&key) {
                    entry.sources.remove(path);
                    entry.own -= usize::from(own);
                    entry.branches -= usize::from(branch);
                    if entry.sources.is_empty() {
                        self.entries.remove(&key);
                    }
                }
            }
        }
        if tags.0.is_empty() {
            return true;
        }
        let path: Arc<str> = path.into();
        for (key, (_, own, branch)) in &tags.0 {
            let entry = self.entries.entry(key.clone()).or_default();
            entry.sources.insert(path.clone());
            entry.own += usize::from(*own);
            entry.branches += usize::from(*branch);
        }
        self.documents.insert(path, tags);
        true
    }
    pub fn branches(&self) -> BTreeSet<String> {
        self.entries
            .iter()
            .filter(|(_, e)| e.branches > 0)
            .map(|(k, _)| k.clone())
            .collect()
    }
    pub fn rows(&self, tree: bool, frequency: bool, collapsed: &BTreeSet<String>) -> Vec<Row> {
        self.filtered_rows(tree, frequency, false, collapsed, "")
    }

    /// Order siblings independently so a parent always precedes its children.
    pub fn filtered_rows(
        &self,
        tree: bool,
        frequency: bool,
        reverse: bool,
        collapsed: &BTreeSet<String>,
        query: &str,
    ) -> Vec<Row> {
        let term = query.trim().trim_start_matches('#').to_lowercase();
        let mut groups: BTreeMap<&str, Vec<Row>> = BTreeMap::new();
        // Full paths sort after their prefixes. Visiting children first lets
        // us retain exactly the ancestors of matches before allocating rows.
        for (key, entry) in self.entries.iter().rev() {
            let branch = tree && groups.contains_key(key.as_str());
            if (!tree && entry.own == 0) || (!branch && !term.is_empty() && !key.contains(&term)) {
                continue;
            }
            let parent = if tree {
                key.rsplit_once('/').map_or("", |(p, _)| p)
            } else {
                ""
            };
            // Match a fresh path-ordered scan after a rename or removal.
            let source = entry.sources.first().expect("nonempty tag entry");
            let label = &self.documents[source].0[key].0;
            groups.entry(parent).or_default().push(Row {
                key: key.clone(),
                name: label.clone(),
                branch,
                depth: if tree { key.matches('/').count() } else { 0 },
                count: if tree { entry.sources.len() } else { entry.own },
                direct_count: entry.own,
                branch_count: entry.sources.len(),
            });
        }
        let mut out = vec![];
        for rows in groups.values_mut() {
            // Preserve alphabetical tie-breaking for both count directions.
            if frequency || !reverse {
                rows.reverse();
            }
            if frequency {
                if reverse {
                    rows.sort_by_key(|r| r.count)
                } else {
                    rows.sort_by_key(|r| std::cmp::Reverse(r.count))
                }
            }
        }
        let mut stack = groups.remove("").unwrap_or_default();
        stack.reverse();
        while let Some(row) = stack.pop() {
            if row.branch
                && !collapsed.contains(&row.key)
                && let Some(rows) = groups.remove(row.key.as_str())
            {
                stack.extend(rows.into_iter().rev());
            }
            out.push(row);
        }
        out
    }
}
/// Bound to the same immutable Vault as the catalog. Entries follow the
/// vault's ordered path set, so a rescan always starts a new watch.
#[derive(Default)]
pub struct TagWatch {
    stamps: Vec<(Option<super::index::Stamp>, bool)>,
    exclusions: Arc<crate::Exclusions>,
}
pub struct TagDelta {
    next: TagWatch,
    changes: Vec<(String, NoteTags)>,
    skipped: usize,
}
impl TagDelta {
    pub fn apply(self, catalog: &mut Catalog) -> (TagWatch, bool) {
        let mut changed = catalog.skipped != self.skipped;
        catalog.skipped = self.skipped;
        for (path, tags) in self.changes {
            changed |= catalog.update(&path, tags);
        }
        (self.next, changed)
    }
}
impl TagWatch {
    pub fn refresh(&self, v: &Vault, cancel: impl Fn() -> bool) -> Option<TagDelta> {
        self.refresh_after_writes(v, &Default::default(), cancel)
    }

    pub fn refresh_after_writes(
        &self,
        v: &Vault,
        paths: &std::collections::BTreeSet<String>,
        cancel: impl Fn() -> bool,
    ) -> Option<TagDelta> {
        let mut scan = super::index::Scan::default();
        let mut next = Vec::with_capacity(self.stamps.len());
        let mut changes = Vec::new();
        let mut skipped = 0;
        for path in v.paths.iter().chain(&v.canvases) {
            if cancel() {
                return None;
            }
            if self.exclusions.matches(path) {
                continue;
            }
            let stamp = scan.stamp(&v.root, path);
            let failed = if stamp.is_some()
                && self.stamps.get(next.len()) == Some(&(stamp, false))
                && !paths.contains(path)
            {
                false
            } else {
                let tags = v.tags_for_file(path);
                let failed = tags.is_err();
                changes.push((path.clone(), tags.unwrap_or_default()));
                failed
            };
            skipped += usize::from(failed);
            next.push((stamp, failed));
        }
        Some(TagDelta {
            next: TagWatch {
                stamps: next,
                exclusions: self.exclusions.clone(),
            },
            changes,
            skipped,
        })
    }
}
impl Vault {
    pub(crate) fn tags_for_file(&self, path: &str) -> Result<NoteTags> {
        if self.is_board(path) {
            let board = self.board(path)?;
            return Ok(self.canvas_document(path, &board, true).canvas_tags());
        }
        let text = fs::read_to_string(self.checked(path)?).map_err(err)?;
        Ok(NoteTags::parse(
            &text.trim_start_matches('\u{feff}').replace("\r\n", "\n"),
        ))
    }
    pub fn tag_catalog(&self, cancel: impl Fn() -> bool) -> Option<Catalog> {
        self.scan_tag_catalog(false, Default::default(), cancel)
            .map(|(catalog, _)| catalog)
    }
    pub fn watched_tags(&self, cancel: impl Fn() -> bool) -> Option<(Catalog, TagWatch)> {
        self.watched_tags_excluding(Default::default(), cancel)
    }
    pub fn watched_tags_excluding(
        &self,
        exclusions: crate::Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Option<(Catalog, TagWatch)> {
        self.scan_tag_catalog(true, Arc::new(exclusions), cancel)
    }
    fn scan_tag_catalog(
        &self,
        watch: bool,
        exclusions: Arc<crate::Exclusions>,
        cancel: impl Fn() -> bool,
    ) -> Option<(Catalog, TagWatch)> {
        let mut catalog = Catalog {
            exclusions: exclusions.clone(),
            ..Default::default()
        };
        let mut scan = super::index::Scan::default();
        let mut stamps = TagWatch {
            exclusions,
            ..Default::default()
        };
        for path in self.paths.iter().chain(&self.canvases) {
            if cancel() {
                return None;
            }
            if stamps.exclusions.matches(path) {
                continue;
            }
            let stamp = watch.then(|| scan.stamp(&self.root, path)).flatten();
            let tags = self.tags_for_file(path);
            if watch {
                stamps.stamps.push((stamp, tags.is_err()));
            }
            match tags {
                Ok(tags) => {
                    catalog.update(path, tags);
                }
                Err(_) => catalog.skipped += 1,
            }
        }
        Some((catalog, stamps))
    }
}

#[test]
fn comment_boundaries_do_not_hide_public_tags_or_index_private_ones() {
    let source =
        "---\ntags: [front]\n---\n\\%% #открыто %% #private %% \\%%\n\x60%% #code\x60 #end";
    let tags = occurrences(source);
    assert_eq!(
        tags.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["front", "открыто", "end"],
    );
    assert_eq!(&source[tags[1].span.clone()], "#открыто");
}

#[test]
fn incremental_tags_remove_orphan_branches() {
    let mut cat = Catalog::default();
    assert!(cat.update("A.md", NoteTags::parse("#a #a/b #a/c")));
    assert!(cat.update("B.md", NoteTags::parse("#A #a/b")));
    assert!(!cat.update("A.md", NoteTags::parse("другой текст #a #a/b #a/c")));
    let tree = cat.rows(true, true, &Default::default());
    assert_eq!(tree[0].count, 2);
    assert_eq!(tree[1].count, 2);
    cat.update("A.md", NoteTags::parse("#a"));
    assert_eq!(cat.branches(), BTreeSet::from(["a".into()]));
    cat.update("B.md", NoteTags::parse("#d"));
    assert!(cat.branches().is_empty());
    let tree = cat.rows(true, false, &Default::default());
    assert_eq!(tree.len(), 2);
    assert_eq!(tree[0].count, 1);
    cat.update("B.md", NoteTags::default());
    assert_eq!(cat.rows(false, false, &Default::default()).len(), 1);
}
