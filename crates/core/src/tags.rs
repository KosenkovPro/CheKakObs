use super::*;
use std::collections::BTreeMap;
use std::ops::Range;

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

pub(crate) fn occurrences(text: &str) -> Vec<Tag> {
    visible_tags(text, &references::mask_code(text))
}
pub(super) fn visible_tags(text: &str, visible: &str) -> Vec<Tag> {
    let mut found = Vec::new();
    let body = properties::body(text);
    let offset = text.len() - body.len();
    if offset > 0 {
        if let Ok(fields) = properties::fields(text) {
            for f in fields.iter().filter(|f| f.key.eq_ignore_ascii_case("tags")) {
                for v in &f.values {
                    let name = v.text.strip_prefix('#').unwrap_or(&v.text);
                    if valid(name) {
                        found.push(Tag {
                            name: name.to_string(),
                            span: v.span.clone(),
                        });
                    }
                }
            }
        } else {
            // Read only a simple tags list when unrelated YAML is outside the editable subset.
            let mut list = false;
            for line in text[..offset].lines().skip(1) {
                let field = if let Some(value) = line.strip_prefix("tags:") {
                    list = true;
                    value
                } else if list && let Some(value) = line.trim_start().strip_prefix("- ") {
                    value
                } else if line.trim().is_empty() || line.trim_start().starts_with('#') {
                    continue;
                } else {
                    list = false;
                    continue;
                };
                let field = field.split_once(" #").map_or(field, |(a, _)| a);
                for part in field.trim().trim_matches(['[', ']']).split(',') {
                    let raw = part.trim().trim_matches(['\'', '"']);
                    let name = raw.strip_prefix('#').unwrap_or(raw);
                    if valid(name) {
                        let start = raw.as_ptr() as usize - text.as_ptr() as usize;
                        found.push(Tag {
                            name: name.to_string(),
                            span: start..start + raw.len(),
                        });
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
    static TOKEN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?s)%%.*?%%|<!--.*?-->|\[\[[^\]\n]*\]\]|\]\([^\n)]*\)|(?:^|[\s(\[{>])(?P<tag>#[\pL\pM\pN\p{So}\p{Sk}\x{200D}_/-]+)"
    ).unwrap()
    });
    for cap in TOKEN.captures_iter(visible) {
        let Some(m) = cap.name("tag") else { continue };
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
    entries: BTreeMap<String, Entry>,
    documents: BTreeMap<String, NoteTags>,
}
#[derive(Default)]
struct Entry {
    label: String,
    own: usize,
    inclusive: usize,
    branches: usize,
}
pub struct Row {
    pub key: String,
    pub name: String,
    pub count: usize,
    pub branch: bool,
    pub depth: usize,
}
#[derive(Default, PartialEq, Eq)]
pub struct NoteTags(BTreeMap<String, (String, bool, bool)>);
impl NoteTags {
    pub fn parse(text: &str) -> Self {
        let mut names = Self::default();
        for tag in occurrences(text) {
            let mut name = String::new();
            for component in tag.name.split('/') {
                if !name.is_empty() {
                    name.push('/');
                }
                name.push_str(component);
                let direct = name == tag.name;
                let entry = names
                    .0
                    .entry(name.to_lowercase())
                    .or_insert_with(|| (name.clone(), false, false));
                entry.1 |= direct;
                entry.2 |= !direct;
            }
        }
        names
    }
}
impl Catalog {
    pub fn update(&mut self, path: &str, tags: NoteTags) -> bool {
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
                    entry.inclusive -= 1;
                    entry.own -= usize::from(own);
                    entry.branches -= usize::from(branch);
                    if entry.inclusive == 0 {
                        self.entries.remove(&key);
                    }
                }
            }
        }
        for (key, (name, own, branch)) in &tags.0 {
            let entry = self.entries.entry(key.clone()).or_insert_with(|| Entry {
                label: name.clone(),
                ..Entry::default()
            });
            entry.inclusive += 1;
            entry.own += usize::from(*own);
            entry.branches += usize::from(*branch);
        }
        if !tags.0.is_empty() {
            self.documents.insert(path.into(), tags);
        }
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
        let mut groups: BTreeMap<&str, Vec<Row>> = BTreeMap::new();
        for (key, entry) in &self.entries {
            if !tree && entry.own == 0 {
                continue;
            }
            let parent = if tree {
                key.rsplit_once('/').map_or("", |(p, _)| p)
            } else {
                ""
            };
            groups.entry(parent).or_default().push(Row {
                key: key.clone(),
                name: entry.label.clone(),
                branch: tree && entry.branches > 0,
                depth: if tree { key.matches('/').count() } else { 0 },
                count: if tree { entry.inclusive } else { entry.own },
            });
        }
        let mut out = vec![];
        if frequency {
            for rows in groups.values_mut() {
                rows.sort_by_key(|r| std::cmp::Reverse(r.count));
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
impl Vault {
    pub fn tag_catalog(&self, cancel: impl Fn() -> bool) -> Option<Catalog> {
        let mut catalog = Catalog::default();
        for path in &self.paths {
            if cancel() {
                return None;
            }
            match self
                .checked(path)
                .and_then(|p| fs::read_to_string(p).map_err(err))
            {
                Ok(text) => {
                    catalog.update(
                        path,
                        NoteTags::parse(&text.trim_start_matches('\u{feff}').replace("\r\n", "\n")),
                    );
                }
                Err(_) => catalog.skipped += 1,
            }
        }
        Some(catalog)
    }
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
