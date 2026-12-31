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
    case_sensitive: Option<bool>,
    url: Option<String>,
    items: Option<Vec<Entry>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportMark {
    pub title: String,
    pub depth: usize,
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
        let read = std::fs::File::open(file)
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
            let headings = crate::outline(&note.text);
            let mut matching = headings
                .iter()
                .filter(|h| h.title == title || h.source_title == title);
            let row = matching.next().ok_or("fragment")?.row;
            if matching.next().is_some() {
                return Err("fragment");
            }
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
                selected: false,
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
                    row.selected = true;
                    row.item = Some(item);
                }
                Ok(_) => row.issue = Some("duplicate"),
                Err(reason) => row.issue = Some(reason),
            }
            let at = self.rows.len();
            self.rows.push(row);
            if group && self.rows[at].selected {
                self.add(entry.items.as_deref().unwrap_or_default(), depth + 1);
                if !self.rows[at + 1..].iter().any(|r| r.selected) {
                    self.rows[at].item = None;
                    self.rows[at].issue = Some("empty");
                    self.rows[at].selected = false;
                }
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
        for j in (0..i).rev() {
            if self.rows[j].item.as_ref().is_some_and(MarkItem::group) {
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
                            std::fs::File::open(file)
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
