use super::*;
use std::collections::{BTreeMap, HashMap, VecDeque};

pub(super) fn occurrences(text: &str) -> Vec<(usize, String)> {
    inline_links(text)
        .map(|(_, pos, target)| (pos, target.to_owned()))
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
    LINKS
        .captures_iter(visible)
        .filter_map(|c| {
            if text[..c.get(0)?.start()].ends_with('\\') {
                return None;
            }
            let m = c.iter().skip(1).flatten().next()?;
            let source = text.get(m.range())?;
            let range = c.get(0)?.range();
            (source == m.as_str()).then_some((range, m.start(), source))
        })
        .collect::<Vec<_>>()
        .into_iter()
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
pub struct Reference {
    pub from: usize,
    pub to: usize,
    pub offset: Option<usize>,
    pub raw: String,
    pub ambiguous: bool,
}
#[derive(Default)]
pub struct Index {
    pub nodes: Vec<Node>,
    pub links: Vec<Reference>,
    ids: HashMap<String, usize>,
    names: HashMap<String, Vec<usize>>,
}
fn tags(text: &str) -> BTreeSet<String> {
    let mut names = BTreeMap::new();
    for tag in crate::tags::occurrences(text) {
        names
            .entry(tag.name.to_lowercase())
            .or_insert_with(|| format!("#{}", tag.name));
    }
    names.into_values().collect()
}
impl Index {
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
        if !matches!(kind, Kind::Missing | Kind::Tag) {
            self.names
                .entry(path.rsplit('/').next().unwrap().into())
                .or_default()
                .push(id);
        }
        id
    }
    fn resolve(&self, from: usize, target: &str) -> Option<(usize, bool)> {
        if target.is_empty() {
            return Some((from, false));
        }
        let markdown = format!("{target}.md");
        for name in [markdown.as_str(), target] {
            let mut parts = self.nodes[from].path.split('/').collect::<Vec<_>>();
            parts.pop();
            for part in name.split('/') {
                match part {
                    ".." => {
                        parts.pop()?;
                    }
                    "." => {}
                    s => parts.push(s),
                }
            }
            let candidates = self.names.get(name);
            let ambiguous = candidates.is_some_and(|v| v.len() > 1);
            let id = self
                .ids
                .get(&parts.join("/"))
                .or_else(|| self.ids.get(name))
                .or_else(|| candidates.and_then(|v| v.first()));
            if let Some(&id) = id
                && !matches!(self.nodes[id].kind, Kind::Missing | Kind::Tag)
            {
                return Some((id, ambiguous));
            }
        }
        None
    }
    pub(super) fn links_to(&self, from: &str, raw: &str, target: &str, canvas: bool) -> bool {
        let Some(&id) = self.ids.get(from) else {
            return false;
        };
        self.destination(id, raw, canvas)
            .is_some_and(|(to, _)| self.nodes[to].path == target)
    }
    fn destination(&self, from: usize, raw: &str, canvas: bool) -> Option<(usize, bool)> {
        let name = raw.split(['|', '#']).next()?.trim();
        if name.contains(':') || name.starts_with("//") {
            return None;
        }
        if canvas && let Some(&id) = self.ids.get(name) {
            return Some((id, false));
        }
        self.resolve(from, name).or_else(|| {
            self.resolve(
                from,
                &percent_encoding::percent_decode_str(name).decode_utf8_lossy(),
            )
        })
    }
    fn connect(&mut self, from: usize, raw: String, offset: Option<usize>) {
        let name = raw.split(['|', '#']).next().unwrap().trim();
        if name.contains(':') || name.starts_with("//") {
            return;
        }
        let decoded = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
        let (to, ambiguous) = self
            .destination(from, &raw, offset.is_none())
            .unwrap_or_else(|| (self.add(&decoded, Kind::Missing), false));
        self.links.push(Reference {
            from,
            to,
            offset,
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
        let mut index = self.path_index();
        let mut tag_names = HashMap::new();
        self.populate_index(&mut index, &mut tag_names, cancel)?;
        Ok(index)
    }
    pub(super) fn path_index(&self) -> Index {
        let mut index = Index::default();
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
    fn populate_index(
        &self,
        index: &mut Index,
        tag_names: &mut HashMap<String, String>,
        cancel: impl Fn() -> bool + Sync,
    ) -> Result<()> {
        let paths = self.paths.iter().collect::<Vec<_>>();
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(6);
        for batch in paths.chunks(8192) {
            let read = |paths: &[&String]| -> Result<Vec<_>> {
                let mut entries = Vec::with_capacity(paths.len());
                for &path in paths {
                    if cancel() {
                        return Err("Построение отменено".into());
                    }
                    let raw = fs::read_to_string(self.checked(path)?).map_err(err)?;
                    let text = raw
                        .strip_prefix('\u{feff}')
                        .unwrap_or(&raw)
                        .replace("\r\n", "\n");
                    entries.push((occurrences(&text), tags(&text)));
                }
                Ok(entries)
            };
            let entries = if batch.len() < 128 || workers == 1 {
                read(batch)?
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
            for (path, (links, tags)) in batch.iter().zip(entries) {
                let from = index.ids[*path];
                for (offset, link) in links {
                    index.connect(from, link, Some(offset))
                }
                for tag in tags {
                    let name = tag_names
                        .entry(tag.to_lowercase())
                        .or_insert_with(|| tag.clone());
                    let to = index.add(name, Kind::Tag);
                    index.links.push(Reference {
                        from,
                        to,
                        raw: tag,
                        offset: None,
                        ambiguous: false,
                    });
                }
            }
        }
        for path in &self.canvases {
            let from = index.ids[path];
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(self.checked_entry(path)?).map_err(err)?)
                    .map_err(|e| format!("{path} · {e}"))?;
            for node in json["nodes"].as_array().into_iter().flatten() {
                if node["type"] == "file"
                    && let Some(file) = node["file"].as_str()
                {
                    index.connect(from, file.into(), None)
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub local: Option<String>,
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
impl Default for Options {
    fn default() -> Self {
        Self {
            local: None,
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
pub struct Vertex {
    pub id: usize,
    pub x: f32,
    pub y: f32,
    pub degree: usize,
}
#[derive(Default)]
pub struct Layout {
    pub nodes: Vec<Vertex>,
    pub edges: Vec<(usize, usize, usize)>,
    pub extent: f32,
    pub frames: Vec<Vec<(f32, f32)>>,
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
        let root = options
            .local
            .as_ref()
            .filter(|p| !excluded.matches(p))
            .and_then(|p| self.ids.get(p))
            .copied();
        let mut visible = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                if n.kind != Kind::Tag && excluded.matches(&n.path) {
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
                allowed && (filter.is_empty() || n.path.to_lowercase().contains(filter))
            })
            .collect::<Vec<_>>();
        let mut adj = vec![vec![]; self.nodes.len()];
        let mut counts = BTreeMap::new();
        for r in &self.links {
            if visible[r.from] && visible[r.to] && r.from != r.to {
                let entry = counts.entry((r.from, r.to)).or_insert(0);
                if *entry == 0 {
                    adj[r.from].push(r.to);
                    adj[r.to].push(r.from)
                }
                *entry += 1;
            }
        }
        if options.local.is_some() {
            visible.fill(false);
            if let Some(start) = root {
                let mut queue = VecDeque::from([(start, 0)]);
                visible[start] = true;
                while let Some((id, d)) = queue.pop_front() {
                    if d >= options.depth {
                        continue;
                    }
                    for &other in &adj[id] {
                        if !visible[other] {
                            visible[other] = true;
                            queue.push_back((other, d + 1))
                        }
                    }
                }
            }
        }
        let mut ids = (0..visible.len())
            .filter(|&i| visible[i] && (options.orphans || !adj[i].is_empty() || root == Some(i)))
            .collect::<Vec<_>>();
        ids.sort_by_key(|&i| (root != Some(i), std::cmp::Reverse(adj[i].len())));
        let mut map = vec![usize::MAX; visible.len()];
        let mut nodes = ids
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                map[id] = i;
                let a = i as f32 * 2.399963;
                let r = (i as f32).sqrt() * 110.;
                Vertex {
                    id,
                    x: r * a.cos(),
                    y: r * a.sin(),
                    degree: adj[id].len(),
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
            if n <= 5000 && n > 0 {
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
                if root == Some(p.id) {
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
        link_label(target)
    } else {
        source[1..]
            .split_once("](")
            .map_or_else(String::new, |(caption, _)| caption.to_owned())
    }
}
