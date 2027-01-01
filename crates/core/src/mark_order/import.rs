//! Import a supplied bookmark list only. No configuration discovery or URL fetching.
use super::{Bookmark, MarkItem, MarkRow, Vault, Workspace};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;

#[derive(Deserialize)]
struct Source {
    items: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    title: Option<String>,
    path: Option<String>,
    subpath: Option<String>,
    query: Option<String>,
    // Retain original JSON so duplicate keys are visible to the graph decoder.
    #[serde(alias = "state")]
    options: Option<Box<serde_json::value::RawValue>>,
    case_sensitive: Option<bool>,
    url: Option<String>,
    items: Option<Vec<Entry>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportMark {
    pub title: String,
    pub depth: usize,
    #[serde(rename = "emptyGroup")]
    pub empty_group: bool,
    #[serde(rename = "ignoredGraphFields", skip_serializing_if = "Option::is_none")]
    pub ignored_graph_fields: Option<usize>,
    pub destination: String,
    pub item: Option<MarkItem>,
    pub issue: Option<&'static str>,
    pub selected: bool,
    #[serde(skip)]
    revision: Option<String>,
}

#[derive(Clone)]
pub struct BookmarkImport {
    before: Vec<MarkRow>,
    rows: Vec<ImportMark>,
}

struct Builder<'a> {
    vault: &'a Vault,
    known: BTreeSet<MarkItem>,
    group: u64,
    remaining: u64,
    rows: Vec<ImportMark>,
}

fn clean(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 4096
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Builder<'_> {
    fn fragment(&mut self, path: &str, part: &str) -> Result<(MarkItem, String), &'static str> {
        if self.remaining == 0 {
            return Err("limit");
        }
        let file = self.vault.checked(path).map_err(|_| "missing")?;
        let limit = self.remaining.min(1024 * 1024);
        let mut raw = Vec::new();
        let read = crate::access::pin_reference(&file)
            .map_err(|_| "missing")?
            .take(limit + 1)
            .read_to_end(&mut raw);
        self.remaining = self.remaining.saturating_sub(raw.len() as u64);
        read.map_err(|_| "missing")?;
        if raw.len() as u64 > limit {
            return Err("limit");
        }
        let rev = self.vault.revision(path, &raw);
        let text = std::str::from_utf8(&raw).map_err(|_| "fragment")?;
        let note = Vault::decode_note(path, text, rev).map_err(|_| "fragment")?;
        let mark = if let Some(id) = part.strip_prefix("#^").filter(|s| !s.is_empty()) {
            let mark = Bookmark::Block {
                path: path.into(),
                id: id.into(),
            };
            mark.row(&note.text).map_err(|_| "fragment")?;
            mark
        } else {
            let title = part
                .strip_prefix('#')
                .filter(|s| !s.is_empty())
                .ok_or("fragment")?;
            let headings = crate::navigation_outline(&note.text);
            let row =
                crate::references::unique_navigation_row(&headings, title).ok_or("fragment")?;
            Bookmark::heading(path, &note.text, row).map_err(|_| "fragment")?
        };
        Ok((MarkItem::Target(mark), note.rev))
    }

    fn target(&mut self, e: &Entry, row: &mut ImportMark) -> Result<MarkItem, &'static str> {
        let path = e.path.as_deref().unwrap_or("");
        let part = e.subpath.as_deref().unwrap_or("");
        if !part.is_empty() && e.kind != "file" {
            return Err("fragment");
        }
        match e.kind.as_str() {
            "group" if e.items.is_some() => {
                self.group = self.group.checked_add(1).ok_or("limit")?;
                Ok(MarkItem::Group(self.group))
            }
            "file" if clean(path) => {
                if !part.is_empty() {
                    let (item, rev) = self.fragment(path, part)?;
                    row.revision = Some(rev);
                    return Ok(item);
                }
                if !self.vault.contains_note(path)
                    && !self.vault.assets.contains(path)
                    && !self.vault.canvases.contains(path)
                    && !self.vault.bases.contains(path)
                {
                    return Err("missing");
                }
                Ok(MarkItem::File(path.into()))
            }
            "folder" if clean(path) => {
                let key = format!("{}/", path.strip_suffix('/').unwrap_or(path));
                if !self.vault.folders.contains(&key) {
                    return Err("missing");
                }
                Ok(MarkItem::Target(Bookmark::Folder(key)))
            }
            "graph" => {
                let raw = e.options.as_ref().ok_or("graph")?;
                let plan = crate::graph::GraphImport::bookmark(raw.get()).map_err(|_| "graph")?;
                row.ignored_graph_fields = Some(plan.ignored);
                row.destination = plan.next.options.query.clone();
                let graph = crate::GraphBookmark::try_from(plan.next).map_err(|_| "graph")?;
                Ok(MarkItem::Target(Bookmark::Graph(graph)))
            }
            "search" => {
                let term = e.query.as_deref().filter(|v| clean(v)).ok_or("invalid")?;
                Ok(MarkItem::Target(Bookmark::Search {
                    term: term.into(),
                    case_sensitive: e.case_sensitive.unwrap_or(false),
                }))
            }
            "url" => {
                let url = crate::web::address(e.url.as_deref().ok_or("invalid")?)
                    .map_err(|_| "invalid")?;
                row.destination = url.clone();
                Ok(MarkItem::Target(Bookmark::Link(url)))
            }
            _ => Err("unsupported"),
        }
    }

    fn add(&mut self, entries: &[Entry], depth: usize) {
        for entry in entries {
            let group = entry.kind == "group";
            let title = entry.title.as_deref().unwrap_or("").trim();
            let destination = match entry.kind.as_str() {
                "file" | "folder" => format!(
                    "{}{}",
                    entry.path.as_deref().unwrap_or(""),
                    entry.subpath.as_deref().unwrap_or("")
                ),
                "search" => entry.query.clone().unwrap_or_default(),
                "url" => String::new(),
                _ => entry.kind.clone(),
            };
            let mut row = ImportMark {
                title: title.into(),
                destination,
                depth,
                empty_group: group && entry.items.as_ref().is_some_and(Vec::is_empty),
                selected: false,
                ignored_graph_fields: None,
                issue: None,
                item: None,
                revision: None,
            };
            let target = if depth > 16 || (group && depth >= 16) {
                Err("limit")
            } else if (group && title.is_empty())
                || title.len() > 1024
                || (!title.is_empty() && !clean(title))
                || (!row.destination.is_empty() && !clean(&row.destination))
            {
                row.title.clear();
                row.destination.clear();
                Err("invalid")
            } else {
                self.target(entry, &mut row)
            };
            match target {
                Ok(item) if self.known.insert(item.clone()) => {
                    row.selected = row.ignored_graph_fields.unwrap_or(0) == 0;
                    row.item = Some(item);
                }
                Ok(_) => row.issue = Some("duplicate"),
                Err(reason) => row.issue = Some(reason),
            }
            let at = self.rows.len();
            self.rows.push(row);
            if group && self.rows[at].selected {
                self.add(entry.items.as_deref().unwrap_or_default(), depth + 1);
                let children = &self.rows[at + 1..];
                let selected = children.iter().any(|r| r.selected);
                // A genuinely empty source group can be imported on request.
                // A branch containing only rejected entries stays unavailable.
                if !children.is_empty() && children.iter().all(|r| r.item.is_none()) {
                    self.rows[at].item = None;
                    self.rows[at].issue = Some("empty");
                }
                self.rows[at].selected = selected;
            }
        }
    }
}

impl BookmarkImport {
    pub fn parse(vault: &Vault, workspace: &Workspace, source: &str) -> Result<Self, &'static str> {
        if source.len() > 65536 {
            return Err("Bookmark JSON exceeds 64 KiB");
        }
        let doc: Source = serde_json::from_str(source.strip_prefix('\u{feff}').unwrap_or(source))
            .map_err(|_| "Invalid bookmark JSON")?;
        if doc.items.is_empty() {
            return Err("Empty bookmark list");
        }
        let before = workspace.mark_rows();
        let mut builder = Builder {
            vault,
            known: before.iter().map(|r| r.item.clone()).collect(),
            group: before
                .iter()
                .filter_map(|r| match r.item {
                    MarkItem::Group(id) => Some(id),
                    _ => None,
                })
                .max()
                .unwrap_or(0),
            remaining: 4 * 1024 * 1024,
            rows: Vec::new(),
        };
        builder.add(&doc.items, 0);
        Ok(Self {
            before,
            rows: builder.rows,
        })
    }
    pub fn rows(&self) -> &[ImportMark] {
        &self.rows
    }
    pub fn count(&self) -> usize {
        self.rows.iter().filter(|r| r.selected).count()
    }
    pub fn select_all(&mut self, selected: bool) {
        for row in &mut self.rows {
            row.selected = selected && row.item.is_some();
        }
    }
    fn end(&self, i: usize) -> usize {
        i + 1
            + self.rows[i + 1..]
                .iter()
                .take_while(|r| r.depth > self.rows[i].depth)
                .count()
    }
    pub fn partial(&self, i: usize) -> bool {
        self.rows
            .get(i)
            .is_some_and(|r| r.selected && r.item.as_ref().is_some_and(MarkItem::group))
            && self.rows[i + 1..self.end(i)]
                .iter()
                .any(|r| r.item.is_some() && !r.selected)
    }
    pub fn set_row(&mut self, i: usize, selected: bool) -> Result<(), &'static str> {
        if self.rows.get(i).is_none_or(|r| r.item.is_none()) {
            return Err("Unavailable bookmark");
        }
        let end = self.end(i);
        for row in &mut self.rows[i..end] {
            row.selected = selected && row.item.is_some()
        }
        // Update just the ancestors. An unrelated empty sibling may have
        // been explicitly selected and has no children to derive its state from.
        let mut depth = self.rows[i].depth;
        for j in (0..i).rev() {
            if depth == 0 {
                break;
            }
            if self.rows[j].depth < depth {
                depth = self.rows[j].depth;
                self.rows[j].selected = self.rows[j + 1..self.end(j)].iter().any(|r| r.selected);
            }
        }
        Ok(())
    }
    pub fn apply(&self, vault: &Vault, current: &Workspace) -> Result<Workspace, &'static str> {
        const CHANGED: &str = "Bookmarks or destinations changed. Review again";
        if !current.bookmarks_enabled || self.count() == 0 || current.mark_rows() != self.before {
            return Err(CHANGED);
        }
        let mut next = current.clone();
        next.mark_order = self.before.clone();
        for row in self.rows.iter().filter(|r| r.selected) {
            let item = row.item.as_ref().ok_or(CHANGED)?;
            match item {
                MarkItem::File(path) => {
                    vault
                        .check_mark_files(std::slice::from_ref(item))
                        .map_err(|_| CHANGED)?;
                    if !next.bookmarks.insert(path.clone()) {
                        return Err(CHANGED);
                    }
                }
                MarkItem::Target(target) => {
                    match target {
                        Bookmark::Folder(path) => {
                            let dir = vault.root.join(path.trim_end_matches('/'));
                            if !vault.folders.contains(path)
                                || !dir.is_dir()
                                || dir.canonicalize().map_err(|_| CHANGED)? != dir
                            {
                                return Err(CHANGED);
                            }
                        }
                        Bookmark::Heading { path, .. } | Bookmark::Block { path, .. } => {
                            let file = vault.checked(path).map_err(|_| CHANGED)?;
                            let mut raw = Vec::new();
                            crate::access::pin_reference(&file)
                                .map_err(|_| CHANGED)?
                                .take(1024 * 1024 + 1)
                                .read_to_end(&mut raw)
                                .map_err(|_| CHANGED)?;
                            if raw.len() > 1024 * 1024
                                || row.revision.as_ref() != Some(&vault.revision(path, &raw))
                            {
                                return Err(CHANGED);
                            }
                        }
                        _ => {}
                    }
                    if !next.targets.insert(target.clone()) {
                        return Err(CHANGED);
                    }
                }
                MarkItem::Group(_) => {}
            }
            next.mark_order.push(MarkRow {
                item: item.clone(),
                depth: row.depth,
                title: row.title.clone(),
                folded: false,
            });
        }
        next.check_marks().map_err(|_| CHANGED)?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_bookmarks_share_filters_but_restore_their_own_view() {
        let root = tempfile::tempdir().unwrap();
        let v = Vault::open(root.path()).unwrap();
        let w = Workspace {
            bookmarks_enabled: true,
            ..Workspace::default()
        };
        let settings = serde_json::json!({
            "showTags": true, "search": "alpha", "scale": 1.75,
            "collapse-forces":false, "centerStrength":0.8,
            "colorGroups":[{"query":"beta","color":{"rgb":1193046}}]
        });
        let source = serde_json::json!({"items":[
            {"type":"graph","title":"Map","options":settings},
            {"type":"graph","title":"Copy","state":settings},
            {"type":"graph","options":{"scale":2,"future":true}},
            {"type":"graph","options":{"future":true}},
            {"type":"graph","options":{"scale":0}},
            {"type":"graph","options":{"showTags":1}}
        ]});
        let mut plan = BookmarkImport::parse(&v, &w, &source.to_string()).unwrap();
        assert_eq!(plan.count(), 1);
        assert_eq!(plan.rows()[1].issue, Some("duplicate"));
        assert_eq!(plan.rows()[2].ignored_graph_fields, Some(1));
        assert!(plan.rows()[3..].iter().all(|r| r.issue == Some("graph")));
        plan.set_row(2, true).unwrap();
        let next = plan.apply(&v, &w).unwrap();
        let rows = next.mark_rows();
        assert_eq!(rows.len(), 2);
        let MarkItem::Target(Bookmark::Graph(graph)) = &rows[0].item else {
            panic!()
        };
        let state = graph.state();
        assert_eq!(state.zoom, 1.75);
        assert!(state.sections[3]);
        assert!(state.options.tags);
        assert_eq!(state.options.query, "alpha");
        assert_eq!(state.groups[0].color, 0x123456);
        let initial = crate::GraphState::initial(None, false);
        let direct = crate::graph::GraphImport::parse(&initial, &settings.to_string()).unwrap();
        assert_eq!(direct.ignored, 2);
        assert_eq!(direct.next.zoom, initial.zoom);
        assert_eq!(direct.next.options, state.options);
        assert_eq!(direct.next.groups, state.groups);
        let repeated = BookmarkImport::parse(&v, &next, &source.to_string()).unwrap();
        assert!(repeated.rows().iter().all(|r| r.item.is_none()));
    }

    #[test]
    fn graph_bookmarks_keep_duplicate_keys_visible_to_decoder() {
        let root = tempfile::tempdir().unwrap();
        let v = Vault::open(root.path()).unwrap();
        let plan = BookmarkImport::parse(
            &v,
            &Workspace::default(),
            r#"{"items":[
            {"type":"graph","options":{"showTags":true,"showTags":false}},
            {"type":"graph","options":{"colorGroups":[{"query":"a","color":{"rgb":1,"rgb":2}}]}}
        ]}"#,
        )
        .unwrap();
        assert!(plan.rows().iter().all(|r| r.issue == Some("graph")));
    }

    #[test]
    fn import_empty_groups_preserves_sibling_choices() {
        let root = tempfile::tempdir().unwrap();
        let v = Vault::open(root.path()).unwrap();
        let w = Workspace {
            bookmarks_enabled: true,
            ..Workspace::default()
        };
        let mut plan = BookmarkImport::parse(
            &v,
            &w,
            r#"{"items":[
            {"type":"group","title":"A","items":[{"type":"group","title":"B","items":[]}]},
            {"type":"group","title":"C","items":[{"type":"file","path":"missing.md"}]},
            {"type":"search","query":"hello"}
        ]}"#,
        )
        .unwrap();
        assert_eq!(plan.count(), 1);
        assert!(plan.rows()[1].empty_group);
        assert!(plan.set_row(2, true).is_err());
        plan.set_row(1, true).unwrap();
        plan.set_row(4, false).unwrap();
        let next = plan.apply(&v, &w).unwrap();
        let rows = next.mark_rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (
                rows[0].title.as_str(),
                rows[1].title.as_str(),
                rows[1].depth
            ),
            ("A", "B", 1)
        );
        plan.set_row(1, false).unwrap();
        assert_eq!(plan.count(), 0);
    }

    #[test]
    fn import_hierarchical_fragments_rechecks_revision() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("A.md");
        let body = "# One\n## Café\n# Two\n## Café\n# Three#Child\n# Three\n## Child\n";
        std::fs::write(&file, body).unwrap();
        let v = Vault::open(root.path()).unwrap();
        let w = Workspace {
            bookmarks_enabled: true,
            ..Workspace::default()
        };
        let source = serde_json::json!({"items":[
            {"type":"file","path":"A.md","subpath":"#Café"},
            {"type":"file","path":"A.md","subpath":"#TWO#Cafe%CC%81"},
            {"type":"file","path":"A.md","subpath":"#Three#Child"},
            {"type":"file","path":"A.md","subpath":"#Three%23Child"}
        ]})
        .to_string();
        let plan = BookmarkImport::parse(&v, &w, &source).unwrap();
        assert_eq!(plan.count(), 2);
        assert_eq!(plan.rows()[0].issue, Some("fragment"));
        assert_eq!(plan.rows()[2].issue, Some("fragment"));
        let next = plan.apply(&v, &w).unwrap();
        let rows = next.mark_rows();
        for (row, expected) in rows.iter().zip([3, 4]) {
            let MarkItem::Target(mark) = &row.item else {
                panic!()
            };
            assert_eq!(mark.row(body).unwrap(), expected);
        }
        std::fs::write(&file, format!("{body}changed")).unwrap();
        assert!(plan.apply(&v, &w).is_err());
    }
}
