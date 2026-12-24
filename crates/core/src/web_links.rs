//! Click targets are separate from references used for renaming and indexing.
use crate::{defined_links::Defined, delimiters, properties, web};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::{ops::Range, sync::LazyLock};

type Link<'a> = (Range<usize>, usize, &'a str);

fn trim_url(raw: &str) -> &str {
    let mut excess = [0i32; 3];
    for b in raw.bytes() {
        match b {
            b'(' => excess[0] -= 1,
            b')' => excess[0] += 1,
            b'[' => excess[1] -= 1,
            b']' => excess[1] += 1,
            b'{' => excess[2] -= 1,
            b'}' => excess[2] += 1,
            _ => {}
        }
    }
    let mut value = raw;
    loop {
        value = value.trim_end_matches([
            '.', ',', ';', ':', '!', '?', '…', '»', '”', '’', '\'', '。', '，', '！', '？',
        ]);
        let index = match value.as_bytes().last() {
            Some(b')') => 0,
            Some(b']') => 1,
            Some(b'}') => 2,
            _ => break,
        };
        if excess[index] <= 0 {
            break;
        }
        excess[index] -= 1;
        value = &value[..value.len() - 1];
    }
    value
}

pub(crate) fn clickable<'a>(
    src: &'a str,
    visible: &str,
    defined: &Defined<'a>,
) -> std::vec::IntoIter<Link<'a>> {
    static URL: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"(?i)https?://[^\s<>"|\x60]+"#).unwrap());
    let mut links = defined.merge(src, visible, false);
    if !visible.contains("://") {
        return links.into_iter();
    }
    let body = properties::body(src);
    let base = src.len() - body.len();
    let comments = delimiters::comments(visible, base);
    let original = links.len();
    let mut nested = 0usize;
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (event, span) in Parser::new_ext(
        body,
        Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_MATH
            | Options::ENABLE_FOOTNOTES,
    )
    .into_offset_iter()
    {
        let span = base + span.start..base + span.end;
        match event {
            Event::Start(Tag::Link { link_type, .. }) => {
                if nested == 0 && link_type == LinkType::Autolink {
                    ranges.push(span);
                }
                nested += 1;
            }
            Event::Start(Tag::Image { .. }) => nested += 1,
            Event::End(TagEnd::Image | TagEnd::Link) => nested = nested.saturating_sub(1),
            Event::Text(_) if nested == 0 => {
                if let Some(last) = ranges.last_mut()
                    && last.end == span.start
                {
                    last.end = span.end;
                } else {
                    ranges.push(span)
                }
            }
            _ => {}
        }
    }
    for span in ranges {
        for m in URL.find_iter(&visible[span.clone()]) {
            let at = span.start + m.start();
            if src[..at]
                .ends_with(|c: char| c.is_alphanumeric() || matches!(c, '!' | '\\' | '@' | '/'))
            {
                continue;
            }
            let angle = src[..at].ends_with('<') && src[at + m.len()..].starts_with('>');
            let target = if angle {
                m.as_str()
            } else {
                trim_url(m.as_str())
            };
            let outer = at - usize::from(angle)..at + target.len() + usize::from(angle);
            let j = links[..original].partition_point(|(r, ..)| r.end <= outer.start);
            let k = comments.partition_point(|r| r.end <= outer.start);
            if links[..original]
                .get(j)
                .is_some_and(|(r, ..)| r.start < outer.end)
                || comments.get(k).is_some_and(|r| r.start < outer.end)
                || src.get(at..at + target.len()) != Some(target)
                || web::address(target).is_err()
            {
                continue;
            }
            links.push((outer, at, &src[at..at + target.len()]));
        }
    }
    if links.len() != original {
        links.sort_by_key(|(r, ..)| r.start)
    }
    links.into_iter()
}
