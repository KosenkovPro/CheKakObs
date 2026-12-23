//! Backlink contexts and explicit conversion of one plain-text occurrence.
use super::*;
use pulldown_cmark::{Event, Parser, Tag};
use regex::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Default, Debug)]
pub struct Report {
    pub linked: Vec<Source>,
    pub plain: Vec<Source>,
    pub skipped: usize,
}
#[derive(Debug)]
pub struct Source {
    pub path: String,
    pub count: usize,
    pub hits: Vec<Mention>,
}
#[derive(Debug, Clone)]
pub struct Mention {
    span: Range<usize>,
    revision: blake3::Hash,
    pub row: u32,
    pub before: String,
    pub text: String,
    pub after: String,
    edit: Option<Edit>,
}
#[derive(Debug, Clone)]
struct Edit {
    source: String,
    rev: String,
    target: String,
    target_rev: String,
    range: Range<usize>,
}
impl Mention {
    /// Resolve clicks against the exact normalized text used for the report.
    pub fn navigation(&self) -> crate::SearchHit {
        crate::SearchHit {
            span: self.span.clone(),
            revision: self.revision,
            row: self.row,
            canvas: None,
            before: self.before.clone(),
            matched: self.text.clone(),
            after: self.after.clone(),
        }
    }

    pub fn can_link(&self) -> bool {
        self.edit.is_some()
    }
}
#[derive(Default)]
pub struct Options {
    pub order: SearchOrder,
    pub filter: String,
    pub excluded: String,
    pub expanded: bool,
}
fn names(n: &Note) -> Result<Regex> {
    let filename = n.path.rsplit('/').next().unwrap();
    let mut names = vec![
        filename
            .rsplit_once('.')
            .map_or(filename, |(stem, _)| stem)
            .to_owned(),
    ];
    if let Ok(fields) = properties::fields(&n.text) {
        for field in fields
            .into_iter()
            .filter(|f| matches!(f.key.as_str(), "aliases" | "alias"))
        {
            names.extend(field.values.into_iter().map(|v| v.text.trim().to_owned()))
        }
    }
    names.retain(|name| !name.is_empty() && !name.contains(['\n', '\r']));
    names.sort_by_key(|s| std::cmp::Reverse(s.len()));
    if names.is_empty() || names.iter().map(String::len).sum::<usize>() > 65536 {
        return Err("Проверьте имя заметки и список псевдонимов".into());
    }
    RegexBuilder::new(
        &names
            .iter()
            .map(|s| regex::escape(s))
            .collect::<Vec<_>>()
            .join("|"),
    )
    .case_insensitive(true)
    .size_limit(4 << 20)
    .build()
    .map_err(err)
}
fn plain_ranges(text: &str, re: &Regex, mut blocked: Vec<Range<usize>>) -> Vec<Range<usize>> {
    static SPECIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?is)<!--.*?(?:-->|\z)|%%.*?(?:%%|\z)|(?:https?://|mailto:|www\.)[^\s<>]+|#[\w/-]+",
        )
        .unwrap()
    });
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w$").unwrap());
    let body = properties::body(text);
    if body.len() == text.len() && text.starts_with("---\n") {
        return Vec::new();
    }
    if !re.is_match(body) {
        return Vec::new();
    }
    let offset = text.len() - body.len();
    blocked.extend(
        SPECIAL
            .find_iter(body)
            .map(|m| offset + m.start()..offset + m.end()),
    );
    let mut spans = Vec::new();
    for (event, r) in Parser::new(body).into_offset_iter() {
        let r = offset + r.start..offset + r.end;
        match event {
            Event::Start(
                Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. } | Tag::HtmlBlock,
            ) => blocked.push(r),
            Event::Text(s) if text[r.clone()] == *s => spans.push(r),
            _ => {}
        }
    }
    blocked.sort_by_key(|r| r.start);
    let mut blocked = blocked.into_iter().peekable();
    let mut end = 0;
    let mut out = Vec::new();
    let word = |c: char| WORD.is_match(c.encode_utf8(&mut [0; 4]));
    for span in spans {
        for m in re.find_iter(&text[span.clone()]) {
            let r = span.start + m.start()..span.start + m.end();
            while let Some(b) = blocked.next_if(|b| b.start < r.end) {
                end = end.max(b.end)
            }
            if r.start < end {
                continue;
            }
            let left = text[..r.start].chars().next_back();
            let right = text[r.end..].chars().next();
            if left.is_some_and(|c| {
                matches!(c, '[' | '!' | '\\')
                    || word(c) && m.as_str().chars().next().is_some_and(word)
            }) || right.is_some_and(|c| {
                c == ']' || word(c) && m.as_str().chars().next_back().is_some_and(word)
            }) {
                continue;
            }
            out.push(r)
        }
    }
    out
}
fn source(
    n: &Note,
    target: &Note,
    ranges: Vec<Range<usize>>,
    plain: bool,
    expanded: bool,
    budget: &mut usize,
) -> Source {
    let revision = blake3::hash(n.text.as_bytes());
    let mut source = Source {
        path: n.path.clone(),
        count: ranges.len(),
        hits: Vec::new(),
    };
    let mut row = 0;
    let mut pos = 0;
    let body_start = n.text.len() - properties::body(&n.text).len();
    let mut tables = Vec::new();
    if plain && n.text.contains('|') {
        for (event, span) in Parser::new_ext(
            &n.text[body_start..],
            pulldown_cmark::Options::ENABLE_TABLES,
        )
        .into_offset_iter()
        {
            if matches!(event, Event::Start(Tag::Table(_))) {
                tables.push(body_start + span.start..body_start + span.end)
            }
        }
    }
    for range in ranges.into_iter().take(64.min(*budget)) {
        *budget -= 1;
        row += n.text[pos..range.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count() as u32;
        pos = range.start;
        let before = &n.text[if pos >= body_start { body_start } else { 0 }..pos];
        let after = &n.text[range.end..];
        let width = if expanded { 1024 } else { 72 };
        let delimiter = if expanded { "\n\n" } else { "\n" };
        let start = before.char_indices().rev().nth(width).map_or(0, |(i, _)| i);
        let before = before[start..].rsplit(delimiter).next().unwrap();
        let after = after.chars().take(width).collect::<String>();
        let text = &n.text[range.clone()];
        let safe = plain
            && !tables.iter().any(|span| span.contains(&pos))
            && text.len() <= 512
            && !text.contains(['|', '[', ']', '\n'])
            && !target.path.contains(['|', '[', ']', '#', '\n']);
        source.hits.push(Mention {
            span: range.clone(),
            revision,
            row,
            before: before.into(),
            text: text.chars().take(512).collect(),
            after: after.split(delimiter).next().unwrap().into(),
            edit: safe.then(|| Edit {
                source: n.path.clone(),
                rev: n.rev.clone(),
                target: target.path.clone(),
                target_rev: target.rev.clone(),
                range,
            }),
        });
    }
    source
}
impl Vault {
    pub fn mentions(
        &self,
        path: &str,
        options: &Options,
        cancel: impl Fn() -> bool,
    ) -> Result<Report> {
        let target = self.read(path)?;
        let re = names(&target)?;
        let excluded = Exclusions::parse(&options.excluded)?;
        let filter = search::file_filter(&options.filter)?;
        let mut report = Report::default();
        let index = self.path_index();
        let mut budget = 5000;
        for from in options.order.paths(self, &cancel) {
            if cancel() {
                return Err("Поиск упоминаний отменён".into());
            }
            if from == path {
                continue;
            }
            let Ok(n) = self.read(from) else {
                report.skipped += 1;
                continue;
            };
            if !filter(from, &n.text) {
                continue;
            }
            let mut linked = Vec::new();
            let mut blocked = Vec::new();
            for (r, _, raw) in graph::inline_links(&n.text) {
                if index.links_to(from, raw, path, false) {
                    linked.push(r.clone())
                }
                blocked.push(r)
            }
            if !linked.is_empty() {
                report.linked.push(source(
                    &n,
                    &target,
                    linked,
                    false,
                    options.expanded,
                    &mut budget,
                ))
            }
            if !excluded.matches(from) {
                let plain = plain_ranges(&n.text, &re, blocked);
                if !plain.is_empty() {
                    report.plain.push(source(
                        &n,
                        &target,
                        plain,
                        true,
                        options.expanded,
                        &mut budget,
                    ))
                }
            }
        }
        for from in &self.canvases {
            if cancel() {
                return Err("Поиск упоминаний отменён".into());
            }
            let Some(json) = self
                .checked_entry(from)
                .ok()
                .and_then(|p| fs::read(p).ok())
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            else {
                report.skipped += 1;
                continue;
            };
            if !filter(from, "") {
                continue;
            }
            let count = json["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|node| {
                    node["type"] == "file"
                        && node["file"]
                            .as_str()
                            .is_some_and(|raw| index.links_to(from, raw, path, true))
                })
                .count();
            if count != 0 {
                report.linked.push(Source {
                    path: from.clone(),
                    count,
                    hits: vec![],
                })
            }
        }
        if self.changed(path, &target.rev) {
            return Err("Целевая заметка изменилась".into());
        }
        Ok(report)
    }
    pub fn link_mention(&self, hit: &Mention) -> Result<Note> {
        self.link_mention_with(hit, LinkFormat::default())
    }
    pub fn link_mention_with(&self, hit: &Mention, format: LinkFormat) -> Result<Note> {
        let e = hit.edit.as_ref().ok_or("Недоступная замена")?;
        let mut n = self.read(&e.source)?;
        if n.rev != e.rev || self.changed(&e.target, &e.target_rev) {
            return Err("Конфликт · обновите упоминания".into());
        }
        let original = &n.text[e.range.clone()];
        let wiki = self.new_link(&e.source, &e.target, "", Some(original), format)?;
        n.text.replace_range(e.range.clone(), &wiki);
        if !graph::inline_links(&n.text).any(|(r, _, raw)| {
            r.start == e.range.start
                && r.len() == wiki.len()
                && self.resolve(&n.path, raw).as_deref() == Some(&e.target)
        }) {
            return Err("Не удалось проверить новую ссылку".into());
        }
        n.rev = self.save_checked(&n.path, &e.rev, |_| {
            if self.changed(&e.target, &e.target_rev) {
                return Err("Конфликт · цель изменена".into());
            }
            n.encoded(&n.text)
        })?;
        n.links = links(&n.text);
        Ok(n)
    }
}
