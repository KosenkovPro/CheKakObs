//! Read-only wikilink completion. The editor owns replacement and undo.
use super::*;
use index::{Scan, Stamp};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct Query {
    at: usize,
    pub range: Range<usize>,
    input: String,
    names_only: bool,
    label: Option<String>,
}
impl Query {
    pub fn first_pass(&self) -> Option<Self> {
        (!self.input.is_empty() && !self.input.contains('#') && !self.input.starts_with("^^")).then(
            || Self {
                names_only: true,
                ..self.clone()
            },
        )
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
            names_only: false,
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
    alias: Option<String>,
    fragment: Option<String>,
    anchor: Option<block_links::Anchor>,
    rev: Option<String>,
}
impl Choice {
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
        if !Query::parse(draft, q.at)
            .is_some_and(|now| now.range == q.range && now.input == q.input && now.label == q.label)
            || !self.valid(v, &source.path, draft)
            || v.changed(&source.path, &source.rev)
        {
            return Err("Файл изменился · обновите подсказки".into());
        }
        let mut rendered = self.render(v, &source.path, format)?;
        if rendered.contains('|') && draft.contains('|') {
            let rows = markdown_rows(draft);
            if let Some(row) = rows.iter().find(|r| r.source.contains(&q.range.start)) {
                if !row.contains_span(&q.range) {
                    return Err("Ссылка должна находиться в одной ячейке".into());
                }
                rendered = table_edit::escape_pipes(&rendered);
            }
        }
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

    pub fn render(&self, v: &Vault, from: &str, format: LinkFormat) -> Result<String> {
        let caption = self.link.split_once('|').map(|(_, s)| s);
        let Some(fragment) = &self.fragment else {
            return v.new_link(from, &self.path, "", caption, format);
        };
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
        format!("[[{}]]", self.link)
    }
    pub fn valid(&self, v: &Vault, from: &str, draft: &str) -> bool {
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
        .take(100)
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
#[derive(Clone, Default)]
pub struct Cache(Arc<Mutex<State>>);
#[derive(Default)]
pub struct Suggestions {
    pub choices: Vec<Choice>,
    pub more: bool,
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

pub(crate) fn fragments(text: &str, blocks: bool, needle: &str) -> Vec<(String, String)> {
    let mut list = Vec::new();
    if blocks {
        let targets = references::block_targets(text, None);
        if targets.is_empty() {
            return list;
        }
        let (projected, _) = crate::delimiters::project(text);
        let visible = references::mask_code(&projected);
        let lines: Vec<_> = visible.lines().collect();
        for target in targets {
            let id = target.id;
            let mut label = String::new();
            for line in &lines[target.rows.clone()] {
                let content = line.trim().strip_suffix(id).unwrap_or(line).trim();
                if content.is_empty() {
                    continue;
                }
                if !label.is_empty() {
                    label.push(' ');
                }
                label.extend(content.chars().take(140));
                if label.len() >= 140 {
                    break;
                }
            }
            let mut label: String = label.chars().take(140).collect();
            if !label.is_empty() {
                label.push(' ');
            }
            label.push_str(id);
            if label.to_lowercase().contains(needle) {
                list.push((format!("#{id}"), label));
            }
        }
    } else {
        let headings = outline(text);
        let mut counts = HashMap::new();
        for h in &headings {
            *counts.entry(h.title.to_lowercase()).or_insert(0usize) += 1
        }
        let mut ancestors = Vec::new();
        for h in &headings {
            ancestors.truncate(h.depth);
            ancestors.push(h.title.as_str());
            let full = ancestors.join("#");
            if !full.to_lowercase().contains(needle)
                && !link_format::encode_trail(ancestors.iter().copied(), false)
                    .to_lowercase()
                    .contains(needle)
            {
                continue;
            }
            let qualified = counts[&h.title.to_lowercase()] > 1 || needle.contains('#');
            let parts = if qualified {
                &ancestors[..]
            } else {
                &ancestors[h.depth..]
            };
            if parts[0].starts_with('^')
                || parts
                    .iter()
                    .any(|part| part.is_empty() || part.contains(['|', '[', ']', '\n', '\r']))
            {
                continue;
            }
            let address = link_format::encode_trail(parts.iter().copied(), false);
            if qualified
                && references::heading_range(&headings, &address)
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
            ))
        }
    }
    list
}
enum Mode<'a> {
    File,
    Fragment(Option<&'a str>, bool),
}
impl Cache {
    pub fn complete(
        &self,
        v: &Vault,
        from: &str,
        draft: &str,
        q: &Query,
        excluded: &Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Suggestions {
        let mut out = Suggestions::default();
        let input = q.input.trim();
        let (mode, key) = if let Some(key) = input.strip_prefix("##") {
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
        };
        let needle = key.trim().to_lowercase();
        let mut state = self.0.lock().unwrap();
        if state.root != v.root {
            *state = State {
                root: v.root.clone(),
                items: Default::default(),
            }
        }
        let mut scan = Scan::default();
        let mut counts = HashMap::new();
        let mut ranked = Vec::new();
        let order = |(a, x): &(u8, Choice), (b, y): &(u8, Choice)| {
            (x.excluded, a, &x.path).cmp(&(y.excluded, b, &y.path))
        };
        let mut push = |path: &str,
                        label: String,
                        rank: u8,
                        alias: Option<String>,
                        item: Option<(String, Option<block_links::Anchor>)>,
                        rev: Option<String>| {
            let (fragment, anchor) = item.map_or((None, None), |(f, a)| (Some(f), a));
            let excluded = excluded.matches(path);
            ranked.push((
                rank,
                Choice {
                    path: path.into(),
                    label,
                    link: String::new(),
                    excluded,
                    alias,
                    fragment,
                    anchor,
                    rev,
                },
            ));
            if ranked.len() >= 512 {
                ranked.sort_by(order);
                ranked.truncate(101)
            }
        };
        for path in v.paths.iter().chain(&v.canvases).chain(&v.assets) {
            if cancel() {
                return out;
            }
            let base = path.rsplit('/').next().unwrap();
            *counts.entry(base).or_insert(0usize) += 1;
            if !safe(path) {
                continue;
            }
            let note = v.paths.contains(path);
            let name = if note { &base[..base.len() - 3] } else { base };
            match mode {
                Mode::File => {
                    let lower = name.to_lowercase();
                    let found = path.to_lowercase().contains(&needle);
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
                    if !note || needle.is_empty() || q.names_only {
                        continue;
                    }
                    let mut add_alias = |names: &[String], rev: Option<&String>| {
                        for alias in names {
                            let a = alias.to_lowercase();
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
                    if let Some(stamp) = stamp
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
                                s.eq_ignore_ascii_case(target)
                                    || s.to_lowercase() == target.to_lowercase()
                            })
                            && !(target.starts_with('.')
                                && v.resolve(from, target).as_ref() == Some(path))
                        {
                            continue;
                        }
                    }
                    let n;
                    let (text, rev) = if path == from {
                        (draft, None)
                    } else {
                        let Ok(note) = v.read(path) else { continue };
                        n = note;
                        (n.text.as_str(), Some(n.rev))
                    };
                    for (fragment, label) in fragments(text, blocks, &needle) {
                        push(path, label, 1, None, Some((fragment, None)), rev.clone())
                    }
                    if blocks {
                        for (anchor, label) in block_links::candidates(
                            text,
                            &needle,
                            (path == from).then_some(&q.range),
                        ) {
                            push(
                                path,
                                label,
                                2,
                                None,
                                Some((anchor.fragment().to_owned(), Some(anchor))),
                                rev.clone(),
                            )
                        }
                    }
                }
            }
        }
        ranked.sort_by(order);
        out.more = ranked.len() > 100;
        for (_, mut choice) in ranked.into_iter().take(100) {
            if cancel() {
                return Suggestions::default();
            }
            let base = choice.path.rsplit('/').next().unwrap();
            let local = choice.path == from && choice.fragment.is_some();
            let mut link = if local {
                String::new()
            } else {
                address(v, from, &choice.path, counts[base] > 1)
            };
            if let Some(fragment) = &choice.fragment {
                link.push_str(fragment)
            }
            if let Some(alias) = q.label.as_ref().or(choice.alias.as_ref()) {
                link.push('|');
                link.push_str(alias)
            }
            choice.link = link;
            out.choices.push(choice)
        }
        out
    }
}
