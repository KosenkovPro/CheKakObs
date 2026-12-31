//! Immutable per-file parse results. Never retain note bodies or resolved
//! node ids: a new file can change a short link in an unchanged note.
use super::{CardOrigin, Index, Kind, Reference, TextOrigin, tag_sites};
use crate::{QueryWatch, Result, Vault, err, index::Stamp};
use std::{collections::HashMap, fs, path::PathBuf, sync::Arc, time::Instant};

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;
const CANCELLED: &str = "Построение графа отменено";

#[derive(Default)]
struct Facts {
    links: Vec<(Option<TextOrigin>, String, Option<Arc<CardOrigin>>)>,
    card_bytes: usize,
    tags: Vec<(String, TextOrigin)>,
    tag_variants: Vec<Arc<str>>,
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
    pub excluded_sources: usize,
    pub first_error: Option<String>,
    oldest: Instant,
    pub reused: usize,
}
/// One reveal frame per visible vertex, independent of force simulation frames.
#[derive(Default)]
pub struct Timeline {
    pub reveal: Vec<usize>,
    pub frames: usize,
    pub modified_fallbacks: usize,
    pub undated: usize,
}

impl Snapshot {
    /// A rewritten link may keep its length and timestamp on Windows.
    pub fn forget_rewritten(&mut self, paths: &std::collections::BTreeSet<String>) {
        for path in paths {
            if let Some(entry) = self.documents.remove(path) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }

    pub fn timeline(
        &self,
        index: &Index,
        layout: &super::Layout,
        cancel: impl Fn() -> bool,
    ) -> Result<Timeline> {
        let mut result = Timeline::default();
        let mut assets = crate::index::Scan::default();
        let mut dated = Vec::new();
        let mut virtual_node = Vec::with_capacity(layout.nodes.len());
        for (i, vertex) in layout.nodes.iter().enumerate() {
            if cancel() {
                return Err(CANCELLED.into());
            }
            let node = &index.nodes[vertex.id];
            virtual_node.push(matches!(node.kind, Kind::Tag | Kind::Missing));
            // path_index and QueryWatch both enumerate notes then canvases.
            let stamp = match node.kind {
                Kind::Note | Kind::Canvas => self.watch.stamp_at(vertex.id),
                Kind::Attachment => assets.stamp(&self.root, &node.path),
                Kind::Tag | Kind::Missing => continue,
            };
            if let Some(stamp) = stamp {
                result.modified_fallbacks += usize::from(stamp.created.is_none());
                dated.push((stamp.created.unwrap_or(stamp.modified), i));
            } else {
                result.undated += 1;
            }
        }
        dated.sort_unstable();
        let count = dated.len();
        if count == 0 {
            return Ok(result);
        }
        // Keep equal timestamps together, even across a frame boundary.
        // Leave the final frame for files without a usable timestamp.
        let groups = 1 + dated
            .windows(2)
            .filter(|pair| pair[0].0 != pair[1].0)
            .count();
        let last = (groups - 1).min(179);
        let end = last + usize::from(result.undated > 0);
        result.frames = end + 1;
        result.reveal = vec![end; layout.nodes.len()];
        let mut previous = None;
        let mut rank = 0usize;
        for (time, i) in dated {
            if previous.is_some_and(|t| t != time) {
                rank += 1;
            }
            previous = Some(time);
            result.reveal[i] = rank * last / (groups - 1).max(1);
        }
        for &(a, b, _) in &layout.edges {
            if cancel() {
                return Err(CANCELLED.into());
            }
            if virtual_node[b] && !virtual_node[a] {
                result.reveal[b] = result.reveal[b].min(result.reveal[a]);
            }
            if virtual_node[a] && !virtual_node[b] {
                result.reveal[a] = result.reveal[a].min(result.reveal[b]);
            }
        }
        Ok(result)
    }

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

// Ranges always refer to the use site, even when the target is defined elsewhere.
fn text_links(
    text: &str,
    revision: Option<Arc<blake3::Hash>>,
) -> impl Iterator<Item = (Option<TextOrigin>, String)> + '_ {
    let mut cursor = 0;
    let mut row = 0;
    let mut column = 0;
    crate::defined_links::occurrences(text).map(move |(span, pos, raw)| {
        let gap = &text[cursor..span.start];
        if revision.is_none() {
            column = match gap.rsplit_once('\n') {
                Some((_, tail)) => tail.encode_utf16().count() as u32,
                None => column + gap.encode_utf16().count() as u32,
            };
        }
        row += gap.bytes().filter(|&b| b == b'\n').count() as u32;
        cursor = span.start;
        let site = TextOrigin {
            revision: revision.clone(),
            row,
            column,
            offset: if span.contains(&pos) { pos } else { span.start },
            span,
        };
        (Some(site), crate::references::logical(raw))
    })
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
            let revision = Arc::new(blake3::hash(text.as_bytes()));
            facts.links = text_links(&text, Some(revision.clone()))
                .map(|(site, target)| (site, target, None))
                .collect();
            let mut variants = std::collections::BTreeSet::new();
            let sites = tag_sites(&text, &mut variants);
            facts.tag_variants = variants.into_iter().collect();
            if !sites.is_empty() {
                let breaks: Vec<_> = text.match_indices('\n').map(|(i, _)| i).collect();
                facts.tags = sites
                    .into_iter()
                    .map(|(name, span)| {
                        let row = breaks.partition_point(|&i| i < span.start) as u32;
                        (
                            name,
                            TextOrigin {
                                revision: Some(revision.clone()),
                                row,
                                column: 0,
                                offset: span.start,
                                span,
                            },
                        )
                    })
                    .collect();
            }
        } else {
            let bytes = fs::read(v.checked_entry(path)?).map_err(err)?;
            let json: serde_json::Value =
                serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                    .map_err(|e| format!("{path} · {e}"))?;
            let revision: Arc<str> = v.revision(path, &bytes).into();
            for (position, node) in json["nodes"].as_array().into_iter().flatten().enumerate() {
                if cancel() {
                    return Err(CANCELLED.into());
                }
                let file = node["type"] == "file";
                let targets = if file {
                    let Some(path) = node["file"].as_str() else {
                        continue;
                    };
                    vec![(None, path.to_owned())]
                } else if node["type"] == "text" {
                    let Some(text) = node["text"].as_str() else {
                        continue;
                    };
                    text_links(text, None).collect()
                } else {
                    continue;
                };
                if targets.is_empty() {
                    continue;
                }
                let id = node["id"].as_str().unwrap_or_default().to_owned();
                facts.card_bytes += id.capacity()
                    + std::mem::size_of::<CardOrigin>()
                    + 2 * std::mem::size_of::<usize>();
                let card = Arc::new(CardOrigin {
                    id,
                    position,
                    file,
                    revision: revision.clone(),
                });
                facts.links.extend(
                    targets
                        .into_iter()
                        .map(|(site, target)| (site, target, Some(card.clone()))),
                );
            }
        }
        Ok(facts)
    }
    fn bytes(&self, path: &str) -> usize {
        256 + path.len()
            + self.card_bytes
            + self.links.capacity()
                * std::mem::size_of::<(Option<TextOrigin>, String, Option<Arc<CardOrigin>>)>()
            + self
                .links
                .iter()
                .map(|(_, s, _)| s.capacity())
                .sum::<usize>()
            + self.tag_variants.capacity() * std::mem::size_of::<Arc<str>>()
            + self
                .tag_variants
                .iter()
                .map(|s| s.len() + 2 * std::mem::size_of::<usize>())
                .sum::<usize>()
            + self.tags.capacity() * std::mem::size_of::<(String, TextOrigin)>()
            + self.tags.iter().map(|(s, _)| s.capacity()).sum::<usize>()
    }
    fn connect(&self, index: &mut Index, from: usize, names: &mut HashMap<String, String>) {
        for (origin, link, card) in &self.links {
            index.connect(from, link.clone(), origin.clone(), card.clone())
        }
        for (tag, origin) in &self.tags {
            let name = names
                .entry(tag.to_lowercase())
                .or_insert_with(|| tag.clone());
            let to = index.add(name, Kind::Tag);
            if name != tag {
                index
                    .tag_variants
                    .entry(to)
                    .or_default()
                    .insert(Arc::from(tag.as_str()));
            }
            index.links.push(Reference {
                site: Some(origin.clone()),
                card: None,
                from,
                to,
                raw: tag.clone(),
                offset: None,
                ambiguous: false,
            })
        }
        for spelling in &self.tag_variants {
            index
                .tag_variants
                .entry(from)
                .or_default()
                .insert(spelling.clone());
            if let Some(name) = names.get(&spelling.to_lowercase())
                && name != spelling.as_ref()
                && let Some(&to) = index.ids.get(name)
            {
                index
                    .tag_variants
                    .entry(to)
                    .or_default()
                    .insert(spelling.clone());
            }
        }
    }
}

impl Vault {
    pub fn graph_snapshot(
        &self,
        previous: Option<&Snapshot>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Result<(Index, Snapshot)> {
        self.graph_snapshot_excluding(previous, &crate::Exclusions::default(), cancel)
    }

    /// Keep all file IDs for link resolution and watch positions. Only
    /// included sources contribute links, tag spellings and missing nodes.
    pub fn graph_snapshot_excluding(
        &self,
        previous: Option<&Snapshot>,
        excluded: &crate::Exclusions,
        cancel: impl Fn() -> bool + Sync,
    ) -> Result<(Index, Snapshot)> {
        self.graph_snapshot_after_writes(previous, excluded, &Default::default(), cancel)
    }

    /// Known writes override directory timestamps even when another view or
    /// a running background job still holds the previous immutable snapshot.
    pub fn graph_snapshot_after_writes(
        &self,
        previous: Option<&Snapshot>,
        excluded: &crate::Exclusions,
        written: &std::collections::BTreeSet<String>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Result<(Index, Snapshot)> {
        let watch = QueryWatch::capture_excluding(self, excluded, &cancel).ok_or(CANCELLED)?;
        let mut snapshot = Snapshot {
            root: self.root.clone(),
            documents: HashMap::new(),
            watch,
            bytes: 0,
            reads: 0,
            skipped: 0,
            excluded_sources: 0,
            first_error: None,
            oldest: Instant::now(),
            reused: 0,
        };
        let index = self.build_index(
            previous.filter(|s| s.root == self.root),
            Some(&mut snapshot),
            excluded,
            written,
            cancel,
        )?;
        Ok((index, snapshot))
    }

    pub(super) fn build_index(
        &self,
        previous: Option<&Snapshot>,
        mut next: Option<&mut Snapshot>,
        excluded: &crate::Exclusions,
        written: &std::collections::BTreeSet<String>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Result<Index> {
        let mut index = self.path_index();
        if !excluded.is_empty() {
            index.scoped_to = Some(excluded.clone());
        }
        let mut names = HashMap::new();
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(6);
        let mut paths = self
            .paths
            .iter()
            .chain(&self.canvases)
            .enumerate()
            .peekable();
        while paths.peek().is_some() {
            let mut batch = Vec::new();
            for (i, path) in paths.by_ref().take(8192) {
                if cancel() {
                    return Err(CANCELLED.into());
                }
                if next
                    .as_ref()
                    .map_or_else(|| excluded.matches(path), |s| s.watch.excluded_at(i))
                {
                    if let Some(snapshot) = next.as_deref_mut() {
                        snapshot.excluded_sources += 1;
                    }
                    continue;
                }
                let stamp = next.as_ref().and_then(|s| s.watch.stamp_at(i));
                let cached = previous
                    .and_then(|s| s.documents.get(path))
                    .filter(|entry| {
                        Some(entry.stamp) == stamp
                            && !written.contains(path)
                            && entry.parsed.elapsed() < crate::index::LIFETIME
                    });
                batch.push((path, i >= self.paths.len(), stamp, cached))
            }
            if batch.is_empty() {
                continue;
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
