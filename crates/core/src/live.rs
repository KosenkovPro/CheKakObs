use crate::{Format, markup, properties};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

/// Source byte ranges. Projection never changes the editable buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveStyle {
    Comment,
    Marker,
    Heading,
    Task(bool),
    Footnote {
        number: usize,
        body: Range<usize>,
    },
    TableRule(char),
    Callout {
        kind: &'static str,
        glyph: Option<char>,
    },
    Link(String),
    Tag(String),
    Inline(Format),
}

/// Candidates for local media, indexed by source byte and zero-based buffer line.
/// Use the same code, front matter and escaping rules as the link projection.
pub fn live_embeds(
    source: &str,
    spans: &[(Range<usize>, LiveStyle)],
) -> Vec<(usize, Range<usize>)> {
    let mut found = Vec::new();
    let mut row = 0;
    let mut offset = 0;
    for (r, style) in spans {
        if !matches!(style, LiveStyle::Link(_)) || r.start <= offset {
            continue;
        }
        let Some(prefix) = source.get(..r.start).and_then(|s| s.strip_suffix('!')) else {
            continue;
        };
        if prefix.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
            || source.get(r.clone()).is_none()
        {
            continue;
        }
        row += source.as_bytes()[offset..r.start]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        offset = r.start;
        found.push((row, r.start - 1..r.end));
    }
    found
}

#[test]
fn live_embeds_keep_source_positions() {
    let doc = "---\nx: ![[skip.png]]\n---\nЖ ![[а.png|64]] ![б|12x8](b.jpg)\n\\![[нет.png]] \x60![[нет.png]]\x60\n![[в.svg]]";
    let rows = live_embeds(doc, &live_spans(doc));
    assert_eq!(
        rows.iter()
            .map(|(i, r)| (*i, &doc[r.clone()]))
            .collect::<Vec<_>>(),
        [
            (3, "![[а.png|64]]"),
            (3, "![б|12x8](b.jpg)"),
            (5, "![[в.svg]]")
        ]
    );
}

/// Byte offset of the body and number of fields for a compact properties header.
/// Only offer a fold when the same parser as the editable panel accepts the YAML.
pub fn live_properties(source: &str) -> Option<(usize, usize)> {
    if !source.starts_with("---\n") {
        return None;
    }
    // Bound the synchronous work when opening a large note without a closing delimiter.
    let prefix = &source[..source.floor_char_boundary(64 * 1024)];
    let body = properties::body(prefix);
    let offset = prefix.len() - body.len();
    if offset == 0 || body.is_empty() {
        return None;
    }
    let fields = properties::fields(&source[..offset]).ok()?;
    (!fields.is_empty()).then_some((offset, fields.len()))
}

pub fn live_spans(source: &str) -> Vec<(Range<usize>, LiveStyle)> {
    live_model(source).0
}

/// Zero-based buffer lines. The header stays visible and end is exclusive.
#[derive(Debug, PartialEq, Eq)]
pub struct LiveFold {
    pub row: usize,
    pub end: usize,
    pub marker: usize,
    pub closed: bool,
}
type LiveSpans = Vec<(Range<usize>, LiveStyle)>;

fn navigation(body: &str, visible: &str, add: &mut impl FnMut(Range<usize>, LiveStyle)) {
    let mut tags = Vec::new();
    crate::tags::inline_tags(body, visible, 0, &mut tags);
    let mut tags = tags.into_iter().peekable();
    // Tags in a link caption or destination must never steal the link click.
    // Both iterators are in source order, including unsupported URL schemes.
    for (r, _, target) in
        crate::web_links::clickable(body, visible, &crate::defined_links::Defined::parse(body))
    {
        while let Some(t) = tags.next_if(|t| t.span.start < r.end) {
            if t.span.end <= r.start {
                add(t.span, LiveStyle::Tag(t.name));
            }
        }
        if (!target.contains(':') && !target.starts_with("//"))
            || (!body[..r.start].ends_with('!') && crate::web::address(target).is_ok())
        {
            add(r, LiveStyle::Link(crate::references::logical(target)));
        }
    }
    for t in tags {
        add(t.span, LiveStyle::Tag(t.name));
    }
}

/// Source mode needs link and tag hits, without inline rendering or block layout.
pub fn source_navigation(source: &str) -> LiveSpans {
    let base = source.len() - properties::body(source).len();
    if base == 0 && (source.starts_with("---\n") || source.starts_with("---\r\n")) {
        return vec![];
    }
    let (projected, _) = crate::delimiters::project(source);
    let body = &projected[base..];
    let mut spans = Vec::new();
    navigation(
        body,
        &crate::references::mask_code(body),
        &mut |r, style| {
            if !r.is_empty() {
                spans.push((base + r.start..base + r.end, style));
            }
        },
    );
    spans.sort_by_key(|(r, _)| r.start);
    spans
}

pub fn cursor_tag(
    source: &str,
    selections: &[(Range<usize>, bool)],
) -> crate::Result<(Range<usize>, String)> {
    let [(selection, _)] = selections else {
        return Err("Оставьте один курсор внутри тега".into());
    };
    if source.get(selection.clone()).is_none() {
        return Err("Недопустимое положение курсора".into());
    }
    source_navigation(source)
        .into_iter()
        .find_map(|(range, style)| match style {
            LiveStyle::Tag(name)
                if range.start <= selection.start && selection.end <= range.end =>
            {
                Some((range, name))
            }
            _ => None,
        })
        .ok_or_else(|| "Под курсором нет тега".into())
}

pub fn live_model(source: &str) -> (LiveSpans, Vec<LiveFold>) {
    let body = properties::body(source);
    if source.starts_with("---\n") && source.len() == body.len() {
        return Default::default();
    }
    let base = source.len() - body.len();
    let (projected, comments) = crate::delimiters::project(source);
    let body = &projected[base..];
    let mut spans = Vec::new();
    let mut add = |r: Range<usize>, style| {
        if !r.is_empty() {
            spans.push((base + r.start..base + r.end, style));
        }
    };
    for (event, range) in
        Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH)
            .into_offset_iter()
    {
        let s = &body[range.clone()];
        let (kind, n) = match event {
            Event::Start(Tag::Heading { .. }) => {
                let hashes = s.bytes().take_while(|c| *c == b'#').count();
                if hashes > 0 {
                    add(range.start..range.start + hashes, LiveStyle::Marker);
                    add(
                        range.start + hashes..range.start + s.trim_end().len(),
                        LiveStyle::Heading,
                    );
                }
                continue;
            }
            Event::Start(Tag::Strong) => (Format::Strong, 2),
            Event::Start(Tag::Emphasis) => (Format::Emphasis, 1),
            Event::Start(Tag::Strikethrough) if s.starts_with("~~") && s.ends_with("~~") => {
                (Format::Strike, 2)
            }
            Event::Code(_) => (Format::Code, s.bytes().take_while(|c| *c == b'`').count()),
            _ => continue,
        };
        if n == 0 || s.len() <= 2 * n || s.contains('\n') {
            continue;
        }
        add(range.start..range.start + n, LiveStyle::Marker);
        add(range.start + n..range.end - n, LiveStyle::Inline(kind));
        add(range.end - n..range.end, LiveStyle::Marker);
    }
    for r in markup::highlights(body) {
        add(r.start..r.start + 2, LiveStyle::Marker);
        add(r.start + 2..r.end - 2, LiveStyle::Inline(Format::Highlight));
        add(r.end - 2..r.end, LiveStyle::Marker);
    }
    let visible = crate::references::mask_code(body);
    navigation(body, &visible, &mut add);
    let tasks = crate::reading::visible_tasks(body, &visible);
    let mut offset = 0;
    let first = source[..base].bytes().filter(|b| *b == b'\n').count();
    let mut folds = Vec::<LiveFold>::new();
    let mut open = Vec::<(usize, Option<usize>)>::new();
    let mut quotes = crate::callouts::Quotes::default();
    let mut headers = std::collections::BTreeMap::new();
    for (row, line) in body.split_inclusive('\n').enumerate() {
        let raw = line.trim_end_matches(['\r', '\n']);
        let masked = &visible[offset..offset + raw.len()];
        // Parse the real title (including inline code), but never let a
        // quoted example inside a fenced code block open a callout.
        let quote = quotes.parse(
            if masked.trim_start().starts_with('>') {
                raw
            } else {
                ""
            },
            row,
            false,
        );
        while let Some(&(parent, index)) = open.last() {
            if Some(parent) == quote.parent {
                break;
            }
            if let Some(i) = index {
                folds[i].end = first + row;
            }
            open.pop();
        }
        if quote.prefix > 0 {
            let prefix = &raw[..quote.prefix];
            let markers = prefix.split_once("[!").map_or(prefix, |(start, _)| start);
            let mut bars = markers.match_indices('>').map(|(i, _)| i).peekable();
            let parent = quote.parent.and_then(|i| headers.get(&i).copied());
            while let Some(i) = bars.next() {
                let start = offset + i;
                if let Some(header) = &quote.header
                    && bars.peek().is_none()
                {
                    let kind = header.kind;
                    headers.insert(row, kind);
                    let index = header.fold.map(|closed| {
                        folds.push(LiveFold {
                            row: first + row,
                            end: 0,
                            marker: base + start,
                            closed,
                        });
                        folds.len() - 1
                    });
                    open.push((row, index));
                    let glyph = |c| LiveStyle::Callout {
                        kind,
                        glyph: Some(c),
                    };
                    let title = LiveStyle::Callout { kind, glyph: None };
                    let end = offset + quote.prefix;
                    if quote.fallback.is_empty() {
                        let space = usize::from(prefix.ends_with([' ', '\t']));
                        add(start..end - space, glyph(crate::callout_icon(kind)));
                        add(end..offset + raw.len(), title);
                    } else if let Some(open) = prefix.find("[!") {
                        let id = offset + open + 2;
                        add(start..id - 1, glyph(crate::callout_icon(kind)));
                        add(id - 1..id, glyph(' '));
                        add(id..id + 1, glyph(quote.fallback.as_bytes()[0] as char));
                        add(id + 1..id + quote.fallback.len(), title);
                        add(id + quote.fallback.len()..end, LiveStyle::Marker);
                    }
                } else if let Some(kind) = parent {
                    add(
                        start..start + 1,
                        LiveStyle::Callout {
                            kind,
                            glyph: Some('│'),
                        },
                    );
                }
            }
        }
        if let Some(&(col, done)) = tasks.get(&row) {
            let mark = offset + col;
            // Keep indentation, quote bars and ordered list numbers. The checkbox
            // has its own three-byte range for hit testing and undo.
            let prefix = raw[..col - 1].trim_end();
            if prefix.ends_with(['-', '*', '+']) {
                add(offset + prefix.len() - 1..mark - 1, LiveStyle::Marker);
            }
            add(mark - 1..mark + 2, LiveStyle::Task(done));
        }
        offset += line.len();
    }
    if !open.is_empty() {
        let end = first + body.lines().count();
        for (_, index) in open {
            if let Some(i) = index {
                folds[i].end = end
            }
        }
    }
    folds.retain(|fold| fold.end > fold.row + 1);
    let mut markers = vec![];
    for (index, note) in crate::footnotes::parse_from(body, &visible, 0)
        .into_iter()
        .enumerate()
    {
        let body = base + note.body.start..base + note.body.end;
        for (_, r) in note.uses {
            markers.push((
                base + r.start..base + r.end,
                LiveStyle::Footnote {
                    number: index + 1,
                    body: body.clone(),
                },
            ));
        }
    }
    if !markers.is_empty() {
        markers.sort_by_key(|(r, _)| r.start);
        // Inline footnote bodies are replaced as a single unit outside the active line.
        spans.retain(|(range, _)| {
            let i = markers.partition_point(|(m, _)| m.end <= range.start);
            markers
                .get(i)
                .is_none_or(|(m, _)| range.start < m.start || range.end > m.end)
        });
        spans.extend(markers);
    }
    spans.extend(comments.into_iter().map(|r| (r, LiveStyle::Comment)));
    spans.sort_by_key(|(r, _)| r.start);
    (spans, folds)
}

#[cfg(test)]
mod tests {
    #[test]
    fn inline_tag_ranges_exclude_yaml_code_links_and_comments() {
        let text = r#"---
tags: [ignored]
---
# Заголовок #Путь/Ёж
📍 (#Край) [клик #скрыт](цель.md) [[Цель|#метка]] [#подпись](mailto:test)
`#код` #123 #опыт-1 %% #тайна %% <!-- #скрыто --> \#escape
~~~md
#код
~~~
#🌍/南"#;
        let spans = live_spans(text);
        let tokens = spans
            .iter()
            .filter_map(|(r, k)| match k {
                LiveStyle::Tag(name) => {
                    assert_eq!(&text[r.clone()], format!("#{name}"));
                    Some(name.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(tokens, ["Путь/Ёж", "Край", "опыт-1", "🌍/南"]);
    }

    use super::*;
    #[test]
    fn callout_folds_track_nested_bounds_and_eof() {
        let src = "---\nx: 1\n---\nЖ\n> [!note]- A\n> один\n> > [!tip]+\n> > два\n> три\n\n> [!bug]- пусто\n\n~~~\n> [!tip]- код\n> ничего\n~~~\n> [!done]-\n> конец";
        for suffix in ["", "\n"] {
            let (_, folds) = live_model(&format!("{src}{suffix}"));
            assert_eq!(
                folds
                    .iter()
                    .map(|f| (f.row, f.end, f.closed))
                    .collect::<Vec<_>>(),
                [(4, 9, true), (6, 8, false), (16, 18, true)]
            );
            for f in folds {
                assert!(src[f.marker..].starts_with("> [!"))
            }
        }
    }
    #[test]
    fn link_and_task_actions_outside_properties_and_code() {
        let src = "---\nx: [[hidden]]\n---\n🌱 [[А#раз|имя]] и [Б](./Б.md) [web](https://example.org)\n> 3. [X] пример\n- [ ] ещё\n- [!] нет\n`[[код]]`\n~~~\n- [ ] [[А]]\n~~~";
        let actions: Vec<_> = live_spans(src)
            .into_iter()
            .filter(|(_, s)| matches!(s, LiveStyle::Task(_) | LiveStyle::Link(_)))
            .map(|(r, s)| (&src[r], s))
            .collect();
        assert_eq!(
            actions,
            vec![
                ("[[А#раз|имя]]", LiveStyle::Link("А#раз|имя".into())),
                ("[Б](./Б.md)", LiveStyle::Link("./Б.md".into())),
                (
                    "[web](https://example.org)",
                    LiveStyle::Link("https://example.org".into())
                ),
                ("[X]", LiveStyle::Task(true)),
                ("[ ]", LiveStyle::Task(false))
            ]
        );
    }
    #[test]
    fn preview_coordinates_exclude_properties_and_fences() {
        let src = "---\nx: '**test**'\n---\n# Журнал\n🌱 ***лист*** ==цвет== ~~старое~~ ``a`b``\n~~~\n**нет**\n~~~";
        let spans = live_spans(src);
        let markers: Vec<_> = spans
            .iter()
            .filter(|(_, s)| *s == LiveStyle::Marker)
            .map(|(r, _)| &src[r.clone()])
            .collect();
        assert_eq!(
            markers,
            [
                "#", "*", "**", "**", "*", "==", "==", "~~", "~~", "``", "``"
            ]
        );
        assert!(
            spans
                .iter()
                .any(|(r, s)| *s == LiveStyle::Inline(Format::Strong) && &src[r.clone()] == "лист")
        );
        assert!(live_spans("---\ntitle: **a**").is_empty());
    }
}

/// Non-overlapping source spans to omit or replace with one glyph in inactive rows.
pub fn live_projection(
    source: &str,
    spans: &[(Range<usize>, LiveStyle)],
) -> Vec<(Range<usize>, Option<char>)> {
    let mut parts = Vec::new();
    for (r, kind) in spans {
        let Some(raw) = source.get(r.clone()) else {
            continue;
        };
        match kind {
            LiveStyle::Footnote { number, .. } => {
                let digits = number.to_string();
                let mut chars = raw.char_indices();
                if raw.chars().take(digits.len()).count() < digits.len() {
                    continue;
                }
                let mut start = r.start;
                for (i, d) in digits.bytes().enumerate() {
                    let Some((at, ch)) = chars.next() else {
                        break;
                    };
                    let end = if i + 1 == digits.len() {
                        r.end
                    } else {
                        r.start + at + ch.len_utf8()
                    };
                    let glyph =
                        ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][(d - b'0') as usize];
                    parts.push((start..end, Some(glyph)));
                    start = end;
                }
            }
            LiveStyle::TableRule(c) => parts.push((r.clone(), Some(*c))),
            LiveStyle::Marker => {
                let space = usize::from(raw.starts_with('#') && source[r.end..].starts_with(' '));
                parts.push((r.start..r.end + space, None));
            }
            LiveStyle::Task(done) => parts.push((r.clone(), Some(if *done { '☑' } else { '☐' }))),
            LiveStyle::Callout { glyph: Some(c), .. } => parts.push((r.clone(), Some(*c))),
            LiveStyle::Link(target) => {
                let prefix = &source[..r.start];
                let embed = prefix
                    .strip_suffix('!')
                    .is_some_and(|s| s.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 0);
                let label = if raw == target {
                    continue;
                } else if raw.starts_with('<') && raw.ends_with('>') {
                    1..raw.len() - 1
                } else if let Some(inner) =
                    raw.strip_prefix("[[").and_then(|s| s.strip_suffix("]]"))
                {
                    if let Some((_, caption)) = inner.split_once('|')
                        && embed
                        && let Some(title) = crate::pictures::sized_caption(caption)
                    {
                        if title.is_empty() {
                            2..2 + crate::references::address(inner).len()
                        } else {
                            let start = raw.len() - 2 - caption.len();
                            start..start + title.len()
                        }
                    } else {
                        let start = inner.find('|').map_or(0, |i| i + 1);
                        2 + start..raw.len() - 2
                    }
                } else if let Some(label) = crate::defined_links::caption(raw) {
                    if embed
                        && let Some(title) = crate::pictures::sized_caption(&raw[label.clone()])
                        && !title.is_empty()
                    {
                        label.start..label.start + title.len()
                    } else {
                        label
                    }
                } else if let Some(end) = raw.find("](") {
                    let caption = &raw[1..end];
                    let title = if embed && let Some(alt) = crate::pictures::sized_caption(caption)
                    {
                        alt
                    } else {
                        caption
                    };
                    if embed
                        && (title.trim().is_empty() || crate::pictures::dimensions(title).is_some())
                    {
                        let Some(i) = raw[end + 2..].find(target) else {
                            continue;
                        };
                        let start = end + 2 + i;
                        start..start + target.len()
                    } else {
                        1..1 + title.len()
                    }
                } else {
                    continue;
                };
                if label.is_empty() || raw[label.clone()].trim().is_empty() {
                    continue;
                }
                let playable = embed
                    && (crate::playback::audio_link(target).is_some()
                        || crate::pictures::video_link(target).is_some());
                if playable {
                    parts.push((r.start - 1..r.start, Some('▶')));
                }
                parts.push((
                    r.start - usize::from(embed && !playable)..r.start + label.start,
                    None,
                ));
                parts.push((r.start + label.end..r.end, None));
            }
            _ => {}
        }
    }
    parts.sort_by_key(|(r, _)| r.start);
    let mut result: Vec<(Range<usize>, Option<char>)> = vec![];
    for (r, kind) in parts {
        if let Some((prev, k)) = result.last_mut()
            && prev.end > r.start
        {
            prev.end = prev.end.max(r.end);
            *k = None;
        } else {
            result.push((r, kind))
        }
    }
    result
}

#[cfg(test)]
mod projection_tests {
    use super::*;
    #[test]
    fn callout_titles_nesting_and_controls_keep_source_offsets() {
        let src = "---\na: 1\n---\n# Старт\n> [!caution|meta]+ **Важно** [[Цель|сюда]]\n> - [ ] шаг\n> > [!tip]-\n> > Детали\n> Возврат\n\n> [!custom]\n\n> цитата\n> [!info] обычный текст\n~~~\n> [!note] код\n~~~";
        let spans = live_spans(src);
        let mut rendered = src.to_owned();
        for (r, glyph) in live_projection(src, &spans).into_iter().rev() {
            rendered.replace_range(r, &glyph.map(|c| c.to_string()).unwrap_or_default());
        }
        assert_eq!(
            rendered,
            "---\na: 1\n---\nСтарт\n⚠ Важно сюда\n│ ☐ шаг\n│ ✦ Tip\n│ │ Детали\n│ Возврат\n\n✎ Custom\n\n> цитата\n> [!info] обычный текст\n~~~\n> [!note] код\n~~~"
        );
        assert!(spans.iter().any(|(r,k)| matches!(k,LiveStyle::Link(_)) && &src[r.clone()]=="[[Цель|сюда]]"));
        assert!(
            spans
                .iter()
                .any(|(r, k)| matches!(k, LiveStyle::Task(false)) && &src[r.clone()] == "[ ]")
        );
        let excluded = "---\ntitle: |\n  > [!note] свойство\n---\n    > [!info] код\n\n> [!неверно] пропуск\n\n\\> [!tip] текст";
        assert!(
            !live_spans(excluded)
                .iter()
                .any(|(_, s)| matches!(s, LiveStyle::Callout { .. }))
        );
    }
    #[test]
    fn embedded_dimensions_are_not_link_labels() {
        let src = "![[образец.svg|64]] ![[🌿.png|200x80]] ![[Заметка#Цель]] [[Статья|64]] ![Карта|80](map.png) ![](рисунок.svg) ![|32](test.jpg) ![[Заметка|Обзор]]";
        let mut shown = src.to_owned();
        for (r, _) in live_projection(src, &live_spans(src)).into_iter().rev() {
            shown.replace_range(r, "")
        }
        assert_eq!(
            shown,
            "образец.svg 🌿.png Заметка#Цель 64 Карта рисунок.svg test.jpg Обзор"
        );
        assert!(
            live_spans(src)
                .iter()
                .any(|(_, kind)| matches!(kind,LiveStyle::Link(s) if s=="образец.svg|64"))
        );
    }
    #[test]
    fn checked_properties_boundary() {
        let header = "---\ntags: [полевые, север]\ndate: 2026-09-11\n...\n";
        assert_eq!(
            live_properties(&format!("{header}# 🌱")),
            Some((header.len(), 2))
        );
        for src in [
            header,
            "---\n---\nbody",
            "---\nx: [1\n---\nbody",
            "---\nx: 1\nX: 2\n---\nbody",
            "---\nx: 1\nbody",
            "---\nmap:\n  sub: 1\n---\nbody",
            "a\n---\nx: 1\n---\nbody",
        ] {
            assert_eq!(live_properties(src), None, "{src}");
        }
    }

    #[test]
    fn task_bullets_preserve_quotes_order_code_and_source_offsets() {
        let src = "---\nx: '- [ ]'\n---\n🌱\n- [X] раз\n  +   [ ] два\n* [x] три\n> - [ ] шаг\n3. [ ] четвёртая\n4) [X] пятая\n- [!] нет\n~~~\n- [ ] код\n~~~";
        let spans = live_spans(src);
        let mut shown = src.to_owned();
        for (r, glyph) in live_projection(src, &spans).into_iter().rev() {
            shown.replace_range(r, &glyph.map(|c| c.to_string()).unwrap_or_default());
        }
        assert_eq!(
            shown,
            "---\nx: '- [ ]'\n---\n🌱\n☑ раз\n  ☐ два\n☑ три\n> ☐ шаг\n3. ☐ четвёртая\n4) ☑ пятая\n- [!] нет\n~~~\n- [ ] код\n~~~"
        );
        assert_eq!(
            spans
                .iter()
                .filter_map(|(r, s)| matches!(s, LiveStyle::Task(_)).then_some(&src[r.clone()]))
                .collect::<Vec<_>>(),
            ["[X]", "[ ]", "[x]", "[ ]", "[ ]", "[X]"]
        );
    }

    #[test]
    fn labels_and_marker_ranges() {
        let src = "# Итоги\n- [ ] **ёж** [[Журнал#День|итоги смены]] [запись](Журнал.md)\n- [x] [[🧭]] и ``x`y``\n`[[код]]` [веб](https://example.org)";
        let mut rendered = src.to_string();
        for (r, replace) in live_projection(src, &live_spans(src)).into_iter().rev() {
            rendered.replace_range(r, &replace.map(|c| c.to_string()).unwrap_or_default());
        }
        assert_eq!(
            rendered,
            "Итоги\n☐ ёж итоги смены запись\n☑ 🧭 и x`y\n[[код]] веб"
        );
    }
}
