//! Reference-style Markdown links have two different source positions.
//! Navigation belongs to each use. A rewrite belongs to the definition once.
use crate::{delimiters, graph, properties, references};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use std::ops::Range;

pub(crate) type Link<'a> = (Range<usize>, usize, &'a str);
#[derive(Default)]
pub(crate) struct Defined<'a> {
    pub definitions: Vec<Range<usize>>,
    pub addresses: Vec<Link<'a>>,
    pub uses: Vec<Link<'a>>,
}

fn destination<'a>(src: &'a str, span: &Range<usize>, expected: &str) -> Option<Link<'a>> {
    let source = src.get(span.clone())?;
    let (label, tail) = source.split_once("]:")?;
    if label.ends_with('\\') {
        return None;
    }
    let tail = tail.trim_start();
    let angle = tail.starts_with('<');
    let tail = tail.strip_prefix('<').unwrap_or(tail);
    let at = span.end - tail.len();
    let rest = tail.strip_prefix(expected)?;
    if expected.is_empty()
        || expected.contains(['\n', '\r'])
        || (angle && !rest.starts_with('>'))
        || (!angle && !rest.is_empty() && !rest.starts_with(char::is_whitespace))
    {
        return None;
    }
    let end = at + expected.len();
    Some((at..end, at, &src[at..end]))
}

impl<'a> Defined<'a> {
    pub fn parse(src: &'a str) -> Self {
        let mut result = Self::default();
        if !src.contains("]:") {
            return result;
        }
        let (projected, _) = delimiters::project(src);
        let body = properties::body(&projected);
        let base = src.len() - body.len();
        let mut parser = Parser::new_ext(
            body,
            Options::ENABLE_TABLES
                | Options::ENABLE_MATH
                | Options::ENABLE_FOOTNOTES
                | Options::ENABLE_TASKLISTS,
        )
        .into_offset_iter();
        for (_, def) in parser.reference_definitions().iter() {
            let span = base + def.span.start..base + def.span.end;
            if src.get(span.clone()) != projected.get(span.clone()) {
                continue;
            }
            if let Some(address) = destination(src, &span, &def.dest) {
                result.addresses.push(address);
            }
            result.definitions.push(span);
        }
        if result.definitions.is_empty() {
            return result;
        }
        result.definitions.sort_by_key(|r| r.start);
        result.addresses.sort_by_key(|r| r.0.start);
        while let Some((event, r)) = parser.next() {
            let (id, kind, image) = match event {
                Event::Start(Tag::Link { id, link_type, .. }) => (id, link_type, false),
                Event::Start(Tag::Image { id, link_type, .. }) => (id, link_type, true),
                _ => continue,
            };
            if !matches!(
                kind,
                LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut
            ) {
                continue;
            }
            let Some(def) = parser.reference_definitions().get(&id) else {
                continue;
            };
            let start = base + def.span.start;
            let index = result.addresses.partition_point(|(r, ..)| r.start < start);
            let Some((address, pos, raw)) = result.addresses.get(index) else {
                continue;
            };
            if address.end > base + def.span.end {
                continue;
            }
            let span = base + r.start + usize::from(image)..base + r.end;
            let Some(label) = src.get(span.clone()) else {
                continue;
            };
            if !label.starts_with('[')
                || label.starts_with("[[")
                || label.contains('\n')
                || projected.get(span.clone()) != Some(label)
            {
                continue;
            }
            result.uses.push((span, *pos, *raw));
        }
        result
    }

    pub fn overlaps(&self, r: &Range<usize>) -> bool {
        let i = self.definitions.partition_point(|def| def.end <= r.start);
        self.definitions.get(i).is_some_and(|def| def.start < r.end)
    }

    pub fn merge(&self, src: &'a str, visible: &str, rewrite: bool) -> Vec<Link<'a>> {
        let mut links: Vec<_> = graph::visible_links(src, visible)
            .filter(|(r, ..)| !self.overlaps(r))
            .collect();
        if rewrite {
            links.extend(self.addresses.iter().cloned());
        } else {
            let inline = links.len();
            for entry in &self.uses {
                let i = links[..inline].partition_point(|(r, ..)| r.end <= entry.0.start);
                if links[..inline]
                    .get(i)
                    .is_none_or(|(r, ..)| r.start >= entry.0.end)
                {
                    links.push(entry.clone());
                }
            }
        }
        if !self.definitions.is_empty() || !self.uses.is_empty() {
            links.sort_by_key(|(r, ..)| r.start)
        }
        // A pipe that separates two cells cannot also serve as a wiki alias.
        // Never index or rewrite a link assembled across a column boundary.
        if src.contains('|')
            && src.contains('-')
            && links.iter().any(|(r, ..)| src[r.clone()].contains('|'))
        {
            let rows = crate::markdown_rows(src);
            links.retain(|(r, ..)| {
                let i = rows.partition_point(|row| row.source.end <= r.start);
                rows.get(i)
                    .is_none_or(|row| row.source.start >= r.end || row.contains_span(r))
            });
        }
        links
    }
}

pub(crate) fn occurrences(text: &str) -> std::vec::IntoIter<Link<'_>> {
    Defined::parse(text)
        .merge(text, &references::mask_code(text), false)
        .into_iter()
}

pub(crate) fn caption(raw: &str) -> Option<Range<usize>> {
    let inner = raw.strip_prefix('[')?.strip_suffix(']')?;
    let end = inner.rfind("][").unwrap_or(inner.len());
    Some(1..end + 1)
}

/// Supply existing media readers with a temporary inline spelling. Keep
/// source ranges and identity checks tied to the unmodified buffer.
impl Defined<'_> {
    pub fn embed(&self, at: usize, raw: &str) -> Option<String> {
        let source = raw.strip_prefix('!')?;
        let i = self.uses.partition_point(|(r, ..)| r.start < at + 1);
        let (r, _, target) = self.uses.get(i)?;
        if *r != (at + 1..at + raw.len()) {
            return None;
        }
        let label = &source[caption(source)?];
        if label.contains(['[', ']']) || target.contains(['<', '>']) {
            return None;
        }
        Some(format!("![{label}](<{target}>)"))
    }
}
pub fn definition_use_count(text: &str, address: &Range<usize>) -> Option<usize> {
    let defined = Defined::parse(text);
    defined.addresses.iter().find(|(r, ..)| r == address)?;
    Some(
        defined
            .uses
            .iter()
            .filter(|(_, pos, _)| *pos == address.start)
            .count(),
    )
}

pub fn reference_embeds(text: &str) -> std::collections::BTreeMap<usize, String> {
    let defined = Defined::parse(text);
    defined
        .uses
        .iter()
        .filter_map(|(r, ..)| {
            let at = r.start.checked_sub(1)?;
            let raw = text.get(at..r.end)?;
            Some((at, defined.embed(at, raw)?))
        })
        .collect()
}
