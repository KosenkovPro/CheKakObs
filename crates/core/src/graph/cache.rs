//! Immutable per-file parse results. Never retain note bodies or resolved
//! node ids: a new file can change a short link in an unchanged note.
use super::{Index, Kind, Reference, occurrences, tags};
use crate::{QueryWatch, Result, Vault, err, index::Stamp};
use std::{collections::HashMap, fs, path::PathBuf, sync::Arc, time::Instant};

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;
const CANCELLED: &str = "Построение графа отменено";

#[derive(Default)]
struct Facts {
    links: Vec<(Option<usize>, String, bool)>,
    tags: Vec<String>,
}
struct Cached {
    stamp: Stamp,
    parsed: Instant,
    facts: Arc<Facts>,
    bytes: usize,
}

/// Owned by one graph tab. A failed or superseded build cannot publish a
/// partial snapshot over the tab's last successful result.
pub struct Snapshot {
    root: PathBuf,
    documents: HashMap<String, Arc<Cached>>,
    watch: QueryWatch,
    bytes: usize,
    pub reads: usize,
    pub skipped: usize,
    pub first_error: Option<String>,
    oldest: Instant,
    pub reused: usize,
}
impl Snapshot {
    pub fn changed(&self, v: &Vault) -> bool {
        self.root != v.root
            || self.oldest.elapsed() >= crate::index::LIFETIME
            || self.watch.changed(v, || false)
    }
    fn remember(&mut self, path: &str, item: Arc<Cached>) {
        if self.documents.len() < MAX_ENTRIES && self.bytes + item.bytes <= MAX_BYTES {
            self.oldest = self.oldest.min(item.parsed);
            self.bytes += item.bytes;
            self.documents.insert(path.into(), item);
        }
    }
}

impl Facts {
    fn read(v: &Vault, path: &str, canvas: bool, cancel: &impl Fn() -> bool) -> Result<Self> {
        let mut facts = Self::default();
        if !canvas {
            let raw = fs::read_to_string(v.checked(path)?).map_err(err)?;
            let text = raw
                .strip_prefix('\u{feff}')
                .unwrap_or(&raw)
                .replace("\r\n", "\n");
            facts.links = occurrences(&text)
                .into_iter()
                .map(|(at, target)| (Some(at), target, false))
                .collect();
            facts.tags = tags(&text).into_iter().collect();
        } else {
            let bytes = fs::read(v.checked_entry(path)?).map_err(err)?;
            let json: serde_json::Value =
                serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                    .map_err(|e| format!("{path} · {e}"))?;
            for node in json["nodes"].as_array().into_iter().flatten() {
                if cancel() {
                    return Err(CANCELLED.into());
                }
                if node["type"] == "file"
                    && let Some(file) = node["file"].as_str()
                {
                    facts.links.push((None, file.into(), true))
                } else if node["type"] == "text"
                    && let Some(text) = node["text"].as_str()
                {
                    facts.links.extend(
                        occurrences(text)
                            .into_iter()
                            .map(|(_, target)| (None, target, false)),
                    );
                }
            }
        }
        Ok(facts)
    }
    fn bytes(&self, path: &str) -> usize {
        256 + path.len()
            + self.links.capacity() * std::mem::size_of::<(Option<usize>, String, bool)>()
            + self
                .links
                .iter()
                .map(|(_, s, _)| s.capacity())
                .sum::<usize>()
            + self.tags.capacity() * std::mem::size_of::<String>()
            + self.tags.iter().map(String::capacity).sum::<usize>()
    }
    fn connect(&self, index: &mut Index, from: usize, names: &mut HashMap<String, String>) {
        for (offset, link, file_card) in &self.links {
            index.connect(from, link.clone(), *offset, *file_card)
        }
        for tag in &self.tags {
            let name = names
                .entry(tag.to_lowercase())
                .or_insert_with(|| tag.clone());
            let to = index.add(name, Kind::Tag);
            index.links.push(Reference {
                from,
                to,
                raw: tag.clone(),
                offset: None,
                ambiguous: false,
            })
        }
    }
}

impl Vault {
    pub fn graph_snapshot(
        &self,
        previous: Option<&Snapshot>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Result<(Index, Snapshot)> {
        let watch = QueryWatch::capture(self, &cancel).ok_or(CANCELLED)?;
        let mut snapshot = Snapshot {
            root: self.root.clone(),
            documents: HashMap::new(),
            watch,
            bytes: 0,
            reads: 0,
            skipped: 0,
            first_error: None,
            oldest: Instant::now(),
            reused: 0,
        };
        let index = self.build_index(
            previous.filter(|s| s.root == self.root),
            Some(&mut snapshot),
            cancel,
        )?;
        Ok((index, snapshot))
    }

    pub(super) fn build_index(
        &self,
        previous: Option<&Snapshot>,
        mut next: Option<&mut Snapshot>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Result<Index> {
        let mut index = self.path_index();
        let mut names = HashMap::new();
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(6);
        let mut paths = self.paths.iter().chain(&self.canvases).enumerate();
        loop {
            let mut batch = Vec::new();
            for (i, path) in paths.by_ref().take(8192) {
                if cancel() {
                    return Err(CANCELLED.into());
                }
                let stamp = next.as_ref().and_then(|s| s.watch.stamp_at(i));
                let cached = previous
                    .and_then(|s| s.documents.get(path))
                    .filter(|entry| {
                        Some(entry.stamp) == stamp
                            && entry.parsed.elapsed() < crate::index::LIFETIME
                    });
                batch.push((path, i >= self.paths.len(), stamp, cached))
            }
            if batch.is_empty() {
                break;
            }
            type Input<'a> = (&'a String, bool, Option<Stamp>, Option<&'a Arc<Cached>>);
            let read = |items: &[Input<'_>]| -> Result<Vec<Result<Arc<Facts>>>> {
                let mut facts = Vec::with_capacity(items.len());
                for &(path, canvas, _, cached) in items {
                    if cancel() {
                        return Err(CANCELLED.into());
                    }
                    facts.push(match cached {
                        Some(c) => Ok(c.facts.clone()),
                        None => Facts::read(self, path, canvas, &cancel).map(Arc::new),
                    });
                }
                Ok(facts)
            };
            let misses = batch.iter().filter(|item| item.3.is_none()).count();
            let entries = if misses < 128 || workers == 1 {
                read(&batch)?
            } else {
                std::thread::scope(|scope| -> Result<Vec<_>> {
                    let tasks = batch
                        .chunks(batch.len().div_ceil(workers))
                        .map(|slice| scope.spawn(move || read(slice)))
                        .collect::<Vec<_>>();
                    let mut entries = Vec::with_capacity(batch.len());
                    for t in tasks {
                        entries.extend(t.join().map_err(|_| "Ошибка чтения индекса")??)
                    }
                    Ok(entries)
                })?
            };
            for ((path, _, stamp, old), facts) in batch.into_iter().zip(entries) {
                if cancel() {
                    return Err(CANCELLED.into());
                }
                let facts = match facts {
                    Ok(value) => value,
                    Err(message) => {
                        // The interactive graph can show a partial index with a
                        // warning. All non-UI callers retain strict errors.
                        let Some(snapshot) = next.as_deref_mut() else {
                            return Err(message);
                        };
                        snapshot.skipped += 1;
                        snapshot
                            .first_error
                            .get_or_insert_with(|| format!("{path} · {message}"));
                        continue;
                    }
                };
                let from = index.ids[path];
                facts.connect(&mut index, from, &mut names);
                if let Some(s) = next.as_deref_mut() {
                    if let Some(entry) = old {
                        s.reused += 1;
                        s.remember(path, entry.clone());
                    } else {
                        s.reads += 1;
                        if let Some(stamp) = stamp {
                            let bytes = facts.bytes(path);
                            s.remember(
                                path,
                                Arc::new(Cached {
                                    stamp,
                                    parsed: Instant::now(),
                                    facts,
                                    bytes,
                                }),
                            );
                        }
                    }
                }
            }
        }
        if cancel() {
            return Err(CANCELLED.into());
        }
        Ok(index)
    }
}
