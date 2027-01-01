use super::*;
use std::cmp::Reverse;

/// The token may still be empty or end with a slash. Probe the same Markdown
/// visibility rules as the tag index with a valid temporary name.
pub(super) fn query(text: &str, at: usize) -> Option<Query> {
    static TOKEN: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^#[\pL\pM\pN\p{So}\p{Sk}\x{200D}_/-]*").unwrap());
    let prefix = text.get(..at)?;
    let start = prefix.rfind('#')?;
    if at - start > 1025
        || prefix[..start]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '[' | '{' | '>'))
    {
        return None;
    }
    let end = start + TOKEN.find(&text[start..])?.end();
    if end < at || end - start > 1025 || templates::check_body_position(text, start).is_err() {
        return None;
    }
    let line = prefix[..start].rsplit('\n').next()?;
    if line.rfind("[[").is_some_and(|i| !line[i..].contains("]]")) {
        return None;
    }
    let mut probe = text.to_owned();
    probe.replace_range(start..end, "#x");
    if !tags::occurrences(&probe)
        .iter()
        .any(|tag| tag.span.start == start)
    {
        return None;
    }
    Some(Query {
        at,
        range: start..end,
        input: text[start + 1..at].into(),
        tag: true,
        names_only: false,
        existing_only: true,
        label: None,
    })
}

#[derive(Default)]
pub(super) struct Cache {
    root: PathBuf,
    files: HashMap<String, (Stamp, Instant, Vec<String>)>,
}

fn distinct(text: &str, skip: Option<&Range<usize>>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    tags::occurrences(text)
        .into_iter()
        .filter(|t| skip != Some(&t.span) && seen.insert(t.name.to_lowercase()))
        .map(|t| t.name)
        .collect()
}

/// One committed text input, scoped to an exact board revision. None
/// identifies a new text card or group without a persistent object ID.
#[derive(Clone)]
pub struct CanvasTagDraft {
    pub path: String,
    pub revision: String,
    pub target: Option<CanvasMatch>,
    pub text: String,
}

fn canvas_names(
    v: &Vault,
    path: &str,
    drafts: &[CanvasTagDraft],
) -> Option<(Vec<String>, std::collections::HashSet<String>)> {
    let board = v.board(path).ok()?;
    let mut changes = HashMap::<(bool, &str), Option<&str>>::new();
    let mut added = tags::NoteTags::default();
    fn key(target: &CanvasMatch) -> (bool, &str) {
        match target {
            CanvasMatch::Node(id) => (false, id),
            CanvasMatch::Edge(id) => (true, id),
        }
    }
    for draft in drafts
        .iter()
        .filter(|d| d.revision == board.file_revision())
    {
        let Some(target) = &draft.target else {
            added.extend_text(&draft.text);
            continue;
        };
        let editable = match target {
            CanvasMatch::Node(id) => board
                .index
                .get(id)
                .and_then(|i| board.nodes.get(*i))
                .is_some_and(|node| {
                    matches!(
                        &node.kind,
                        board::Kind::Text { .. } | board::Kind::Group { .. }
                    )
                }),
            CanvasMatch::Edge(id) => board.edges.iter().any(|edge| edge.id == *id),
        };
        if !editable {
            continue;
        }
        // No arbitrary window precedence when the same field diverges.
        changes
            .entry(key(target))
            .and_modify(|previous| {
                if *previous != Some(draft.text.as_str()) {
                    *previous = None;
                }
            })
            .or_insert(Some(&draft.text));
    }
    let mut tags = tags::NoteTags::default();
    v.canvas_document(path, &board, true)
        .visit_canvas_fields(|target, text, _, _| {
            if !matches!(changes.get(&key(target)), Some(Some(_))) {
                tags.extend_text(text);
            }
        });
    // Empty labels have no search anchor, so include replacements separately.
    for text in changes.into_values().flatten() {
        added.extend_text(text);
    }
    let mut names = tags.direct_names();
    let mut seen: std::collections::HashSet<_> =
        names.iter().map(|name| name.to_lowercase()).collect();
    let mut edited = std::collections::HashSet::new();
    for name in added.direct_names() {
        let folded = name.to_lowercase();
        edited.insert(folded.clone());
        if seen.insert(folded) {
            names.push(name);
        }
    }
    Some((names, edited))
}

struct TagHit {
    name: String,
    notes: usize,
    drafts: usize,
    canvases: usize,
    canvas_drafts: usize,
    hidden: bool,
}

impl super::Cache {
    pub fn with_canvas_tag_drafts(mut self, drafts: impl Iterator<Item = CanvasTagDraft>) -> Self {
        self.canvas_drafts.clear();
        for draft in drafts {
            self.canvas_drafts
                .entry(draft.path.clone())
                .or_default()
                .push(draft);
        }
        self
    }

    pub(super) fn complete_tags<'a>(
        &self,
        v: &Vault,
        from: &'a str,
        draft: &str,
        q: &Query,
        excluded: &Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Option<Ranked<'a>> {
        let mut disk = self.tags.lock().unwrap();
        let cache = &mut *disk;
        if cache.root != v.root {
            cache.root = v.root.clone();
            cache.files.clear();
        }
        let mut scan = Scan::default();
        let needle = q.input.to_lowercase();
        let mut hits = HashMap::<String, TagHit>::new();
        // Property forms exclude values already present in YAML, but tags
        // found only in the Markdown body must remain selectable.
        let mut existing = std::collections::HashSet::new();
        if q.range.is_empty() {
            let end = draft.len() - properties::body(draft).len();
            if end > 0 {
                existing.extend(
                    distinct(&draft[..end], None)
                        .into_iter()
                        .map(|name| name.to_lowercase()),
                );
            }
        }
        for path in v.paths.iter().chain(&v.canvases) {
            if cancel() {
                return None;
            }
            let canvas = v.is_board(path);
            let local;
            let mut unsaved = false;
            let mut edited_tags = None;
            let names = if path == from {
                local = distinct(draft, Some(&q.range));
                &local
            } else if canvas && let Some(drafts) = self.canvas_drafts.get(path) {
                let Some((names, changed)) = canvas_names(v, path, drafts) else {
                    continue;
                };
                local = names;
                edited_tags = Some(changed);
                &local
            } else if let Some(target) = self.documents.get(path) {
                let Some(text) = (target.read)() else {
                    continue;
                };
                unsaved = true;
                local = distinct(&text, None);
                &local
            } else {
                let stamp = scan.stamp(&v.root, path);
                if let Some((old, time, names)) = cache.files.get(path)
                    && Some(*old) == stamp
                    && time.elapsed() < Duration::from_secs(300)
                {
                    names
                } else {
                    local = if canvas {
                        let Ok(tags) = v.tags_for_file(path) else {
                            continue;
                        };
                        tags.direct_names()
                    } else {
                        let Ok(file) = v.checked(path) else { continue };
                        let Ok(raw) = fs::read_to_string(file) else {
                            continue;
                        };
                        distinct(
                            &raw.trim_start_matches('\u{feff}').replace("\r\n", "\n"),
                            None,
                        )
                    };
                    if let Some(stamp) = stamp
                        && (cache.files.len() < 200_000 || cache.files.contains_key(path))
                    {
                        cache
                            .files
                            .insert(path.clone(), (stamp, Instant::now(), local.clone()));
                    }
                    &local
                }
            };
            let hidden = excluded.matches(path);
            for name in names {
                let key = name.to_lowercase();
                if !key.contains(&needle) || existing.contains(&key) {
                    continue;
                }
                let edited = edited_tags.as_ref().is_some_and(|tags| tags.contains(&key));
                let row = hits.entry(key).or_insert_with(|| TagHit {
                    name: name.clone(),
                    notes: 0,
                    drafts: 0,
                    canvases: 0,
                    canvas_drafts: 0,
                    hidden,
                });
                if row.hidden && !hidden {
                    row.name.clone_from(name);
                }
                row.notes += usize::from(!canvas);
                row.canvases += usize::from(canvas);
                row.canvas_drafts += usize::from(edited);
                row.drafts += usize::from(unsaved);
                row.hidden &= hidden;
            }
        }
        drop(disk);
        let mut ranked = Vec::new();
        let segment = format!("/{needle}");
        let current = draft
            .get(q.range.clone())
            .unwrap_or_default()
            .to_lowercase();
        for (key, hit) in hits {
            if cancel() {
                return None;
            }
            let exact = if q.range.is_empty() {
                needle == key
            } else {
                current.strip_prefix('#') == Some(key.as_str())
            };
            let rank = if key.starts_with(&needle) {
                0
            } else if key.contains(&segment) {
                1
            } else {
                2
            };
            let order = (
                !exact,
                hit.hidden,
                rank,
                Reverse(hit.notes + hit.canvases),
                key,
            );
            ranked.push((order, hit));
        }
        ranked.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let matched = ranked.len();
        let mut bytes = 0;
        let rows = ranked
            .into_iter()
            .enumerate()
            .map_while(move |(i, (_, hit))| {
                let link = format!("#{}", hit.name);
                bytes += 2 * std::mem::size_of::<Choice>() + from.len() + 2 * link.len();
                if bytes > ranking::RESULT_BYTES && i > 0 {
                    return None;
                }
                Some(Choice {
                    path: from.into(),
                    label: link.clone(),
                    link,
                    excluded: hit.hidden,
                    tag_count: Some(hit.notes),
                    tag_draft_count: hit.drafts,
                    tag_canvas_count: hit.canvases,
                    tag_canvas_draft_count: hit.canvas_drafts,
                    alias: None,
                    draft_digest: None,
                    fragment: None,
                    anchor: None,
                    target_rows: None,
                    rev: None,
                })
            });
        Some((matched, Box::new(rows)))
    }
}
