//! Reference-style Markdown links have two different source positions.
//! Navigation belongs to each use. A rewrite belongs to the definition once.
use crate::{delimiters, graph, properties, references};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use std::ops::Range;

pub(crate) type Link<'a> = (Range<usize>, usize, &'a str);
// pulldown-cmark excludes the empty key from the event range.
// Keep both the edit and the protected-markup check on the same span.
pub(crate) fn reference_span(src: &str, kind: LinkType, mut span: Range<usize>) -> Range<usize> {
    if kind == LinkType::Collapsed
        && src[span.end..].starts_with("[]")
        && !src[span.clone()].ends_with("][]")
    {
        span.end += 2;
    }
    span
}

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
            let span = reference_span(src, kind, base + r.start + usize::from(image)..base + r.end);
            let Some(label) = src.get(span.clone()) else {
                continue;
            };
            if !label.starts_with('[')
                || label.starts_with("[[")
                || projected.get(span.clone()) != Some(label)
            {
                continue;
            }
            if label.contains('\n') {
                // A reference can wrap in the visible caption. Its key and
                // the literal address live outside the caption.
                if image
                    || label.contains("![")
                    || label.contains("[[")
                    || caption(label).is_none_or(|r| {
                        !label[r.clone()].contains('\n') || label[r.end..].contains(['\r', '\n'])
                    })
                {
                    continue;
                }
            }
            result.uses.push((span, *pos, *raw));
        }
        result
    }

    /// Reuse the definition's spelling when an implicit multi-line caption
    /// becomes editable. Repeating the caption would also repeat its breaks.
    pub(crate) fn explicit_key(&self, src: &'a str, address: usize) -> Option<&'a str> {
        let i = self.definitions.partition_point(|r| r.end <= address);
        let definition = self.definitions.get(i)?.clone();
        if !definition.contains(&address) {
            return None;
        }
        let (key, _) = src.get(definition)?.split_once("]:")?;
        if !key.starts_with('[') || key.contains(['\r', '\n']) || key.ends_with('\\') {
            return None;
        }
        src.get(self.definitions[i].start..self.definitions[i].start + key.len() + 1)
    }

    pub fn overlaps(&self, r: &Range<usize>) -> bool {
        let i = self.definitions.partition_point(|def| def.end <= r.start);
        self.definitions.get(i).is_some_and(|def| def.start < r.end)
    }

    pub fn merge(&self, src: &'a str, visible: &str, rewrite: bool) -> Vec<Link<'a>> {
        let mut links: Vec<_> = graph::visible_links(src, visible)
            .filter(|(r, ..)| !self.overlaps(r))
            .collect();
        // For a reference containing literal pictures, navigation belongs
        // to the entire use. Keep the inner destinations in the rewrite
        // stream, and expand them again for graph occurrences below.
        let mut covered: Vec<&Range<usize>> = Vec::new();
        if src.contains("![") {
            for (span, _, _) in &self.uses {
                let raw = &src[span.clone()];
                if covered.last().is_none_or(|last| last.end <= span.start)
                    && raw.contains("![")
                    && !graph::linked_images(raw).is_empty()
                {
                    covered.push(span);
                }
            }
            links.retain(|(r, ..)| {
                let i = covered.partition_point(|outer| outer.end <= r.start);
                !covered
                    .get(i)
                    .is_some_and(|outer| outer.start <= r.start && r.end <= outer.end)
            });
        }
        if rewrite {
            // Rebuild the literal destinations from the validated caption.
            // A standalone scan can mistake a nested caption for a link.
            for span in covered {
                for (inner, address) in graph::linked_images(&src[span.clone()]) {
                    if let Some((at, image)) = address {
                        links.push((
                            span.start + inner.start..span.start + inner.end,
                            span.start + at,
                            image,
                        ));
                    }
                }
            }
            links.extend(self.addresses.iter().cloned());
        } else {
            let inline = links.len();
            for entry in &self.uses {
                let enclosing = covered.partition_point(|outer| outer.end <= entry.0.start);
                if covered
                    .get(enclosing)
                    .is_some_and(|outer| outer.start < entry.0.start && entry.0.end <= outer.end)
                {
                    continue;
                }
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
        if rewrite {
            addresses(src, links, &[], false)
        } else {
            links
        }
    }
}

// Navigation sees one clickable object. Indexing and byte replacements need
// disjoint ranges in source order, images first and outer destination last.
fn addresses<'a>(
    src: &'a str,
    links: Vec<Link<'a>>,
    uses: &[Link<'a>],
    full_markup: bool,
) -> Vec<Link<'a>> {
    if !src.contains("![") {
        return links;
    }
    let mut result = Vec::with_capacity(links.len());
    for (mut span, pos, target) in links {
        let raw = &src[span.clone()];
        if raw.contains("![")
            && let Some(label) = graph::caption_range(raw)
            && (span.start + label.end < pos || !span.contains(&pos))
        {
            let images = graph::linked_images(raw);
            if !images.is_empty() {
                for (inner, literal) in images {
                    let range = span.start + inner.start..span.start + inner.end;
                    if let Some((at, image)) = literal {
                        result.push((range, span.start + at, image));
                    } else {
                        // Only the occurrence stream includes reference uses.
                        // A write visits the single definition address instead.
                        let i = uses.partition_point(|(r, ..)| r.start < range.start);
                        if let Some(found) = uses.get(i).filter(|(r, ..)| *r == range) {
                            result.push(found.clone());
                        }
                    }
                }
                if !full_markup {
                    span.start += label.end;
                }
            }
        }
        result.push((span, pos, target));
    }
    result
}

pub(crate) fn occurrences(text: &str) -> std::vec::IntoIter<Link<'_>> {
    let defined = Defined::parse(text);
    addresses(
        text,
        defined.merge(text, &references::mask_code(text), false),
        &defined.uses,
        false,
    )
    .into_iter()
}

// Unlike byte replacements, selections can overlap. Keep the entire
// enclosing link and its nested images independently selectable.
pub(crate) fn outgoing_markup(text: &str) -> Vec<Link<'_>> {
    let defined = Defined::parse(text);
    let links = defined.merge(text, &references::mask_code(text), false);
    let mut result = addresses(text, links, &defined.uses, true);
    result.sort_by_key(|(span, ..)| span.start);
    result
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
