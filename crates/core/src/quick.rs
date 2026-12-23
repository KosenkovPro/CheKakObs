//! Ranked document switcher. Only bounded front matter is read for aliases.
use super::{
    Exclusions, Vault,
    index::{Scan, Stamp},
    properties,
};
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default, Clone)]
pub struct Index(Arc<Mutex<Cache>>);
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
    pub offset: usize,
    pub limit: usize,
}
#[derive(Debug)]
pub struct Hit {
    pub path: String,
    pub alias: Option<String>,
    pub recent: bool,
}

fn fold(text: &str) -> String {
    text.to_lowercase().replace('ё', "е").replace('\\', "/")
}
fn rank(text: &str, q: &str) -> Option<(u8, usize)> {
    if text == q {
        return Some((0, 0));
    }
    if text.starts_with(q) {
        return Some((1, text.len()));
    }
    if let Some(i) = text.find(q) {
        return Some((2, i));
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
            cost += gap + if boundary { 0 } else { 10 };
        }
        at += gap + ch.len_utf8();
    }
    Some((3, cost))
}
pub(super) fn aliases(v: &Vault, path: &str) -> Vec<String> {
    let Some(file) = v.checked(path).ok().and_then(|p| File::open(p).ok()) else {
        return vec![];
    };
    let mut raw = Vec::new();
    if file.take(16384).read_to_end(&mut raw).is_err() {
        return vec![];
    }
    let text = String::from_utf8_lossy(&raw);
    let text = text.trim_start_matches('\u{feff}');
    if !text.starts_with("---") {
        return vec![];
    }
    let normalized = text.replace("\r\n", "\n");
    if let Ok(fields) = properties::fields(&normalized) {
        return fields
            .into_iter()
            .filter(|f| matches!(f.key.as_str(), "aliases" | "alias"))
            .flat_map(|f| f.values.into_iter().map(|v| v.text))
            .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
            .collect();
    }
    let mut lines = normalized.lines();
    if lines.next() != Some("---") {
        return vec![];
    }
    let mut out = Vec::new();
    let mut active = false;
    for line in lines.take_while(|l| *l != "---") {
        if let Some(value) = line.strip_prefix("aliases:") {
            if !value.trim().is_empty() {
                out.push(value.trim().to_owned())
            }
            active = true
        } else if active && line.trim_start().starts_with("- ") {
            out.push(line.trim_start()[2..].trim().to_owned())
        } else {
            active = false
        }
    }
    out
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
struct Matches<'a, 'b> {
    request: &'b Request<'b>,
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
        if self.rows.len() > self.request.offset.saturating_add(self.request.limit) {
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
    fn page(&self) -> Vec<Hit> {
        self.rows
            .iter()
            .skip(self.request.offset)
            .map(|((_, _, order, path), alias)| Hit {
                path: (*path).into(),
                alias: alias.clone(),
                recent: *order != usize::MAX,
            })
            .collect()
    }
}
impl Index {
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
        self.search(v, r, with_aliases, false, cancel, partial)
    }
    pub fn find_notes(
        &self,
        v: &Vault,
        r: &Request<'_>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Vec<Hit> {
        self.search(v, r, true, true, cancel, |_| {})
    }
    fn search<'v>(
        &self,
        v: &'v Vault,
        r: &Request<'_>,
        with_aliases: bool,
        notes_only: bool,
        cancel: impl Fn() -> bool + Sync,
        mut partial: impl FnMut(Vec<Hit>),
    ) -> Vec<Hit> {
        if cancel() || r.limit == 0 {
            return vec![];
        }
        let q = fold(r.query.trim());
        let mut hits = Matches {
            request: r,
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
                    .filter(|p| !notes_only && p.to_ascii_lowercase().ends_with(".pdf")),
            )
        {
            if cancel() {
                return vec![];
            }
            if let Some(score) = name_score(p, &q) {
                hits.insert(p, score, None)
            }
        }
        if q.is_empty() || !with_aliases {
            return hits.page();
        }
        if !hits.rows.is_empty() && r.offset == 0 {
            partial(hits.page())
        }
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if cache.root != v.root {
            cache.items.clear();
            cache.root = v.root.clone();
        }
        let mut scan = Scan::default();
        let mut missing = Vec::new();
        let mut changed = false;
        for path in &v.paths {
            if cancel() {
                return vec![];
            }
            let stamp = scan.stamp(&v.root, path);
            if let Some((_, _, values)) = cache
                .items
                .get(path)
                .filter(|(s, t, _)| Some(*s) == stamp && t.elapsed() < Duration::from_secs(60))
            {
                changed |= hits.aliases(path, &q, values);
            } else {
                missing.push((path, stamp));
            }
        }
        if missing.is_empty() {
            return hits.page();
        }
        if changed && r.offset == 0 {
            partial(hits.page())
        }
        // Workers only read verified note paths. A single collector owns the cache
        // and publishes ranked snapshots; cancelled searches never update the UI.
        let mut next = Instant::now();
        let mut collect = |(path, stamp, values): (&'v String, Option<Stamp>, Vec<String>)| {
            if hits.aliases(path, &q, &values) && r.offset == 0 && Instant::now() >= next {
                partial(hits.page());
                next = Instant::now() + Duration::from_millis(150);
            }
            if let Some(stamp) = stamp
                && cache.items.len() < 200_000
            {
                cache
                    .items
                    .insert(path.clone(), (stamp, Instant::now(), values));
            }
        };
        if missing.len() < 128 {
            for (p, s) in missing {
                if cancel() {
                    return vec![];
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
        if cancel() { vec![] } else { hits.page() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
        r.limit = 2;
        for i in 0..4 {
            r.offset = i * 2;
            let hits = run(&r);
            assert_eq!(hits[0].path, all[r.offset].path);
            assert_eq!(hits[1].path, all[r.offset + 1].path);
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
