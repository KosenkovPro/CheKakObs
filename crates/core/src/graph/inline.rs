//! Preserve the original byte offsets for both navigation and rename plans.
use crate::{defined_links::Link, references};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use std::ops::Range;

/// The first "](" may itself be escaped or inside a code span in the caption.
pub(crate) fn caption(raw: &str) -> Option<Range<usize>> {
    if !raw.starts_with('[') || !raw.ends_with(')') {
        return None;
    }
    let visible = references::mask_code(raw);
    let mut depth = 0usize;
    let mut escaped = false;
    for (i, b) in visible.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'[' => depth += 1,
            b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return visible[i + 1..].starts_with('(').then_some(1..i);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn label_range(raw: &str) -> Option<Range<usize>> {
    caption(raw).or_else(|| crate::defined_links::caption(raw))
}

// An image use never supplies a rewrite address for an external definition.
// Its range excludes the leading '!'. Only literal destinations carry bytes.
type Image<'a> = (Range<usize>, Option<(usize, &'a str)>);
pub(crate) fn images(raw: &str) -> Vec<Image<'_>> {
    if !raw.starts_with('[')
        || raw.starts_with("[[")
        || !raw.contains("![")
        || raw.contains(['\r', '\n'])
    {
        return Vec::new();
    }
    let Some(label) = label_range(raw) else {
        return Vec::new();
    };
    // A reference use has already been resolved against the whole note.
    // Parse just its caption with a temporary suffix of our own. All ranges
    // consumed below end before that suffix and refer to original bytes.
    let projected;
    let input = if raw.ends_with(']') {
        projected = format!("{}(.)", &raw[..=label.end]);
        projected.as_str()
    } else {
        raw
    };
    let mut result = Vec::new();
    let mut outer = false;
    // Recover reference-image spans without inventing a destination. The
    // document's definition table is the only authority for their targets.
    let candidate = |broken: pulldown_cmark::BrokenLink<'_>| {
        input
            .get(broken.span)
            .is_some_and(|s| s.starts_with("!["))
            .then(|| ("".into(), "".into()))
    };
    for (event, span) in
        Parser::new_with_broken_link_callback(input, Options::ENABLE_MATH, Some(candidate))
            .into_offset_iter()
    {
        match event {
            Event::Start(Tag::Link {
                link_type: LinkType::Inline,
                ..
            }) if span == (0..input.len()) => outer = true,
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                ..
            }) if outer => {
                if span.start < label.start
                    || span.end > label.end
                    || !raw[span.clone()].starts_with("![")
                    || result
                        .last()
                        .is_some_and(|(r, ..): &Image<'_>| r.end > span.start)
                {
                    return Vec::new();
                }
                let inner = span.start + 1..span.end;
                let image = &raw[inner.clone()];
                if link_type != LinkType::Inline {
                    if crate::defined_links::caption(image).is_none() {
                        return Vec::new();
                    }
                    result.push((inner, None));
                    continue;
                }
                if dest_url.is_empty() {
                    return Vec::new();
                }
                let Some(alt) = caption(image) else {
                    return Vec::new();
                };
                let tail = &image[alt.end + 2..];
                let angle = tail.starts_with('<');
                let at = inner.start + alt.end + 2 + usize::from(angle);
                let end = at + dest_url.len();
                if end >= inner.end
                    || raw.get(at..end) != Some(dest_url.as_ref())
                    || (angle && raw.as_bytes()[end] != b'>')
                    || (!angle && !matches!(raw.as_bytes()[end], b')' | b' ' | b'\t'))
                {
                    return Vec::new();
                }
                result.push((inner, Some((at, &raw[at..end]))));
            }
            Event::Start(Tag::Image { .. }) => return Vec::new(),
            _ => {}
        }
    }
    result
}

pub(crate) fn image(raw: &str) -> Option<Link<'_>> {
    if !raw.starts_with("[![") {
        return None;
    }
    let mut images = images(raw);
    let (inner, address) = images.pop()?;
    let (at, path) = address?;
    (images.is_empty() && inner.start == 2 && inner.end == label_range(raw)?.end)
        .then_some((inner, at, path))
}

// Only pay for the second Markdown pass when a line may exceed the
// simple recognizer's grammar. Keep wiki links and vault-specific paths
// containing spaces on the original path.
fn complex(line: &str) -> bool {
    line.contains("](")
        && (line.contains("\\]")
            || line.matches('[').nth(1).is_some()
            || line.matches('(').nth(2).is_some())
}

pub(super) fn supplement<'a>(
    text: &'a str,
    visible: &str,
    comments: &[Range<usize>],
    simple: Vec<Link<'a>>,
) -> Vec<Link<'a>> {
    if !visible.contains("](")
        || !visible.lines().any(|line| {
            complex(line)
                || (line.contains('[') && !line.contains("]("))
                || line
                    .split_once("](")
                    .is_some_and(|(before, _)| !before.contains('['))
        })
    {
        return simple;
    }
    let mut extra = Vec::new();
    let mut until = 0;
    for (event, mut outer) in Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH,
    )
    .into_offset_iter()
    {
        if outer.start < until {
            continue;
        }
        let (target, image) = match event {
            Event::Start(Tag::Link {
                link_type: LinkType::Inline,
                dest_url,
                ..
            }) => (dest_url, false),
            Event::Start(Tag::Image {
                link_type: LinkType::Inline,
                dest_url,
                ..
            }) => (dest_url, true),
            _ => continue,
        };
        // An image's exclamation mark is outside the stored link range.
        outer.start += usize::from(image);
        let raw = &text[outer.clone()];
        let continued = raw.contains('\n');
        if (continued && image)
            || target.is_empty()
            || raw.starts_with("[[")
            || (raw.contains("![") && (image || images(raw).is_empty()))
            || visible.as_bytes().get(outer.start) != Some(&b'[')
        {
            continue;
        }
        let j = simple.partition_point(|(r, ..)| r.end <= outer.start);
        if let Some((r, ..)) = simple.get(j)
            && r.start <= outer.start
            && r.end >= outer.end
        {
            // In particular, do not split a wiki alias into another link.
            continue;
        }
        let k = comments.partition_point(|r| r.end <= outer.start);
        if comments.get(k).is_some_and(|r| r.start < outer.end) {
            continue;
        }
        let Some(label) = caption(raw) else { continue };
        if continued
            && (!raw[label.clone()].contains('\n')
                || raw[label.end..].contains(['\r', '\n'])
                || simple.get(j).is_some_and(|(r, ..)| r.start < outer.end))
        {
            continue;
        }
        // Reserve the complete parsed span even when decoding changed its
        // destination. An internal regex hit cannot safely stand in for it.
        until = outer.end;
        let tail = raw[label.end + 2..].trim_start_matches([' ', '\t']);
        let angle = tail.starts_with('<');
        let at = outer.end - tail.len() + usize::from(angle);
        let end = at + target.len();
        // Never derive an edit position by searching for the target in the
        // entire link. The caption and title may contain identical text.
        if end >= outer.end
            || text.get(at..end) != Some(target.as_ref())
            || visible.get(at..end) != Some(target.as_ref())
            || (angle && text.as_bytes()[end] != b'>')
            || (!angle && !matches!(text.as_bytes()[end], b')' | b' ' | b'\t'))
        {
            extra.push((outer, None));
            continue;
        }
        extra.push((outer, Some((at, &text[at..end]))));
    }
    if extra.is_empty() {
        return simple;
    }
    // A partial regex match inside a parsed caption must not become a
    // second clickable destination or an independent rewrite.
    let mut result = Vec::with_capacity(simple.len() + extra.len());
    let mut simple = simple.into_iter().peekable();
    for entry in extra {
        while let Some(item) = simple.next_if(|(r, ..)| r.end <= entry.0.start) {
            result.push(item);
        }
        while simple.next_if(|(r, ..)| r.start < entry.0.end).is_some() {}
        if let (outer, Some((at, address))) = entry {
            result.push((outer, at, address));
        }
    }
    result.extend(simple);
    result
}
