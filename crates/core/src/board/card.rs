use crate::{Format, Inline, ReadingLine, graph, markup::Markup, reading, references};

use std::{
    ops::{Deref, Range},
    sync::Arc,
};

pub struct CardPreview {
    pub line: ReadingLine,
    pub blocks: Vec<CardBlock>,
}
impl Deref for CardPreview {
    type Target = ReadingLine;
    fn deref(&self) -> &ReadingLine {
        &self.line
    }
}
impl From<ReadingLine> for CardPreview {
    fn from(line: ReadingLine) -> Self {
        Self {
            line,
            blocks: vec![],
        }
    }
}
pub struct CardBlock {
    pub text: Range<usize>,
    pub style: CardStyle,
}
pub enum CardStyle {
    Paragraph,
    Heading(usize),
    Code,
    Table {
        header: bool,
        align: Arc<[crate::ColumnAlignment]>,
        cells: Vec<Range<usize>>,
    },
}

fn push_block(blocks: &mut Vec<CardBlock>, text: Range<usize>, style: CardStyle) {
    if matches!(style, CardStyle::Paragraph)
        && let Some(CardBlock {
            text: previous,
            style: CardStyle::Paragraph,
        }) = blocks.last_mut()
    {
        previous.end = text.end;
    } else {
        blocks.push(CardBlock { text, style });
    }
}

// Keep ranges in the displayed UTF-8 string. A card is a read-only excerpt:
// no task revision, transclusion, query execution or file access here.
pub(super) fn render(from: &str, raw: &str) -> CardPreview {
    if !raw.contains([
        ':', '%', '*', '_', '~', '[', '=', '`', '#', '>', '-', '+', '\n', '\r',
    ]) {
        return ReadingLine {
            text: raw.to_owned(),
            ..Default::default()
        }
        .into();
    }
    let (projected, comments) = crate::delimiters::project(raw);
    let raw = projected.as_ref();
    let mut result = ReadingLine::default();
    let mut layout = Vec::new();
    let mut tables = crate::markdown_rows(raw).into_iter().peekable();
    let mut blocks = Vec::new();
    let visible = references::scan_code(raw, Some(&mut blocks));
    let tasks = reading::visible_tasks(raw, &visible);
    let mut quotes = crate::callouts::Quotes::default();
    let mut tags = Vec::new();
    crate::tags::inline_tags(raw, &visible, 0, &mut tags);
    let mut tags = tags.into_iter().peekable();
    let mut underlines = std::collections::BTreeSet::new();
    let mut titles = std::collections::BTreeMap::new();
    if raw.contains('\n') && raw.contains(['=', '-']) {
        for h in references::outline(raw) {
            if let Some(end) = h.underline {
                underlines.insert(end);
                titles.extend((h.row..end).map(|i| (i, h.level)));
            }
        }
    }
    let defined = crate::defined_links::Defined::parse(raw);
    let mut links = crate::web_links::clickable(raw, &visible, &defined).peekable();
    let mut code = blocks.into_iter().peekable();
    let mut skip = 0;
    let mut first = true;
    for (row, line) in raw.lines().enumerate() {
        let start = line.as_ptr() as usize - raw.as_ptr() as usize;
        let end = start + line.len();
        let table = tables.next_if(|t| t.row == row);
        if row < skip
            || table.as_ref().is_some_and(|t| t.divider())
            || underlines.contains(&row)
            || defined.overlaps(&(start..end))
            || (line.trim().is_empty()
                && comments
                    .get(comments.partition_point(|r| r.end <= start))
                    .is_some_and(|r| r.start < end))
        {
            continue;
        }
        if !first {
            result.text.push('\n')
        }
        first = false;
        let base = result.text.len();
        let in_code = code.peek().is_some_and(|b| b.start == row);
        let quote = quotes.parse(line, row, in_code);
        if in_code {
            let block = code.next().unwrap();
            skip = block.end;
            result.text.push_str(block.text.trim_end_matches('\n'));
            if base < result.text.len() {
                result.formats.push((base..result.text.len(), Format::Code));
                push_block(&mut layout, base..result.text.len(), CardStyle::Code);
            }
            continue;
        }
        let mut rest = line.trim_start();
        let mut prefix = String::new();
        while let Some(tail) = rest.strip_prefix('>') {
            prefix.push_str("│ ");
            rest = tail.trim_start();
        }
        let mut heading = titles.get(&row).copied();
        let body = if table.is_some() {
            prefix.clear();
            line
        } else if let Some(header) = &quote.header {
            prefix = format!(
                "{} {}",
                crate::callouts::callout_icon(header.kind),
                quote.fallback
            );
            &line[quote.prefix..]
        } else if let Some(&(col, done)) = tasks.get(&row) {
            prefix.push_str(if done { "☑ " } else { "☐ " });
            line[col + 2..].trim_start()
        } else if let Some((level, title)) = references::heading(rest) {
            heading = Some(level);
            references::atx_title(title)
        } else if ["- ", "* ", "+ "].iter().any(|p| rest.starts_with(p)) {
            if prefix.is_empty() {
                prefix.push_str(&line[..line.len() - rest.len()])
            }
            prefix.push_str("• ");
            &rest[2..]
        } else if !prefix.is_empty() {
            rest
        } else {
            line
        };
        // ATX closers can shorten both ends. Keep token coordinates in the
        // original buffer until we know the exact title slice.
        let offset = body.as_ptr() as usize - raw.as_ptr() as usize;
        let end = offset + body.len();
        let mut tokens = Vec::new();
        while let Some((r, _, target)) = links.next_if(|(r, ..)| r.start < end) {
            if r.start < offset || r.end > end || raw[..r.start].ends_with('!') || target.is_empty()
            {
                continue;
            }
            if (target.contains(':') || target.starts_with("//"))
                && crate::web::address(target).is_err()
            {
                continue;
            }
            let range = r.start - offset..r.end - offset;
            let label = if raw[r.clone()].starts_with('[') {
                graph::inline_label(&raw[r], target)
            } else {
                target.to_owned()
            };
            if label.is_empty() {
                continue;
            }
            tokens.push((
                range,
                label,
                Inline::Link {
                    from: from.to_owned(),
                    target: references::logical(target),
                },
            ));
        }
        while let Some(tag) = tags.next_if(|t| t.span.start < end) {
            if tag.span.start < offset || tag.span.end > end {
                continue;
            }
            let r = tag.span.start - offset..tag.span.end - offset;
            if !tokens
                .iter()
                .any(|(link, _, _)| link.start < r.end && link.end > r.start)
            {
                tokens.push((r.clone(), body[r].to_owned(), Inline::Tag(tag.name)));
            }
        }
        tokens.sort_by_key(|(r, _, _)| r.start);
        if let Some(table) = table {
            for (span, _, _) in &mut tokens {
                span.start += offset;
                span.end += offset;
            }
            let out = crate::markdown_rows::render(raw, table, 0, tokens);
            let shift = |r: Range<usize>| base + r.start..base + r.end;
            result.text.push_str(&out.text);
            result
                .spans
                .extend(out.spans.into_iter().map(|(r, a)| (shift(r), a)));
            result
                .formats
                .extend(out.formats.into_iter().map(|(r, f)| (shift(r), f)));
            if let Some(t) = out.table {
                let style = CardStyle::Table {
                    header: t.original.header == t.original.row,
                    align: t.original.align,
                    cells: t.cells.into_iter().map(shift).collect(),
                };
                push_block(&mut layout, base..result.text.len(), style);
            }
            continue;
        }
        let mut markup = Markup::parse(body, 0);
        if !comments.is_empty() {
            let spans: Vec<_> = comments[comments.partition_point(|r| r.end <= offset)..]
                .iter()
                .take_while(|r| r.start < end)
                .map(|r| r.start.max(offset) - offset..r.end.min(end) - offset)
                .collect();
            markup.hide_comments(body, &spans);
        }
        let out = markup.render(body, 0, prefix, tokens);
        result.text.push_str(&out.text);
        push_block(
            &mut layout,
            base..result.text.len(),
            heading.map_or(CardStyle::Paragraph, CardStyle::Heading),
        );
        if (heading.is_some() || quote.header.is_some()) && !out.text.is_empty() {
            result
                .formats
                .push((base..result.text.len(), Format::Strong));
        }
        result.formats.extend(
            out.formats
                .into_iter()
                .map(|(r, f)| (base + r.start..base + r.end, f)),
        );
        result.spans.extend(
            out.spans
                .into_iter()
                .map(|(r, a)| (base + r.start..base + r.end, a)),
        );
    }
    if layout
        .iter()
        .all(|block| matches!(block.style, CardStyle::Paragraph))
    {
        layout.clear()
    }
    CardPreview {
        line: result,
        blocks: layout,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn styled_alias_ranges_are_display_bytes() {
        let line = render("A.canvas", "# _Порт_\n🎯 **[[Б|Волна]]**");
        assert_eq!(line.text, "Порт\n🎯 Волна");
        let (r, _) = &line.spans[0];
        assert_eq!(&line.text[r.clone()], "Волна");
        assert!(line.formats.contains(&(r.clone(), Format::Strong)));
        assert!(line.formats.contains(&(0.."Порт".len(), Format::Emphasis)));
        assert!(line.formats.contains(&(0.."Порт".len(), Format::Strong)));
    }
    #[test]
    fn markdown_in_canvas_is_inert_except_for_explicit_links() {
        let line = render(
            "Порт/A.canvas",
            "# Маяк\r\n- [x] **Готово**\r\n- _волна_ ~~мель~~ ==свет==\r\n> [[Б|Берег]] и [там](C.md)\r\n`[[Код]]`\r\n```query\r\n[[Запрос]]\r\n```",
        );
        assert_eq!(
            line.text,
            "Маяк\n☑ Готово\n• волна мель свет\n│ Берег и там\n[[Код]]\n[[Запрос]]"
        );
        assert_eq!(line.spans.len(), 2);
        for ((r, action), (label, dest)) in line
            .spans
            .iter()
            .zip([("Берег", "Б|Берег"), ("там", "C.md")])
        {
            assert_eq!(&line.text[r.clone()], label);
            assert!(
                matches!(action,Inline::Link{from,target} if from=="Порт/A.canvas" && target==dest)
            );
        }
        assert_eq!(
            line.formats
                .iter()
                .map(|(r, f)| (&line.text[r.clone()], *f))
                .collect::<Vec<_>>(),
            [
                ("Маяк", Format::Strong),
                ("Готово", Format::Strong),
                ("волна", Format::Emphasis),
                ("мель", Format::Strike),
                ("свет", Format::Highlight),
                ("[[Код]]", Format::Code),
                ("[[Запрос]]", Format::Code)
            ]
        );
        assert!(line.task.is_none());
    }
}
