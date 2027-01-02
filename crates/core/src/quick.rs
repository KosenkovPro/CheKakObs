//! Ranked document switcher. Only bounded front matter is read for aliases.
mod highlight;
pub use highlight::{Match, source_spans};
mod scope;
use super::{
    Exclusions, Vault,
    index::{Scan, Stamp},
    properties,
};
pub use scope::{
    SWITCHER_TYPES, SwitcherQuery, file_prefix, folder_filter, folder_prefix, in_folder,
    switcher_type,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Default, Clone)]
pub struct Index {
    other_files: bool,
    cache: Arc<Mutex<Cache>>,
    watch: Option<Arc<AliasWatch>>,
    drafts: HashMap<String, Vec<String>>,
}

const ALIAS_TTL: Duration = Duration::from_secs(60);

/// One baseline shared by the visible switchers of this vault. A newer
/// search in another window must not move an older window's baseline.
#[derive(Default)]
pub struct AliasWatch(OnceLock<Baseline>);
struct Baseline {
    root: PathBuf,
    stamps: Vec<Option<Stamp>>,
    oldest: Instant,
}
impl AliasWatch {
    pub fn changed(&self, v: &Vault) -> bool {
        let Some(old) = self.0.get() else {
            return false;
        };
        if old.root != v.root
            || old.stamps.len() != v.paths.len()
            || old.oldest.elapsed() >= ALIAS_TTL
        {
            return true;
        }
        let mut scan = Scan::default();
        old.stamps
            .iter()
            .zip(&v.paths)
            .any(|(before, path)| *before != scan.stamp(&v.root, path))
    }
}

#[derive(Default)]
struct Cache {
    root: PathBuf,
    items: HashMap<String, (Stamp, Instant, Vec<String>)>,
}
pub struct Request<'a> {
    pub query: &'a str,
    pub recent: &'a [String],
    pub excluded: &'a Exclusions,
    pub canvas: bool,
    pub bases: bool,
    pub attachments: bool,
    pub offset: usize,
    pub limit: usize,
}
#[derive(Debug)]
pub struct Hit {
    pub path: String,
    pub alias: Option<String>,
    pub recent: bool,
    /// The saved search rules moved this result below ordinary matches.
    pub excluded: bool,
    pub matched: Option<Match>,
}

fn fold(text: &str) -> String {
    crate::file_paths::key(text)
        .replace('ё', "е")
        .replace('\\', "/")
}
fn rank(text: &str, q: &str) -> Option<(u8, usize)> {
    rank_marked(text, q, |_| {})
}

fn rank_marked(
    text: &str,
    q: &str,
    mut mark: impl FnMut(std::ops::Range<usize>),
) -> Option<(u8, usize)> {
    // Marks are byte offsets, but a Cyrillic character should have the same
    // ranking weight as a Latin character.
    if let Some(i) = text.find(q) {
        mark(i..i + q.len());
        return Some(if text == q {
            (0, 0)
        } else if i == 0 {
            (1, text.chars().count())
        } else {
            (2, text[..i].chars().count())
        });
    }
    let mut at = 0;
    let mut cost = 0;
    for ch in q.chars().filter(|c| !c.is_whitespace()) {
        let gap = text[at..].find(ch)?;
        if gap != 0 {
            let boundary = text[..at + gap]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_alphanumeric());
            cost += text[at..at + gap].chars().count() + if boundary { 0 } else { 10 };
        }
        mark(at + gap..at + gap + ch.len_utf8());
        at += gap + ch.len_utf8();
    }
    Some((3, cost))
}
/// Folder destinations use the in-memory tree only. A trailing slash
/// distinguishes a directory source from a file with the same prefix.
pub fn destinations(
    v: &Vault,
    source: &str,
    query: &str,
    offset: usize,
    limit: usize,
    cancel: impl Fn() -> bool,
) -> Vec<Hit> {
    let excluded = source
        .ends_with('/')
        .then(|| source.to_owned())
        .into_iter()
        .collect();
    destinations_excluding(v, &excluded, query, offset, limit, cancel)
}

/// Exclude selected folders and their subtrees before ranking or paging.
pub fn destinations_excluding(
    v: &Vault,
    excluded: &std::collections::BTreeSet<String>,
    query: &str,
    offset: usize,
    limit: usize,
    cancel: impl Fn() -> bool,
) -> Vec<Hit> {
    let query = fold(query.trim());
    let root_only = query == "/";
    let q = query.trim_matches('/');
    let mut ranked = Vec::new();
    if q.is_empty() {
        ranked.push(((0, 0, 0), ""));
    } else if let Some((r, c)) = rank("корень хранилища", q)
        .into_iter()
        .chain(rank("vault root", q))
        .min()
    {
        ranked.push(((r, 1, c), ""));
    }
    if !root_only {
        for folder in v.all_folder_paths() {
            if cancel() {
                return vec![];
            }
            if !excluded.is_empty()
                && folder
                    .match_indices('/')
                    .any(|(i, _)| excluded.contains(&folder[..=i]))
            {
                continue;
            }
            if q.is_empty() {
                ranked.push(((1, 0, 0), folder.as_str()));
                if ranked.len() >= offset.saturating_add(limit) {
                    break;
                }
                continue;
            }
            let full = fold(folder.trim_end_matches('/'));
            let leaf = full.rsplit('/').next().unwrap();
            let score = rank(leaf, q)
                .map(|(r, c)| (r, 0, c))
                .into_iter()
                .chain(rank(&full, q).map(|(r, c)| (r, 1, c)))
                .min();
            if let Some(score) = score {
                ranked.push((score, folder.as_str()))
            }
        }
        if !q.is_empty() {
            ranked.sort_unstable();
        }
    }
    ranked
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(_, path)| Hit {
            path: path.to_owned(),
            alias: None,
            recent: false,
            excluded: false,
            matched: None,
        })
        .collect()
}

/// Borrow the original YAML block for comparing an unsaved editor snapshot.
pub fn saved_alias_prefix(text: &str) -> &str {
    properties::alias_block(text).unwrap_or_default()
}

/// Extract only a complete YAML block from a normalized editor snapshot.
pub fn alias_prefix(chars: impl Iterator<Item = char>) -> String {
    let mut prefix = String::new();
    let mut start = 0;
    let mut chars = chars.peekable();
    chars.next_if_eq(&'\u{feff}');
    for ch in chars {
        prefix.push(ch);
        if prefix.len() > properties::ALIAS_HEADER {
            return String::new();
        }
        if start == 0 && prefix.len() <= 3 && ch != '-' {
            return String::new();
        }
        if ch == '\n' {
            let line = prefix[start..].trim_end_matches(['\r', '\n']);
            if start == 0 && line != "---" {
                return String::new();
            }
            if start > 0 && matches!(line, "---" | "...") {
                return prefix;
            }
            start = prefix.len();
        }
    }
    if start > 0 && matches!(&prefix[start..], "---" | "...") {
        prefix
    } else {
        String::new()
    }
}

pub(super) fn aliases(v: &Vault, path: &str) -> Vec<String> {
    if !v.paths.contains(path) {
        return vec![];
    }
    let Ok(file) = v.open_indexed_input(path) else {
        return vec![];
    };
    let Ok(bytes) = properties::alias_header(&mut std::io::BufReader::new(file)) else {
        return vec![];
    };
    std::str::from_utf8(&bytes)
        .map(properties::aliases)
        .unwrap_or_default()
}
/// Rank an existing list without scanning the vault or reading aliases.
/// Keep the caller's order when two paths have the same score.
pub fn ranked_paths<'a>(paths: &'a [String], query: &str) -> Vec<&'a str> {
    let q = fold(query.trim());
    if q.is_empty() {
        return paths.iter().map(String::as_str).collect();
    }
    let mut ranked = paths
        .iter()
        .enumerate()
        .filter_map(|(i, path)| name_score(path, &q).map(|score| (score, i)))
        .collect::<Vec<_>>();
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, i)| paths[i].as_str()).collect()
}

/// Reconstruct highlights only for displayed rows, using original UTF-8 bytes.
pub fn path_match(path: &str, query: &str) -> Option<Match> {
    let q = fold(query.trim());
    Match::capture(path, None, &q, name_score(path, &q)?)
}

type Score = (u8, u8, usize);
fn name_score(p: &str, q: &str) -> Option<Score> {
    if q.is_empty() {
        return Some((0, 0, 0));
    }
    let name = fold(p.rsplit('/').next().unwrap());
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
    let mut best = rank(stem, q).map(|(a, b)| (a, 0, b));
    if let Some((a, b)) = rank(&fold(p), q) {
        best = Some(best.map_or((a, 2, b), |x| x.min((a, 2, b))));
    }
    best
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum CardFiles {
    #[default]
    All,
    Notes,
    Media,
}

/// Rank local file nodes without opening notes or resolving external links.
pub fn card_files(
    v: &Vault,
    board: &str,
    scope: CardFiles,
    query: &str,
    cancel: impl Fn() -> bool,
) -> Vec<String> {
    let q = fold(query.trim());
    if q.len() > 4096 {
        return Vec::new();
    }
    let mut ranked = Vec::new();
    for path in v
        .paths
        .iter()
        .take_while(|_| scope != CardFiles::Media)
        .chain(v.assets.iter().take_while(|_| scope != CardFiles::Notes))
        .chain(v.canvases.iter().take_while(|_| scope == CardFiles::All))
    {
        if cancel() {
            return Vec::new();
        }
        if path != board
            && (scope != CardFiles::Media || v.local_media(path).is_some())
            && let Some(score) = name_score(path, &q)
        {
            ranked.push((score, path));
        }
    }
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, p)| p.clone()).collect()
}

struct Matches<'a, 'b> {
    request: &'b Request<'b>,
    query: &'b str,
    anchored: bool,
    recent: HashMap<&'b str, usize>,
    rows: std::collections::BTreeMap<(bool, Score, usize, &'a str), Option<String>>,
}
impl<'a> Matches<'a, '_> {
    fn insert(&mut self, path: &'a str, score: Score, alias: Option<String>) {
        let key = (
            self.request.excluded.matches(path),
            score,
            self.recent.get(path).copied().unwrap_or(usize::MAX),
            path,
        );
        self.rows.insert(key, alias);
        if !self.anchored
            && self.rows.len() > self.request.offset.saturating_add(self.request.limit)
        {
            self.rows.pop_last();
        }
    }
    fn aliases(&mut self, path: &'a str, q: &str, values: &[String]) -> bool {
        let Some((score, alias)) = values
            .iter()
            .filter_map(|s| rank(&fold(s), q).map(|(a, b)| ((a, 1, b), s)))
            .min()
        else {
            return false;
        };
        if let Some(old) = name_score(path, q) {
            if old <= score {
                return false;
            }
            self.rows.remove(&(
                self.request.excluded.matches(path),
                old,
                self.recent.get(path).copied().unwrap_or(usize::MAX),
                path,
            ));
        }
        self.insert(path, score, Some(alias.clone()));
        true
    }
    fn finish(&self, anchor: Option<&str>) -> (usize, Vec<Hit>) {
        let size = self.request.limit.saturating_sub(1).max(1);
        let offset = match anchor {
            None => self.request.offset,
            Some(path) => self
                .rows
                .keys()
                .position(|key| key.3 == path)
                .map_or(0, |rank| rank / size * size),
        };
        (offset, self.page(offset))
    }
    fn page(&self, offset: usize) -> Vec<Hit> {
        self.rows
            .iter()
            .skip(offset)
            .take(self.request.limit)
            .map(|((excluded, score, order, path), alias)| Hit {
                excluded: *excluded,
                matched: Match::capture(path, alias.as_deref(), self.query, *score),
                path: (*path).into(),
                alias: alias.clone(),
                recent: *order != usize::MAX,
            })
            .collect()
    }
}
impl Index {
    pub fn with_other_files(mut self, enabled: bool) -> Self {
        self.other_files = enabled;
        self
    }

    pub fn watching(&self, watch: Arc<AliasWatch>) -> Self {
        Self {
            other_files: self.other_files,
            cache: self.cache.clone(),
            watch: Some(watch),
            drafts: Default::default(),
        }
    }
    /// Per-request overlay. Never publish editor values to the disk cache.
    /// An empty list masks an alias removed before the next save.
    pub fn with_drafts(mut self, headers: impl Iterator<Item = (String, String, String)>) -> Self {
        for (path, saved, edited) in headers {
            if saved == edited {
                continue;
            }
            let aliases = properties::aliases(&edited);
            if aliases != properties::aliases(&saved) {
                self.drafts.insert(path, aliases);
            }
        }
        self
    }
    pub fn find(
        &self,
        v: &Vault,
        r: &Request<'_>,
        with_aliases: bool,
        cancel: impl Fn() -> bool + Sync,
    ) -> Vec<Hit> {
        self.stream(v, r, with_aliases, cancel, |_| {})
    }
    pub fn stream(
        &self,
        v: &Vault,
        r: &Request<'_>,
        with_aliases: bool,
        cancel: impl Fn() -> bool + Sync,
        partial: impl FnMut(Vec<Hit>),
    ) -> Vec<Hit> {
        self.search(v, r, with_aliases, false, None, None, None, cancel, partial)
            .1
    }
    /// The last slot is a lookahead for the next page. During a refresh only,
    /// retain all matching keys until aliases have settled the selected rank.
    pub fn switcher_page(
        &self,
        v: &Vault,
        r: &Request<'_>,
        anchor: Option<&str>,
        cancel: impl Fn() -> bool + Sync,
        partial: impl FnMut(Vec<Hit>),
    ) -> (usize, Vec<Hit>) {
        let scope = SwitcherQuery::parse(r.query);
        self.search(
            v,
            r,
            true,
            false,
            anchor,
            Some(&scope),
            None,
            cancel,
            partial,
        )
    }
    /// Exclude the source before ranking both paths and aliases. Filtering a
    /// finished page would leave a hole and could hide the next-page marker.
    pub fn composition_page(
        &self,
        v: &Vault,
        r: &Request<'_>,
        source: &str,
        anchor: Option<&str>,
        cancel: impl Fn() -> bool + Sync,
    ) -> (usize, Vec<Hit>) {
        let scope = SwitcherQuery::parse(r.query);
        self.search(
            v,
            r,
            true,
            true,
            anchor,
            Some(&scope),
            Some(source),
            cancel,
            |_| {},
        )
    }

    pub fn find_notes(
        &self,
        v: &Vault,
        r: &Request<'_>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Vec<Hit> {
        self.search(v, r, true, true, None, None, None, cancel, |_| {})
            .1
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Search pagination, filters and source context are independent inputs to this query"
    )]
    fn search<'v>(
        &self,
        v: &'v Vault,
        r: &Request<'_>,
        with_aliases: bool,
        notes_only: bool,
        anchor: Option<&str>,
        scope: Option<&SwitcherQuery>,
        omit: Option<&str>,
        cancel: impl Fn() -> bool + Sync,
        mut partial: impl FnMut(Vec<Hit>),
    ) -> (usize, Vec<Hit>) {
        if cancel() || r.limit == 0 {
            return (r.offset, vec![]);
        }
        let q = fold(scope.map_or(r.query, |s| s.text.as_str()).trim());
        let mut hits = Matches {
            request: r,
            query: &q,
            anchored: anchor.is_some(),
            recent: r
                .recent
                .iter()
                .enumerate()
                .map(|(i, p)| (p.as_str(), i))
                .collect(),
            rows: Default::default(),
        };
        for p in v
            .paths
            .iter()
            .chain(v.canvases.iter().filter(|_| !notes_only && r.canvas))
            .chain(v.bases.iter().filter(|_| !notes_only && r.bases))
            .chain(
                v.assets
                    .iter()
                    .take_while(|_| !notes_only && r.attachments)
                    .filter(|p| Vault::media_extension(p).is_some()),
            )
            .chain(v.other_files.iter().take_while(|_| {
                self.other_files && r.attachments && !notes_only && scope.is_some()
            }))
        {
            if cancel() {
                return (r.offset, vec![]);
            }
            if omit == Some(p.as_str()) || scope.is_some_and(|s| !s.accepts(p)) {
                continue;
            }
            if let Some(score) = name_score(p, &q) {
                hits.insert(p, score, None)
            }
        }
        if q.is_empty() || !with_aliases || scope.is_some_and(|s| !s.uses_aliases()) {
            return hits.finish(anchor);
        }
        if !hits.rows.is_empty() && anchor.is_none() && r.offset == 0 {
            partial(hits.page(r.offset))
        }
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.root != v.root {
            cache.items.clear();
            cache.root = v.root.clone();
        }
        let mut scan = Scan::default();
        let mut baseline = self
            .watch
            .as_ref()
            .filter(|w| w.0.get().is_none())
            .map(|_| Baseline {
                root: v.root.clone(),
                stamps: Vec::with_capacity(v.paths.len()),
                oldest: Instant::now(),
            });
        let mut missing = Vec::new();
        let mut changed = false;
        for path in &v.paths {
            if cancel() {
                return (r.offset, vec![]);
            }
            let include = omit != Some(path.as_str()) && scope.is_none_or(|s| s.accepts(path));
            if !include && baseline.is_none() {
                continue;
            }
            let stamp = scan.stamp(&v.root, path);
            if let Some(b) = &mut baseline {
                b.stamps.push(stamp);
            }
            if !include {
                continue;
            }
            if let Some(values) = self.drafts.get(path) {
                changed |= hits.aliases(path, &q, values);
                continue;
            }
            if let Some((_, read_at, values)) = cache
                .items
                .get(path)
                .filter(|(s, t, _)| Some(*s) == stamp && t.elapsed() < ALIAS_TTL)
            {
                if let Some(b) = &mut baseline {
                    b.oldest = b.oldest.min(*read_at);
                }
                changed |= hits.aliases(path, &q, values);
            } else {
                missing.push((path, stamp));
            }
        }
        if let (Some(watch), Some(b)) = (&self.watch, baseline) {
            let _ = watch.0.set(b);
        }
        if missing.is_empty() {
            return hits.finish(anchor);
        }
        if changed && anchor.is_none() && r.offset == 0 {
            partial(hits.page(r.offset))
        }
        // Workers only read verified note paths. A single collector owns the cache
        // and publishes ranked snapshots; cancelled searches never update the UI.
        let mut next = Instant::now();
        let mut collect = |(path, stamp, values): (&'v String, Option<Stamp>, Vec<String>)| {
            if hits.aliases(path, &q, &values)
                && anchor.is_none()
                && r.offset == 0
                && Instant::now() >= next
            {
                partial(hits.page(r.offset));
                next = Instant::now() + Duration::from_millis(150);
            }
            // Rank large lists in this request, but don't retain a full
            // megabyte per note in the long-lived switcher cache.
            if let Some(stamp) = stamp
                && values.len() <= 1024
                && values.iter().map(String::len).sum::<usize>() <= 64 * 1024
                && (cache.items.len() < 200_000 || cache.items.contains_key(path))
            {
                cache
                    .items
                    .insert(path.clone(), (stamp, Instant::now(), values));
            }
        };
        if missing.len() < 128 {
            for (p, s) in missing {
                if cancel() {
                    return (r.offset, vec![]);
                }
                collect((p, s, aliases(v, p)));
            }
        } else {
            std::thread::scope(|scope| {
                let (tx, rx) = std::sync::mpsc::sync_channel(64);
                for chunk in missing.chunks(missing.len().div_ceil(4)) {
                    let tx = tx.clone();
                    let cancel = &cancel;
                    scope.spawn(move || {
                        for &(p, s) in chunk {
                            if cancel() || tx.send((p, s, aliases(v, p))).is_err() {
                                break;
                            }
                        }
                    });
                }
                drop(tx);
                for item in rx {
                    collect(item)
                }
            });
        }
        if cancel() {
            (r.offset, vec![])
        } else {
            hits.finish(anchor)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn multilingual_rank_preserves_source_byte_ranges() {
        assert_eq!(rank("aбв", "a"), rank("abc", "a"));
        assert_eq!(rank("🧭яa", "a"), rank("bca", "a"));
        assert_eq!(rank("aяc", "ac"), rank("abc", "ac"));
        let hit = path_match("Планы/а🧭б.md", "аб").unwrap();
        assert_eq!(hit.spans, [11..13, 17..19]);
    }

    #[test]
    fn canvas_media_scope_excludes_unrelated_attachments() {
        let root = tempfile::tempdir().unwrap();
        for path in [
            "A.canvas",
            "view.base",
            "photo.avif",
            "B.md",
            "pic.png",
            "book.PDF",
        ] {
            fs::write(root.path().join(path), "").unwrap();
        }
        let vault = Vault::open(root.path()).unwrap();
        let list = |scope| card_files(&vault, "A.canvas", scope, "", || false);
        assert_eq!(list(CardFiles::Media), ["book.PDF", "pic.png"]);
        assert!(list(CardFiles::All).iter().any(|p| p == "photo.avif"));
    }

    #[test]
    fn ranking_recent_exclusions_and_pages() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("Планы")).unwrap();
        for path in [
            "Планы/Карта.md",
            "Карантин.md",
            "Карта мира.md",
            "Ёж 42.md",
            "Z.pdf",
            "Вид.base",
            "Схема.canvas",
        ] {
            fs::write(d.path().join(path), "").unwrap()
        }
        fs::write(
            d.path().join("Обзор.md"),
            "\u{feff}---\r\naliases: [Карта, Моя карта]\r\n---\r\nМаяк",
        )
        .unwrap();
        let v = Vault::open(d.path()).unwrap();
        let index = Index::default();
        let recent = vec![
            "Вид.base".into(),
            "Z.pdf".into(),
            "Обзор.md".into(),
            "нет.md".into(),
        ];
        let rules = Exclusions::parse("Вид.base").unwrap();
        let mut r = Request {
            query: "",
            recent: &recent,
            excluded: &rules,
            canvas: true,
            bases: true,
            attachments: true,
            offset: 0,
            limit: 20,
        };
        let run = |r: &Request<'_>| index.find(&v, r, true, || false);
        let all = run(&r);
        assert_eq!(all[0].path, "Z.pdf");
        let notes = index.find_notes(&v, &r, || false);
        assert!(notes.iter().all(|h| v.contains_note(&h.path)));
        assert_eq!(notes[0].path, "Обзор.md");
        assert!(all[1].recent);
        assert_eq!(all.last().unwrap().path, "Вид.base");
        assert!(all.last().unwrap().excluded);
        assert!(all[..all.len() - 1].iter().all(|hit| !hit.excluded));
        r.limit = 2;
        for i in 0..4 {
            r.offset = i * 2;
            let hits = run(&r);
            assert_eq!(hits[0].path, all[r.offset].path);
            assert_eq!(hits[1].path, all[r.offset + 1].path);
            assert_eq!(hits[1].excluded, all[r.offset + 1].excluded);
        }
        r.offset = 0;
        r.limit = 20;
        r.query = "карта";
        let hits = run(&r);
        assert_eq!(hits[0].path, "Планы/Карта.md");
        assert_eq!(hits[1].alias.as_deref(), Some("Карта"));
        assert_eq!(hits[2].path, "Карта мира.md");
        r.query = "крт";
        assert!(run(&r).iter().any(|h| h.path == "Обзор.md"));
        r.query = "пл\\кр";
        assert_eq!(run(&r)[0].path, "Планы/Карта.md");
        r.query = "еж4";
        assert_eq!(run(&r)[0].path, "Ёж 42.md");
        r.query = "маяк";
        assert!(run(&r).is_empty());
        r.query = "";
        r.canvas = false;
        r.bases = false;
        assert_eq!(run(&r).len(), 6);
        assert!(index.find(&v, &r, true, || true).is_empty());
    }
    #[test]
    fn changing_headers_and_vaults_invalidates_aliases() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let header = "---\nalias: Морской огонь\n---\n";
        fs::write(a.path().join("A.md"), header).unwrap();
        fs::write(b.path().join("A.md"), "").unwrap();
        let index = Index::default();
        let v = Vault::open(a.path()).unwrap();
        let r = Request {
            query: "мрог",
            recent: &[],
            excluded: &Exclusions::default(),
            canvas: false,
            bases: false,
            attachments: true,
            offset: 0,
            limit: 10,
        };
        let run = |v: &Vault| index.find(v, &r, true, || false);
        assert!(index.find(&v, &r, false, || false).is_empty());
        assert_eq!(run(&v)[0].alias.as_deref(), Some("Морской огонь"));
        fs::write(a.path().join("A.md"), "changed").unwrap();
        assert!(run(&v).is_empty());
        fs::write(a.path().join("A.md"), header).unwrap();
        assert_eq!(run(&v).len(), 1);
        assert!(run(&Vault::open(b.path()).unwrap()).is_empty());
    }
}
