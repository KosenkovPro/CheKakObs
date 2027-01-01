//! Read-only wikilink and inline tag completion. The editor owns replacement and undo.
use super::*;
use index::{Scan, Stamp};
mod excerpt;
mod ranking;
pub use excerpt::{block_excerpt, block_hit, block_query, flat_text};
mod base_views;
mod tag_completion;
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub use tag_completion::CanvasTagDraft;

#[derive(Debug, Clone)]
pub struct Query {
    at: usize,
    pub range: Range<usize>,
    input: String,
    tag: bool,
    names_only: bool,
    existing_only: bool,
    label: Option<String>,
}
impl Query {
    /// Complete a whole YAML value without proposing edits to another file.
    pub fn property(text: &str) -> Option<Self> {
        text.strip_prefix('!').unwrap_or(text).strip_prefix("[[")?;
        if text.len() > 1027 {
            return None;
        }
        let mut query = Self::parse(text, text.len())?;
        if query.range.start != usize::from(text.starts_with('!')) {
            return None;
        }
        query.existing_only = true;
        Some(query)
    }

    /// A tag property edits a separate form field. The empty range keeps it
    /// distinct from an inline token and never addresses Markdown source.
    pub fn property_tag(value: &str) -> Option<Self> {
        let value = value.trim();
        let name = value.strip_prefix('#').unwrap_or(value);
        if name.len() > 1024 || name.contains('#') {
            return None;
        }
        let probe = format!("#{name}");
        let mut query = tag_completion::query(&probe, probe.len())?;
        query.range = 0..0;
        query.at = 0;
        Some(query)
    }

    pub fn editor(text: &str, at: usize) -> Option<Self> {
        Self::parse(text, at).or_else(|| tag_completion::query(text, at))
    }
    pub fn is_tag(&self) -> bool {
        self.tag
    }

    pub fn searches_fragments(&self) -> bool {
        matches!(self.parts().0, Mode::Fragment(..))
    }

    pub fn first_pass(&self) -> Option<Self> {
        (!self.tag && !self.input.is_empty() && !self.searches_fragments()).then(|| Self {
            names_only: true,
            ..self.clone()
        })
    }
    pub fn parse(text: &str, at: usize) -> Option<Self> {
        let prefix = text.get(..at)?;
        let start = prefix.rfind("[[")?;
        let input = &prefix[start + 2..];
        if input.len() > 1024
            || input.contains(['[', ']', '\r', '\n', '|'])
            || prefix[..start].ends_with('[')
            || prefix[..start]
                .bytes()
                .rev()
                .take_while(|b| *b == b'\\')
                .count()
                % 2
                == 1
            || templates::check_body_position(text, start).is_err()
            || references::mask_code(text).as_bytes()[start] != b'['
        {
            return None;
        }
        let tail = &text[at..];
        let mut label = None;
        let end = if let Some((rest, _)) = tail
            .split_once("]]")
            .filter(|(s, _)| s.len() <= 1024 && !s.contains(['[', ']', '\n', '\r']))
        {
            if let Some((_, suffix)) = rest.split_once('|') {
                label = Some(suffix.to_owned())
            }
            at + rest.len() + 2
        } else if tail.starts_with('|') {
            return None;
        } else if tail.starts_with(']') {
            at + 1
        } else {
            at
        };
        Some(Self {
            at,
            range: start..end,
            input: input.trim_start().to_owned(),
            tag: false,
            names_only: false,
            existing_only: false,
            label,
        })
    }
}
#[derive(Clone, Debug)]
pub struct Choice {
    pub path: String,
    pub label: String,
    pub link: String,
    pub excluded: bool,
    pub tag_count: Option<usize>,
    /// Other unsaved notes contributing to tag_count, not occurrences.
    pub tag_draft_count: usize,
    /// Canvas files with an exact occurrence, separate from Markdown notes.
    pub tag_canvas_count: usize,
    pub tag_canvas_draft_count: usize,
    /// Source rows of a Markdown target before accepting the completion.
    pub target_rows: Option<Range<usize>>,
    alias: Option<String>,
    draft_digest: Option<blake3::Hash>,
    fragment: Option<String>,
    anchor: Option<block_links::Anchor>,
    rev: Option<String>,
}
impl Choice {
    pub fn is_alias(&self) -> bool {
        self.alias.is_some()
    }

    pub fn draft_alias(&self) -> bool {
        self.is_alias() && self.draft_digest.is_some()
    }

    pub fn note_fragment(&self) -> bool {
        self.fragment.is_some() && self.base_view().is_none()
    }

    pub fn draft_fragment(&self) -> bool {
        self.note_fragment() && self.draft_digest.is_some()
    }

    /// Supply the current unsaved destination, or None for a clean file.
    /// A newly dirty target also invalidates a disk-based suggestion.
    pub fn confirm_fragment(mut self, current: Option<&str>) -> Option<Self> {
        if !self.note_fragment()
            || current.map(|text| blake3::hash(text.as_bytes())) != self.draft_digest
        {
            return None;
        }
        self.draft_digest = None;
        Some(self)
    }

    /// The editor must supply the destination's current committed header.
    /// The saved revision is checked independently by valid() before editing.
    pub fn confirm_alias(mut self, header: Option<&str>) -> Option<Self> {
        if !self.is_alias() {
            return None;
        }
        if let Some(expected) = self.draft_digest {
            if blake3::hash(header?.as_bytes()) != expected {
                return None;
            }
            self.draft_digest = None;
        } else if let (Some(alias), Some(header)) = (&self.alias, header)
            && !aliases(header).contains(alias)
        {
            return None;
        }
        Some(self)
    }

    pub fn source_revision(&self) -> Option<&str> {
        self.rev.as_deref()
    }

    pub fn base_view(&self) -> Option<&str> {
        (self.fragment.is_some() && self.path.to_ascii_lowercase().ends_with(".base"))
            .then_some(self.label.as_str())
    }

    pub fn needs_id(&self) -> bool {
        self.anchor.is_some()
    }
    pub fn edit(
        &self,
        v: &Vault,
        source: &Note,
        draft: &str,
        q: &Query,
        format: LinkFormat,
    ) -> Result<block_links::Edit> {
        if !Query::editor(draft, q.at).is_some_and(|now| {
            now.tag == q.tag && now.range == q.range && now.input == q.input && now.label == q.label
        }) || !self.valid(v, &source.path, draft)
            || v.changed(&source.path, &source.rev)
        {
            return Err("Файл изменился · обновите подсказки".into());
        }
        let rendered = self.render_in_draft(v, &source.path, draft, q, format)?;
        block_links::Edit::prepare(
            v,
            source,
            draft,
            q.range.clone(),
            rendered,
            &self.path,
            self.anchor.as_ref(),
        )
    }

    /// Exact link or tag and optional block marker in pre-edit byte coordinates.
    pub fn preview(
        &self,
        v: &Vault,
        from: &str,
        draft: &str,
        q: &Query,
        format: LinkFormat,
    ) -> Result<(String, Option<(usize, String)>)> {
        if !self.valid(v, from, draft) {
            return Err("Цель ссылки изменилась".into());
        }
        let marker = match &self.anchor {
            None => None,
            Some(a) if from == self.path => Some(a.preview(draft)?),
            Some(a) => Some(a.preview(&v.read(&self.path)?.text)?),
        };
        Ok((self.render_in_draft(v, from, draft, q, format)?, marker))
    }

    fn render_in_draft(
        &self,
        v: &Vault,
        from: &str,
        draft: &str,
        q: &Query,
        format: LinkFormat,
    ) -> Result<String> {
        if q.tag != self.tag_count.is_some() {
            return Err("Тип подсказки изменился".into());
        }
        let mut rendered = self.render(v, from, format)?;
        if rendered.contains('|') && draft.contains('|') {
            let rows = markdown_rows(draft);
            if let Some(row) = rows.iter().find(|r| r.source.contains(&q.range.start)) {
                if !row.contains_span(&q.range) {
                    return Err("Ссылка должна находиться в одной ячейке".into());
                }
                rendered = table_edit::escape_pipes(&rendered);
            }
        }
        Ok(rendered)
    }

    pub fn render(&self, v: &Vault, from: &str, format: LinkFormat) -> Result<String> {
        if self.tag_count.is_some() {
            return Ok(self.link.clone());
        }
        let caption = self.link.split_once('|').map(|(_, s)| s);
        let Some(fragment) = &self.fragment else {
            return v.new_link(from, &self.path, "", caption, format);
        };
        if let Some(name) = self.base_view() {
            let encoded = link_format::encode_trail(["", name], format.markdown);
            return v.link_with_fragment(
                from,
                &self.path,
                &format!("#{name}"),
                &encoded,
                caption,
                format,
            );
        }
        // Completion stores a wiki address. Decode each segment once so the
        // Markdown label is readable and the destination retains its boundaries.
        let parts = fragment
            .split('#')
            .map(|part| percent_encoding::percent_decode_str(part).decode_utf8())
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| "Некорректный адрес раздела")?;
        let encoded = link_format::encode_trail(parts.iter().map(|s| s.as_ref()), format.markdown);
        v.link_with_fragment(
            from,
            &self.path,
            &parts.join("#"),
            &encoded,
            caption,
            format,
        )
    }
    pub fn replacement(&self) -> String {
        if self.tag_count.is_some() {
            return self.link.clone();
        }
        format!("[[{}]]", self.link)
    }
    pub fn valid(&self, v: &Vault, from: &str, draft: &str) -> bool {
        if self.draft_digest.is_some() {
            return false;
        }
        if self.tag_count.is_some() {
            return self.path == from
                && self.link.starts_with('#')
                && tags::property_tag("tags", &self.link).is_some();
        }
        let name = self.link.split(['#', '|']).next().unwrap();
        if v.paths.contains(&self.path) {
            if v.resolve(from, &self.link).as_deref() != Some(&self.path) {
                return false;
            }
            if self.path == from {
                if let Some(alias) = &self.alias
                    && !aliases(draft).contains(alias)
                {
                    return false;
                }
                if let Some(a) = &self.anchor {
                    if !a.matches(draft) {
                        return false;
                    }
                } else if self.fragment.is_some() && fragment_row(draft, &self.link).is_none() {
                    return false;
                }
            } else if self
                .rev
                .as_ref()
                .is_some_and(|rev| v.changed(&self.path, rev))
            {
                return false;
            }
        } else if !v
            .attachment_target(from, name)
            .is_some_and(|p| p.as_deref() == Ok(self.path.as_str()))
        {
            return false;
        }
        if let Some(view) = self.base_view()
            && (self
                .rev
                .as_ref()
                .is_none_or(|rev| v.base_changed(&self.path, rev))
                || bases::view_fragment(&self.link).ok().flatten().as_deref() != Some(view))
        {
            return false;
        }
        let file = v.root.join(&self.path);
        file.canonicalize().is_ok_and(|p| p == file && p.is_file())
    }
}
fn safe(s: &str) -> bool {
    !s.is_empty() && !s.contains(['#', '|', '[', ']', '\n', '\r', ':']) && !s.contains("%%")
}
fn aliases(text: &str) -> Vec<String> {
    properties::aliases(text)
        .into_iter()
        .filter(|s| safe(s) && s.len() <= 1024)
        .collect()
}
struct Entry {
    stamp: Stamp,
    time: Instant,
    aliases: Vec<String>,
    rev: Option<String>,
}
#[derive(Default)]
struct State {
    root: PathBuf,
    items: HashMap<String, Entry>,
}
#[derive(Clone)]
struct AliasDraft {
    revision: String,
    header: blake3::Hash,
    names: Vec<String>,
}

#[derive(Clone)]
struct DocumentDraft {
    revision: String,
    read: Arc<dyn Fn() -> Option<String> + Send + Sync>,
}

struct FragmentMatch {
    address: String,
    anchor: Option<block_links::Anchor>,
    rows: Range<usize>,
    digest: Option<blake3::Hash>,
}

#[derive(Clone, Default)]
pub struct Cache {
    files: Arc<Mutex<State>>,
    tags: Arc<Mutex<tag_completion::Cache>>,
    drafts: HashMap<String, AliasDraft>,
    documents: HashMap<String, DocumentDraft>,
    canvas_drafts: HashMap<String, Vec<CanvasTagDraft>>,
}
#[derive(Default)]
pub struct Suggestions {
    pub choices: Vec<Choice>,
    pub more: bool,
    pub matched: usize,
}
fn address(v: &Vault, from: &str, path: &str, duplicate: bool) -> String {
    let note = v.paths.contains(path);
    let stem = if note { &path[..path.len() - 3] } else { path };
    if !duplicate {
        return stem.rsplit('/').next().unwrap().to_string();
    }
    if stem.contains('/')
        && if note {
            v.resolve(from, stem).as_deref() == Some(path)
        } else {
            v.attachment_target(from, stem)
                .is_some_and(|r| r.as_deref() == Ok(path))
        }
    {
        return stem.into();
    }
    rename::address(from, path, if note { "./" } else { "./asset.md" }, true)
}

pub(crate) fn block_sources(text: &str) -> Vec<(&str, String, Range<usize>)> {
    let targets = references::block_targets(text, None);
    if targets.is_empty() {
        return Vec::new();
    }
    let (projected, _) = crate::delimiters::project(text);
    let mut offsets = vec![0];
    offsets.extend(projected.match_indices('\n').map(|(i, _)| i + 1));
    let at = |row: usize| offsets.get(row).copied().unwrap_or(projected.len());
    targets
        .into_iter()
        .map(|target| {
            let source = &projected[at(target.rows.start)..at(target.rows.end)];
            let body = if target.rows.contains(&target.marker) {
                source.trim_end().strip_suffix(target.id).unwrap_or(source)
            } else {
                source
            };
            (target.id, flat_text(body), target.rows)
        })
        .collect()
}

pub(crate) fn block_label(flat: &str, id: &str, query: &str, limit: usize) -> Option<String> {
    let by_id = id.to_ascii_lowercase().contains(query);
    if let Some((mut shown, _)) = block_excerpt(flat, if by_id { "" } else { query }, limit) {
        if !shown.is_empty() {
            shown.push(' ');
        }
        shown.push_str(id);
        return Some(shown);
    }
    // A literal query can straddle the last word and the marker.
    if !query.contains('^') || flat.is_empty() {
        return None;
    }
    block_excerpt(&format!("{flat} {id}"), query, limit + id.len()).map(|(shown, _)| shown)
}

pub(crate) fn fragments(
    text: &str,
    blocks: bool,
    needle: &str,
) -> Vec<(String, String, Range<usize>)> {
    let mut list = Vec::new();
    if blocks {
        let query = block_query(needle);
        let limit = 140.max(query.chars().count() + 12);
        for (id, flat, rows) in block_sources(text) {
            if let Some(label) = block_label(&flat, id, &query, limit) {
                list.push((format!("#{id}"), label, rows));
            }
        }
    } else {
        let headings = navigation_outline(text);
        let query = references::heading_key(needle);
        let needle = query.as_str();
        let mut counts = HashMap::new();
        // Both rendered captions and their Markdown are valid destinations.
        // Qualify a caption if it collides with either form of another row.
        for h in &headings {
            let display = references::heading_key(&h.title);
            if h.source_title != h.title {
                let raw = references::heading_key(&h.source_title);
                if raw != display {
                    *counts.entry(raw).or_insert(0usize) += 1;
                }
            }
            *counts.entry(display).or_insert(0usize) += 1;
        }
        let mut ancestors = Vec::new();
        for h in &headings {
            ancestors.truncate(h.depth);
            ancestors.push(h.title.as_str());
            let full = ancestors.join("#");
            if !references::heading_key(&full).contains(needle)
                && !references::heading_key(&link_format::encode_trail(
                    ancestors.iter().copied(),
                    false,
                ))
                .contains(needle)
            {
                continue;
            }
            let qualified = counts[&references::heading_key(&h.title)] > 1 || needle.contains('#');
            let parts = if qualified {
                &ancestors[..]
            } else {
                &ancestors[h.depth..]
            };
            if parts.len() > 64
                || parts[0].starts_with('^')
                || parts
                    .iter()
                    .any(|part| part.is_empty() || part.contains(['|', '[', ']', '\n', '\r']))
            {
                continue;
            }
            let address = link_format::encode_trail(parts.iter().copied(), false);
            if qualified
                && references::navigation_range(&headings, &address)
                    .is_none_or(|rows| rows.start != h.row)
            {
                continue;
            }
            let label = if qualified && parts.len() > 1 {
                parts.join(" › ")
            } else {
                h.title.clone()
            };
            list.push((
                format!("#{address}"),
                format!("{} {label}", "#".repeat(h.level)),
                h.row..h.end,
            ))
        }
    }
    list
}
enum Mode<'a> {
    File,
    Fragment(Option<&'a str>, bool),
}
impl Query {
    fn parts(&self) -> (Mode<'_>, &str) {
        let input = self.input.trim();
        if let Some(key) = input.strip_prefix("##") {
            (Mode::Fragment(None, false), key)
        } else if let Some(key) = input.strip_prefix("^^") {
            (Mode::Fragment(None, true), key)
        } else if let Some((name, key)) = input.split_once('#') {
            (
                Mode::Fragment(Some(name.trim()), key.starts_with('^')),
                key.strip_prefix('^').unwrap_or(key),
            )
        } else {
            (Mode::File, input)
        }
    }

    /// The term used for ranking, without the file qualifier or fragment syntax.
    pub fn search_term(&self) -> &str {
        if self.tag {
            return &self.input;
        }
        if let Some((path, term)) = self.input.split_once('#')
            && path.trim().to_ascii_lowercase().ends_with(".base")
        {
            return term.trim();
        }
        self.parts().1.trim()
    }
}

type Ranked<'a> = (usize, Box<dyn Iterator<Item = Choice> + 'a>);

impl Cache {
    /// A request-local overlay, never written into the shared disk cache.
    /// Even an empty header masks previously saved aliases.
    pub fn with_alias_drafts(
        mut self,
        drafts: impl Iterator<Item = (String, String, String)>,
    ) -> Self {
        self.drafts = drafts
            .map(|(path, revision, header)| {
                let item = AliasDraft {
                    revision,
                    header: blake3::hash(header.as_bytes()),
                    names: aliases(&header),
                };
                (path, item)
            })
            .collect();
        self
    }

    /// Lazily read editor snapshots for tags and matching fragment targets.
    /// An unavailable editor masks its disk copy. Draft text is never cached.
    pub fn with_document_drafts<F>(
        mut self,
        drafts: impl Iterator<Item = (String, String, F)>,
    ) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        self.documents = drafts
            .map(|(path, revision, read)| {
                (
                    path,
                    DocumentDraft {
                        revision,
                        read: Arc::new(read),
                    },
                )
            })
            .collect();
        self
    }

    pub fn complete(
        &self,
        v: &Vault,
        from: &str,
        draft: &str,
        q: &Query,
        excluded: &Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Suggestions {
        let Some((matched, rows)) = self.ranked(v, from, draft, q, excluded, &cancel) else {
            return Suggestions::default();
        };
        let mut choices = Vec::with_capacity(rows.size_hint().0);
        for row in rows {
            if cancel() {
                return Suggestions::default();
            }
            choices.push(row);
        }
        Suggestions {
            matched,
            more: choices.len() < matched,
            choices,
        }
    }

    /// Render destinations only until the property form has enough distinct, valid choices.
    pub fn property_choices<'a>(
        &self,
        v: &'a Vault,
        from: &'a str,
        draft: &str,
        q: &'a Query,
        excluded: &Exclusions,
        cancel: impl Fn() -> bool + 'a,
    ) -> impl Iterator<Item = Choice> + 'a {
        self.ranked(v, from, draft, q, excluded, &cancel)
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .take_while(move |_| !cancel())
    }

    fn ranked<'a>(
        &self,
        v: &'a Vault,
        from: &'a str,
        draft: &str,
        q: &'a Query,
        excluded: &Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Option<Ranked<'a>> {
        if q.tag {
            return self.complete_tags(v, from, draft, q, excluded, cancel);
        }
        let (mode, key) = q.parts();
        if let Mode::Fragment(Some(target), _) = mode
            && let Some(resolved) = v.base_target(from, target)
        {
            return base_views::choices(v, from, q, target, resolved, excluded, cancel);
        }
        let needle = if matches!(mode, Mode::File) {
            crate::file_paths::key(key.trim()).into_owned()
        } else {
            key.trim().to_lowercase()
        };
        let target_key = if let Mode::Fragment(Some(target), _) = mode {
            Some(crate::file_paths::key(target))
        } else {
            None
        };
        let mut aliases_cache = (matches!(mode, Mode::File) && !needle.is_empty() && !q.names_only)
            .then(|| self.files.lock().unwrap());
        if let Some(state) = aliases_cache.as_deref_mut()
            && state.root != v.root
        {
            *state = State {
                root: v.root.clone(),
                items: Default::default(),
            }
        }
        let mut scan = Scan::default();
        let mut counts = HashMap::new();
        let mut ranked = ranking::Ranking::default();
        let mut push = |path: &str,
                        label: String,
                        rank: u8,
                        alias: Option<String>,
                        item: Option<FragmentMatch>,
                        rev: Option<String>| {
            let (fragment, anchor, target_rows, digest) = match item {
                Some(hit) => (Some(hit.address), hit.anchor, Some(hit.rows), hit.digest),
                None => (None, None, None, None),
            };
            let excluded = excluded.matches(path);
            ranked.push(
                rank,
                Choice {
                    path: path.into(),
                    label,
                    link: String::new(),
                    tag_count: None,
                    tag_draft_count: 0,
                    tag_canvas_count: 0,
                    tag_canvas_draft_count: 0,
                    target_rows,
                    excluded,
                    draft_digest: if alias.is_some() && path != from {
                        self.drafts.get(path).map(|d| d.header)
                    } else {
                        digest
                    },
                    alias,
                    fragment,
                    anchor,
                    rev,
                },
                from,
                q.label.as_deref(),
            );
        };
        for path in v.paths.iter().chain(&v.canvases).chain(&v.assets) {
            if cancel() {
                return None;
            }
            let base = path.rsplit('/').next().unwrap();
            *counts.entry(crate::file_paths::key(base)).or_insert(0usize) += 1;
            if !safe(path) {
                continue;
            }
            let note = v.paths.contains(path);
            let name = if note { &base[..base.len() - 3] } else { base };
            match mode {
                Mode::File => {
                    let lower = crate::file_paths::key(name);
                    let found = crate::file_paths::key(path).contains(&needle);
                    if found {
                        let rank = if lower == needle {
                            0
                        } else if lower.starts_with(&needle) {
                            1
                        } else {
                            2
                        };
                        push(path, name.into(), rank, None, None, None)
                    }
                    if !note {
                        continue;
                    }
                    let Some(state) = aliases_cache.as_deref_mut() else {
                        continue;
                    };
                    let mut add_alias = |names: &[String], rev: Option<&String>| {
                        for alias in names {
                            if cancel() {
                                return;
                            }
                            let a = crate::file_paths::key(alias);
                            if a.contains(&needle) && a != lower {
                                push(
                                    path,
                                    alias.clone(),
                                    if a == needle {
                                        0
                                    } else if a.starts_with(&needle) {
                                        1
                                    } else {
                                        3
                                    },
                                    Some(alias.clone()),
                                    None,
                                    rev.cloned(),
                                )
                            }
                        }
                    };
                    if path == from {
                        add_alias(&aliases(draft), None);
                        continue;
                    }
                    if let Some(overlay) = self.drafts.get(path) {
                        add_alias(&overlay.names, Some(&overlay.revision));
                        continue;
                    }
                    let stamp = scan.stamp(&v.root, path);
                    if let Some(entry) = state.items.get(path)
                        && Some(entry.stamp) == stamp
                        && entry.time.elapsed() < Duration::from_secs(300)
                    {
                        add_alias(&entry.aliases, entry.rev.as_ref());
                        continue;
                    }
                    let Ok(file) = v.checked(path) else { continue };
                    let Ok(file) = fs::File::open(file) else {
                        continue;
                    };
                    let mut reader = std::io::BufReader::new(file);
                    let Ok(header) = properties::alias_header(&mut reader) else {
                        continue;
                    };
                    let Ok(text) = std::str::from_utf8(&header) else {
                        continue;
                    };
                    let names = aliases(text);
                    // Preserve a whole-file revision for stale choice rejection.
                    // Files without usable aliases require no further reads.
                    let rev = if names.is_empty() {
                        None
                    } else {
                        let mut hasher = v.revision_hasher(path);
                        hasher.update(&header);
                        if std::io::copy(&mut reader, &mut hasher).is_err() {
                            continue;
                        }
                        Some(hasher.finalize().to_hex().to_string())
                    };
                    add_alias(&names, rev.as_ref());
                    // Large alias lists participate in ranking without displacing the cache.
                    if let Some(stamp) = stamp
                        && names.len() <= 100
                        && (state.items.len() < 200000 || state.items.contains_key(path))
                    {
                        state.items.insert(
                            path.clone(),
                            Entry {
                                time: Instant::now(),
                                stamp,
                                aliases: names,
                                rev,
                            },
                        );
                    }
                }
                Mode::Fragment(target, blocks) => {
                    if !note {
                        continue;
                    }
                    if let Some(target) = target {
                        if target.is_empty() {
                            if path != from {
                                continue;
                            }
                        } else if ![name, path.as_str(), &path[..path.len() - 3], base]
                            .iter()
                            .any(|s| {
                                target_key.as_deref() == Some(crate::file_paths::key(s).as_ref())
                            })
                            && !(target.starts_with('.')
                                && v.resolve(from, target).as_ref() == Some(path))
                        {
                            continue;
                        }
                    }
                    let snapshot;
                    let (text, rev, digest) = if path == from {
                        (draft, None, None)
                    } else if let Some(target) = self.documents.get(path) {
                        let Some(value) = (target.read)() else {
                            continue;
                        };
                        snapshot = value;
                        let hash = blake3::hash(snapshot.as_bytes());
                        (snapshot.as_str(), Some(target.revision.clone()), Some(hash))
                    } else {
                        let Ok(note) = v.read(path) else { continue };
                        snapshot = note.text;
                        (snapshot.as_str(), Some(note.rev), None)
                    };
                    for (fragment, label, rows) in fragments(text, blocks, &needle) {
                        if cancel() {
                            return None;
                        }
                        let exact_id = blocks
                            && fragment.strip_prefix("#^").is_some_and(|id| {
                                id.eq_ignore_ascii_case(needle.trim_start_matches('^'))
                            });
                        let rank = if exact_id { 0 } else { 1 };
                        push(
                            path,
                            label,
                            rank,
                            None,
                            Some(FragmentMatch {
                                address: fragment,
                                anchor: None,
                                rows,
                                digest,
                            }),
                            rev.clone(),
                        )
                    }
                    // Creating an ID in another document is a two-file
                    // operation and requires a clean destination revision.
                    if blocks && !q.existing_only && digest.is_none() {
                        block_links::visit_candidates(
                            text,
                            &needle,
                            (path == from).then_some(&q.range),
                            None,
                            |anchor, label| {
                                if cancel() {
                                    return false;
                                }
                                let rows = anchor.rows.clone();
                                push(
                                    path,
                                    label,
                                    2,
                                    None,
                                    Some(FragmentMatch {
                                        address: anchor.fragment().to_owned(),
                                        anchor: Some(anchor),
                                        rows,
                                        digest: None,
                                    }),
                                    rev.clone(),
                                );
                                true
                            },
                        );
                    }
                }
            }
        }
        drop(aliases_cache);
        if cancel() {
            return None;
        }
        let (matched, choices) = ranked.finish();
        let rows = choices.map(move |mut choice| {
            let base = choice.path.rsplit('/').next().unwrap();
            let local = choice.path == from && choice.fragment.is_some();
            let mut link = if local {
                String::new()
            } else {
                address(
                    v,
                    from,
                    &choice.path,
                    counts[crate::file_paths::key(base).as_ref()] > 1,
                )
            };
            if let Some(fragment) = &choice.fragment {
                link.push_str(fragment)
            }
            if let Some(alias) = q.label.as_ref().or(choice.alias.as_ref()) {
                link.push('|');
                link.push_str(alias)
            }
            choice.link = link;
            choice
        });
        Some((matched, Box::new(rows)))
    }
}
