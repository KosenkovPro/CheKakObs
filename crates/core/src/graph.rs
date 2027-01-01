use super::*;
mod cache;
mod import;
mod inline;
pub use import::{GraphImport, PARAMETER_LIMITS};
pub(crate) use inline::{
    caption as inline_caption, image as linked_image, images as linked_images,
    label_range as caption_range,
};
mod filter;
mod missing;
pub use cache::{Snapshot, Timeline};
pub use filter::{FilterIssue, FilterPlan, Group, Selection, is_path_filter};
pub use missing::{MissingPlan, MissingSource, MissingSources};
use std::collections::{BTreeMap, HashMap, VecDeque};

pub(super) fn occurrences(text: &str) -> Vec<(usize, String)> {
    crate::defined_links::occurrences(text)
        .map(|(r, pos, target)| {
            (
                if r.contains(&pos) { pos } else { r.start },
                references::logical(target),
            )
        })
        .collect()
}
pub(super) fn inline_links(
    text: &str,
) -> std::vec::IntoIter<(std::ops::Range<usize>, usize, &str)> {
    visible_links(text, &references::mask_code(text))
}
pub(super) fn visible_links<'a>(
    text: &'a str,
    visible: &str,
) -> std::vec::IntoIter<(std::ops::Range<usize>, usize, &'a str)> {
    static LINKS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"\[\[([^\]\n]+)\]\]|\[[^\]\n]*\]\((?:<([^>\n]+)>|((?:[^()\n]|\([^()\n]*\))+?))(?:[ \t]+(?:"[^"\n]*"|'[^'\n]*'|\([^()\n]*\)))?\)"#).unwrap()
    });
    let comments = if visible.contains("%%") {
        crate::delimiters::comments(
            visible,
            visible.len() - crate::properties::body(visible).len(),
        )
    } else {
        Vec::new()
    };
    let simple = LINKS
        .captures_iter(visible)
        .filter_map(|c| {
            if crate::delimiters::escaped(text, c.get(0)?.start()) {
                return None;
            }
            let m = c.iter().skip(1).flatten().next()?;
            let source = text.get(m.range())?;
            let range = c.get(0)?.range();
            // The fast path may stop at an escaped bracket or consume an
            // unmatched opener before the real link. Never expose that prefix.
            if c.get(1).is_none() && inline_caption(&text[range.clone()]).is_none() {
                return None;
            }
            let i = comments.partition_point(|span| span.end <= range.start);
            if comments.get(i).is_some_and(|span| span.start < range.end) {
                return None;
            }
            (source == m.as_str()).then_some((range, m.start(), source))
        })
        .collect::<Vec<_>>();
    inline::supplement(text, visible, &comments, simple).into_iter()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Note,
    Canvas,
    Attachment,
    Missing,
    Tag,
}
pub struct Node {
    pub path: String,
    pub kind: Kind,
}
enum CanvasSite {
    Node { position: usize, file: bool },
    Edge,
}
struct CanvasOrigin {
    id: String,
    site: CanvasSite,
    revision: std::sync::Arc<str>,
}
impl CanvasOrigin {
    fn position(&self) -> Option<usize> {
        match self.site {
            CanvasSite::Node { position, .. } => Some(position),
            CanvasSite::Edge => None,
        }
    }
    fn file(&self) -> bool {
        matches!(self.site, CanvasSite::Node { file: true, .. })
    }
}

#[derive(Clone)]
struct TextOrigin {
    // Canvas revisions are shared by all occurrences through CanvasOrigin.
    revision: Option<std::sync::Arc<blake3::Hash>>,
    span: std::ops::Range<usize>,
    row: u32,
    column: u32,
    offset: usize,
}

pub struct Reference {
    site: Option<TextOrigin>,
    card: Option<std::sync::Arc<CanvasOrigin>>,
    pub from: usize,
    pub to: usize,
    pub offset: Option<usize>,
    pub raw: String,
    pub ambiguous: bool,
}
#[derive(Default)]
pub struct Index {
    pub nodes: Vec<Node>,
    scoped_to: Option<crate::Exclusions>,
    pub links: Vec<Reference>,
    ids: HashMap<String, usize>,
    attachments: [crate::file_paths::IndexedPaths; 2],
    notes: crate::file_paths::IndexedPaths,
    // Search sees every spelling, while the graph keeps one edge per folded tag.
    tag_variants: HashMap<usize, BTreeSet<std::sync::Arc<str>>>,
    // Repeated tags have separate jump destinations, but do not add graph weight.
    extra_sources: HashMap<usize, Vec<Reference>>,
}
#[cfg(test)]
fn tags(text: &str) -> BTreeSet<String> {
    let mut names = BTreeMap::new();
    for tag in crate::tags::occurrences(text) {
        names
            .entry(tag.name.to_lowercase())
            .or_insert_with(|| format!("#{}", tag.name));
    }
    names.into_values().collect()
}
impl Reference {
    pub fn source_card(&self) -> Option<(&str, &str)> {
        let card = self.card.as_ref()?;
        card.position()?;
        (!card.id.is_empty()).then_some((&card.id, &card.revision))
    }

    pub fn source_edge(&self) -> Option<(&str, &str)> {
        let origin = self.card.as_ref()?;
        (matches!(origin.site, CanvasSite::Edge) && !origin.id.is_empty())
            .then_some((&origin.id, &origin.revision))
    }

    pub fn has_canvas_source(&self) -> bool {
        self.card
            .as_ref()
            .is_some_and(|origin| !origin.id.is_empty())
    }

    pub fn source_row(&self) -> Option<u32> {
        self.site
            .as_ref()
            .filter(|s| s.revision.is_some())
            .map(|m| m.row)
    }

    /// Byte positions in the decoded JSON text field. Preserve CRLF here.
    pub fn card_location(&self) -> Option<(u32, u32, std::ops::Range<usize>)> {
        self.source_card()?;
        self.canvas_location()
    }

    /// Byte positions in a decoded node field or edge label, preserving CRLF.
    pub fn canvas_location(&self) -> Option<(u32, u32, std::ops::Range<usize>)> {
        let site = self.site.as_ref()?;
        self.card.as_ref().filter(|c| !c.file())?;
        Some((site.row, site.column, site.span.clone()))
    }

    /// The selection is only valid for the normalized buffer used by the index.
    pub fn source_hit(&self) -> Option<crate::SearchHit> {
        let m = self.site.as_ref()?;
        Some(crate::SearchHit {
            line_offset: 0,
            span: m.span.clone(),
            revision: **m.revision.as_ref()?,
            canvas_raw_span: None,
            canvas: None,
            row: m.row,
            before: String::new(),
            matched: String::new(),
            after: String::new(),
        })
    }
}

impl Index {
    pub fn source_count(&self, link: usize) -> usize {
        if link >= self.links.len() {
            return 0;
        }
        1 + self.extra_sources.get(&link).map_or(0, Vec::len)
    }

    pub fn source_at(&self, link: usize, occurrence: usize) -> Option<&Reference> {
        if occurrence == 0 {
            self.links.get(link)
        } else {
            self.extra_sources.get(&link)?.get(occurrence - 1)
        }
    }

    pub fn excludes_source(&self, path: &str) -> bool {
        self.scoped_to
            .as_ref()
            .is_some_and(|rules| rules.matches(path))
    }

    fn add(&mut self, path: &str, kind: Kind) -> usize {
        if let Some(i) = self.ids.get(path) {
            return *i;
        }
        let id = self.nodes.len();
        self.ids.insert(path.into(), id);
        self.nodes.push(Node {
            path: path.into(),
            kind,
        });
        id
    }
    fn resolve(&self, from: usize, target: &str) -> Option<(usize, bool)> {
        if target.is_empty() {
            return Some((from, false));
        }
        let source = &self.nodes[from].path;
        // Match the attachment picker, including its lack of a preferred
        // folder for a bare name. An ambiguous edge keeps a stable witness.
        let [assets, canvases] = &self.attachments;
        let attachment = assets.indexed_file_with(canvases, source, target, true, |name| {
            let mut candidates = assets
                .candidates(name)
                .iter()
                .chain(canvases.candidates(name));
            let first = candidates.next()?.to_string();
            Some(if candidates.next().is_some() {
                Err(first)
            } else {
                Ok(first)
            })
        });
        if let Some(result) = attachment {
            let ambiguous = result.is_err();
            let path = result.unwrap_or_else(|first| first);
            return Some((*self.ids.get(&path)?, ambiguous));
        }
        let path = self.notes.resolve_with(source, target, |name| {
            self.notes.index().short(name).map(str::to_owned)
        })?;
        let leaf = path.rsplit('/').next()?;
        let ambiguous =
            !references::qualified(target, &path) && self.notes.candidates(leaf).len() > 1;
        Some((*self.ids.get(&path)?, ambiguous))
    }
    /// The edge endpoint is only a display representative for ambiguous
    /// short links. Return spellings from the exact snapshot behind that edge.
    pub fn link_candidates(&self, source: usize) -> &[std::sync::Arc<str>] {
        let Some(link) = self.links.get(source).filter(|l| l.ambiguous) else {
            return &[];
        };
        let node = &self.nodes[link.to];
        let name = node.path.rsplit('/').next().unwrap_or(&node.path);
        match node.kind {
            Kind::Note => self.notes.candidates(name),
            Kind::Attachment => self.attachments[0].candidates(name),
            Kind::Canvas => self.attachments[1].candidates(name),
            Kind::Missing | Kind::Tag => &[],
        }
    }

    pub(super) fn links_to(&self, from: &str, raw: &str, target: &str, canvas: bool) -> bool {
        let Some(&id) = self.ids.get(from) else {
            return false;
        };
        self.destination(id, raw, canvas)
            .is_some_and(|(to, _)| self.nodes[to].path == target)
    }
    pub(super) fn note_destination(&self, from: &str, raw: &str, file_card: bool) -> Option<&str> {
        let (to, _) = self.destination(*self.ids.get(from)?, raw, file_card)?;
        let node = &self.nodes[to];
        (node.kind == Kind::Note).then_some(node.path.as_str())
    }

    fn destination(&self, from: usize, raw: &str, canvas: bool) -> Option<(usize, bool)> {
        let name = references::path_part(raw).trim();
        if name.contains(':') || name.starts_with("//") {
            return None;
        }
        // A Canvas file node is a literal vault path, not a short wiki link.
        if canvas {
            return self.ids.get(raw).copied().map(|id| (id, false));
        }
        self.resolve(from, name)
    }
    fn connect(
        &mut self,
        from: usize,
        raw: String,
        site: Option<TextOrigin>,
        card: Option<std::sync::Arc<CanvasOrigin>>,
    ) {
        let file_card = card.as_ref().is_some_and(|c| c.file());
        let name = if file_card {
            raw.as_str()
        } else {
            references::path_part(&raw).trim()
        };
        if name.contains(':') || name.starts_with("//") {
            return;
        }
        let decoded = if file_card {
            std::borrow::Cow::Borrowed(name)
        } else {
            percent_encoding::percent_decode_str(name).decode_utf8_lossy()
        };
        let (to, ambiguous) = self
            .destination(from, &raw, file_card)
            .unwrap_or_else(|| (self.add(&decoded, Kind::Missing), false));
        self.links.push(Reference {
            card,
            from,
            to,
            offset: site
                .as_ref()
                .filter(|s| s.revision.is_some())
                .map(|m| m.offset),
            site,
            raw,
            ambiguous,
        });
    }
    pub fn backlinks(&self, target: &str) -> Vec<Backlink> {
        let Some(&to) = self.ids.get(target) else {
            return vec![];
        };
        let mut sources = BTreeMap::new();
        for edge in &self.links {
            if edge.to == to && edge.from != to {
                *sources.entry(edge.from).or_insert(0) += 1;
            }
        }
        sources
            .into_iter()
            .map(|(i, count)| Backlink {
                path: self.nodes[i].path.clone(),
                count,
                canvas: self.nodes[i].kind == Kind::Canvas,
            })
            .collect()
    }
}
impl Vault {
    pub fn link_index(&self) -> Result<Index> {
        self.index_until(|| false)
    }
    pub fn index_until(&self, cancel: impl Fn() -> bool + Sync) -> Result<Index> {
        self.build_index(
            None,
            None,
            &crate::Exclusions::default(),
            &Default::default(),
            cancel,
        )
    }
    pub(super) fn path_index(&self) -> Index {
        let mut index = Index {
            notes: self.paths.clone(),
            attachments: [self.assets.clone(), self.canvases.clone()],
            ..Default::default()
        };
        for (paths, kind) in [
            (&self.paths, Kind::Note),
            (&self.canvases, Kind::Canvas),
            (&self.assets, Kind::Attachment),
        ] {
            for path in paths {
                index.add(path, kind);
            }
        }
        index
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub local: Option<String>,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub incoming: bool,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub outgoing: bool,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub neighbor_links: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, [f32; 2]>,
    pub depth: usize,
    pub query: String,
    pub tags: bool,
    pub attachments: bool,
    pub existing_only: bool,
    pub orphans: bool,
    pub center: f32,
    pub repel: f32,
    pub strength: f32,
    pub distance: f32,
}
fn enabled() -> bool {
    true
}
fn is_enabled(value: &bool) -> bool {
    *value
}

impl Default for Options {
    fn default() -> Self {
        Self {
            local: None,
            incoming: true,
            outgoing: true,
            neighbor_links: true,
            pins: BTreeMap::new(),
            depth: 1,
            query: String::new(),
            tags: false,
            attachments: false,
            existing_only: false,
            orphans: true,
            center: 0.52,
            repel: 10.,
            strength: 1.,
            distance: 250.,
        }
    }
}
impl Options {
    pub const MIN_DEPTH: usize = 1;
    pub const MAX_DEPTH: usize = 10;
    pub const MAX_PINS: usize = 1024;
    fn valid_pin(path: &str, at: [f32; 2]) -> bool {
        !path.is_empty()
            && path.len() <= 4096
            && !path.chars().any(char::is_control)
            && at.iter().all(|v| v.is_finite() && v.abs() <= 10_000_000.)
    }
    pub(crate) fn valid_pins(&self) -> bool {
        self.pins.len() <= Self::MAX_PINS
            && self
                .pins
                .iter()
                .all(|(path, &at)| Self::valid_pin(path, at))
    }
    pub fn pin(&mut self, path: String, at: [f32; 2]) -> Result<()> {
        if self.local.as_ref() == Some(&path) {
            return Err("Центр локального графа закреплён автоматически".into());
        }
        if self.pins.len() >= Self::MAX_PINS && !self.pins.contains_key(&path) {
            return Err("Закреплено 1024 узла. Освободите один из них".into());
        }
        if !Self::valid_pin(&path, at) {
            return Err("Недопустимая позиция узла".into());
        }
        self.pins.insert(path, at);
        Ok(())
    }
    pub fn relocate(&mut self, old: &str, new: &str) -> bool {
        let mut changed = false;
        if let Some(path) = self
            .local
            .as_deref()
            .and_then(|p| crate::relocated(p, old, new))
        {
            self.local = Some(path);
            changed = true;
        }
        let moved = self
            .pins
            .keys()
            .filter_map(|path| crate::relocated(path, old, new).map(|p| (path.clone(), p)))
            .collect::<Vec<_>>();
        for (src, dest) in moved {
            if let Some(at) = self.pins.remove(&src) {
                if Self::valid_pin(&dest, at) {
                    self.pins.insert(dest, at);
                }
                changed = true;
            }
        }
        changed
    }
}
pub struct Vertex {
    pub pinned: bool,
    pub id: usize,
    pub x: f32,
    pub y: f32,
    pub degree: usize,
    /// Distinct source vertices in this filtered layout, not reference occurrences.
    pub incoming: usize,
    /// Shortest allowed route from the local anchor, respecting link direction.
    pub hops: Option<usize>,
}
#[derive(Default)]
pub struct Layout {
    pub nodes: Vec<Vertex>,
    pub edges: Vec<(usize, usize, usize)>,
    pub extent: f32,
    pub frames: Vec<Vec<(f32, f32)>>,
    /// Visible vertex counts by hop distance. Empty for a global graph.
    pub levels: Vec<usize>,
}
impl Index {
    pub fn layout(&self, options: &Options, cancel: impl Fn() -> bool) -> Layout {
        self.layout_filtered(options, &crate::Exclusions::default(), cancel)
    }
    pub fn layout_filtered(
        &self,
        options: &Options,
        excluded: &crate::Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Layout {
        let query = options.query.to_lowercase();
        let filter = query.strip_prefix("path:").unwrap_or(&query);
        self.layout_matching(
            options,
            excluded,
            true,
            |_, node| filter.is_empty() || node.path.to_lowercase().contains(filter),
            cancel,
        )
    }
    // A caller may also supply an unfiltered index. A tag or missing
    // target exists only by virtue of at least one included source. Query
    // predicates are separate: a user can still search for a tag by itself.
    fn excluded_nodes(
        &self,
        rules: &crate::Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Option<Vec<bool>> {
        if rules.is_empty() {
            return Some(Vec::new());
        }
        let mut hidden = Vec::with_capacity(self.nodes.len());
        let mut has_hidden_sources = false;
        for (i, node) in self.nodes.iter().enumerate() {
            if i % 4096 == 0 && cancel() {
                return None;
            }
            let omit = node.kind != Kind::Tag && rules.matches(&node.path);
            has_hidden_sources |= omit && matches!(node.kind, Kind::Note | Kind::Canvas);
            hidden.push(omit);
        }
        if has_hidden_sources
            && !self
                .scoped_to
                .as_ref()
                .is_some_and(|scope| scope.same_rules(rules))
        {
            let mut referenced = vec![false; self.nodes.len()];
            for (i, edge) in self.links.iter().enumerate() {
                if i % 4096 == 0 && cancel() {
                    return None;
                }
                if !hidden[edge.from] {
                    referenced[edge.to] = true;
                }
            }
            for (i, node) in self.nodes.iter().enumerate() {
                hidden[i] |= !referenced[i] && matches!(node.kind, Kind::Tag | Kind::Missing);
            }
        }
        Some(hidden)
    }

    fn layout_matching(
        &self,
        options: &Options,
        excluded: &crate::Exclusions,
        record_forces: bool,
        matches: impl Fn(usize, &Node) -> bool,
        cancel: impl Fn() -> bool,
    ) -> Layout {
        let Some(hidden) = self.excluded_nodes(excluded, &cancel) else {
            return Layout::default();
        };
        let root = options
            .local
            .as_ref()
            .and_then(|p| self.ids.get(p))
            .copied()
            .filter(|&i| hidden.get(i) != Some(&true));
        let mut visible = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                if hidden.get(i) == Some(&true) {
                    return false;
                }
                if root == Some(i) {
                    return true;
                }
                let allowed = match n.kind {
                    Kind::Tag => options.tags,
                    Kind::Attachment => options.attachments,
                    Kind::Missing => !options.existing_only,
                    _ => true,
                };
                allowed && matches(i, n)
            })
            .collect::<Vec<_>>();
        let local = options.local.is_some();
        let mut adj = if local {
            vec![Vec::new(); self.nodes.len()]
        } else {
            Vec::new()
        };
        let mut counts = BTreeMap::new();
        for (i, r) in self.links.iter().enumerate() {
            if i % 4096 == 0 && cancel() {
                return Layout::default();
            }
            if visible[r.from] && visible[r.to] && r.from != r.to {
                let entry = counts.entry((r.from, r.to)).or_insert(0);
                if local && *entry == 0 {
                    if options.outgoing {
                        adj[r.from].push(r.to);
                    }
                    if options.incoming {
                        adj[r.to].push(r.from);
                    }
                }
                *entry += 1;
            }
        }
        let mut depth = Vec::new();
        if local {
            visible.fill(false);
            depth.resize(visible.len(), usize::MAX);
            if let Some(start) = root {
                let mut queue = VecDeque::from([start]);
                visible[start] = true;
                depth[start] = 0;
                while let Some(id) = queue.pop_front() {
                    if cancel() {
                        return Layout::default();
                    }
                    if depth[id] >= options.depth {
                        continue;
                    }
                    for &other in &adj[id] {
                        if !visible[other] {
                            visible[other] = true;
                            depth[other] = depth[id] + 1;
                            queue.push_back(other);
                        }
                    }
                }
            }
            // Orient each link relative to the nearest layer of the local graph.
            counts.retain(|&(a, b), _| {
                visible[a]
                    && visible[b]
                    && match depth[a].cmp(&depth[b]) {
                        std::cmp::Ordering::Less => options.outgoing,
                        std::cmp::Ordering::Greater => options.incoming,
                        std::cmp::Ordering::Equal => options.neighbor_links,
                    }
            });
        }
        drop(adj);
        let mut degree = vec![0usize; visible.len()];
        let mut incoming = vec![0usize; visible.len()];
        for &(a, b) in counts.keys() {
            incoming[b] += 1;
            degree[a] += 1;
            degree[b] += 1;
        }
        let mut ids = (0..visible.len())
            .filter(|&i| visible[i] && (options.orphans || degree[i] > 0 || root == Some(i)))
            .collect::<Vec<_>>();
        ids.sort_by_key(|&i| (root != Some(i), std::cmp::Reverse(degree[i])));
        // Preserve empty trailing levels so a depth of N always exposes
        // buckets 0..=N, even when the anchor is filtered out.
        let mut levels = if local {
            vec![0usize; options.depth.min(Options::MAX_DEPTH) + 1]
        } else {
            Vec::new()
        };
        let mut map = vec![usize::MAX; visible.len()];
        let mut nodes = ids
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                map[id] = i;
                let a = i as f32 * 2.399963;
                let r = (i as f32).sqrt() * 110.;
                let fixed = options
                    .pins
                    .get(&self.nodes[id].path)
                    .copied()
                    .filter(|&p| root != Some(id) && Options::valid_pin(&self.nodes[id].path, p));
                let [x, y] = fixed.unwrap_or([r * a.cos(), r * a.sin()]);
                let hops = depth.get(id).copied();
                if let Some(level) = hops {
                    if levels.len() <= level {
                        levels.resize(level + 1, 0usize);
                    }
                    levels[level] += 1;
                }
                Vertex {
                    id,
                    hops,
                    pinned: fixed.is_some(),
                    x,
                    y,
                    degree: degree[id],
                    incoming: incoming[id],
                }
            })
            .collect::<Vec<_>>();
        let edges = counts
            .into_iter()
            .filter_map(|((a, b), c)| {
                (map[a] != usize::MAX && map[b] != usize::MAX).then_some((map[a], map[b], c))
            })
            .collect::<Vec<_>>();
        let n = nodes.len();
        let mut forces = vec![(0f32, 0f32); n];
        let iterations = if n > 5000 { 16 } else { 80 };
        let mut frames = vec![];
        for step in 0..iterations {
            if record_forces && n <= 5000 && n > 0 {
                frames.push(nodes.iter().map(|p| (p.x, p.y)).collect());
            }
            if cancel() {
                return Layout::default();
            }
            forces.fill((0., 0.));
            // Approximate repulsion with a changing sample for large vaults.
            for (i, p) in nodes.iter().enumerate() {
                let samples = n.min(48);
                for k in 0..samples {
                    let j = if n <= samples {
                        k
                    } else {
                        (i + 1 + k * 7919 + step * 317) % n
                    };
                    if j == i {
                        continue;
                    }
                    let dx = p.x - nodes[j].x;
                    let dy = p.y - nodes[j].y;
                    let factor = options.repel * 240. / (dx * dx + dy * dy + 10.);
                    forces[i].0 += dx * factor;
                    forces[i].1 += dy * factor;
                }
            }
            for &(a, b, _) in &edges {
                let dx = nodes[b].x - nodes[a].x;
                let dy = nodes[b].y - nodes[a].y;
                let f = (1. - options.distance / dx.hypot(dy).max(0.1)) * 0.13 * options.strength;
                forces[a].0 += f * dx;
                forces[a].1 += f * dy;
                forces[b].0 -= f * dx;
                forces[b].1 -= f * dy;
            }
            let cool = 1. - step as f32 / iterations as f32;
            for (p, &(x, y)) in nodes.iter_mut().zip(&forces) {
                if p.pinned || root == Some(p.id) {
                    continue;
                }
                let f = 0.032 * options.center;
                p.x += (x - f * p.x).clamp(-40., 40.) * cool;
                p.y += (y - f * p.y).clamp(-40., 40.) * cool;
            }
        }
        let extent = nodes
            .iter()
            .fold(60f32, |e, p| e.max(p.x.abs()).max(p.y.abs()));
        Layout {
            nodes,
            edges,
            extent,
            levels,
            frames,
        }
    }
}

#[test]
fn yaml_comments_are_not_tags() {
    let source = "---\ntags: [город/тест, 'проект'] #комментарий\ncustom: \"#лишнее\"\n---\n#текст";
    assert_eq!(
        tags(source),
        BTreeSet::from(["#город/тест".into(), "#проект".into(), "#текст".into()])
    );
}

pub(super) fn inline_label(source: &str, target: &str) -> String {
    if source.starts_with("[[") {
        crate::references::wiki_label(target, false)
    } else if let Some(label) = caption_range(source) {
        let mut value = String::new();
        let mut at = label.start;
        for (inner, address) in linked_images(source) {
            value.push_str(&source[at..inner.start - 1]);
            at = inner.end;
            let image = &source[inner];
            let alt = caption_range(image).map(|r| &image[r]).unwrap_or("");
            let path = address.map_or(image, |(_, path)| path);
            let alt = crate::pictures::sized_caption(alt).unwrap_or(alt);
            value.push_str(if alt.is_empty() { path } else { alt });
        }
        value.push_str(&source[at..label.end]);
        value
    } else {
        String::new()
    }
}
